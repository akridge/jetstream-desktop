//! COCO and kwcoco label files, and COCO results (a model's predictions as a bare list).
//!
//! kwcoco is a superset of COCO: images can belong to a video (`video_id`, `frame_index`),
//! annotations can carry `score`, `track_id` and polygons written as `{exterior, interiors}`.
//! Whatever isn't modelled (info, licenses, extra fields on any record) is kept as JSON text
//! so a written version keeps it.

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::{extra_map, extra_text, Ann, AnnMore, Format, Id, LabelSet, Record, Review, Role, SetCategory, Status};

#[derive(Deserialize)]
struct RawFile {
    #[serde(default)]
    images: Vec<RawImage>,
    #[serde(default)]
    annotations: Vec<RawAnn>,
    #[serde(default)]
    categories: Vec<RawCategory>,
    #[serde(default)]
    videos: Vec<Value>,
    #[serde(flatten)]
    rest: Map<String, Value>,
}

#[derive(Deserialize)]
struct RawImage {
    id: Id,
    file_name: Option<String>,
    name: Option<String>,
    width: Option<f64>,
    height: Option<f64>,
    video_id: Option<Id>,
    frame_index: Option<f64>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Deserialize)]
pub(crate) struct RawAnn {
    id: Option<Id>,
    image_id: Id,
    category_id: Option<Id>,
    bbox: Option<Vec<f64>>,
    segmentation: Option<Value>,
    score: Option<f64>,
    track_id: Option<Value>,
    keypoints: Option<Value>,
    area: Option<f64>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Deserialize)]
struct RawCategory {
    id: Id,
    name: Option<String>,
    supercategory: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn dim(v: Option<f64>) -> Option<u32> {
    v.filter(|v| v.is_finite() && *v > 0.0).map(|v| v.round() as u32)
}

/// The file an image record points at: `file_name`, else its first asset's, else `name`.
fn image_file(img: &RawImage) -> String {
    if let Some(f) = img.file_name.as_deref().filter(|f| !f.is_empty()) {
        return f.to_string();
    }
    for key in ["assets", "auxiliary"] {
        if let Some(f) = img.extra.get(key).and_then(|a| a.get(0)).and_then(|a| a.get("file_name")).and_then(Value::as_str) {
            return f.to_string();
        }
    }
    img.name.clone().unwrap_or_else(|| format!("image-{}", img.id))
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

/// lat/lon and a site key from an image record's own fields.
pub(crate) fn record_place(extra: &Map<String, Value>) -> (Option<f64>, Option<f64>, Option<String>) {
    let find = |names: &[&str]| names.iter().find_map(|n| extra.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v));
    let lat = find(&["lat", "latitude", "decimalLatitude"]).and_then(number).filter(|v| v.abs() <= 90.0);
    let lon = find(&["lon", "lng", "long", "longitude", "decimalLongitude"]).and_then(number).filter(|v| v.abs() <= 180.0);
    let site = find(&["site", "site_id", "siteid", "station", "station_id"]).and_then(|v| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    });
    (lat, lon, site)
}

/// Outline rings from a segmentation value, and whether to keep the value as given (RLE,
/// kwcoco dicts) for writing it back unchanged.
pub(crate) fn parse_segmentation(seg: &Value) -> (Option<Vec<Vec<f32>>>, bool) {
    let ring = |v: &Value| -> Option<Vec<f32>> {
        let arr = v.as_array()?;
        if arr.first().is_some_and(Value::is_array) {
            // [[x, y], ...]
            let mut out = Vec::with_capacity(arr.len() * 2);
            for p in arr {
                let p = p.as_array()?;
                out.push(p.first()?.as_f64()? as f32);
                out.push(p.get(1)?.as_f64()? as f32);
            }
            Some(out)
        } else {
            let out: Option<Vec<f32>> = arr.iter().map(|x| x.as_f64().map(|f| f as f32)).collect();
            out.filter(|o| o.len() >= 6 && o.len() % 2 == 0)
        }
    };
    match seg {
        Value::Array(items) if items.is_empty() => (None, false),
        Value::Array(items) if items.iter().all(Value::is_number) => (ring(seg).map(|r| vec![r]), false),
        Value::Array(items) if items.iter().all(Value::is_array) => {
            let rings: Vec<Vec<f32>> = items.iter().filter_map(ring).filter(|r| r.len() >= 6).collect();
            ((!rings.is_empty()).then_some(rings), false)
        }
        Value::Array(items) => {
            // kwcoco multipolygon: [{exterior, interiors}, ...]
            let rings: Vec<Vec<f32>> = items.iter().filter_map(|p| p.get("exterior").and_then(ring)).collect();
            ((!rings.is_empty()).then_some(rings), true)
        }
        Value::Object(map) if map.contains_key("exterior") => (map.get("exterior").and_then(ring).map(|r| vec![r]), true),
        // RLE ({counts, size}) and anything else: drawn by its box, written back as given.
        _ => (None, true),
    }
}

fn track_text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// An annotation from a raw COCO record (category already mapped).
fn make_ann(raw: RawAnn, id: i64, rec: u32, category: u32) -> Ann {
    let mut ann = Ann::new(id, rec, category);
    ann.bbox = raw.bbox.filter(|b| b.len() >= 4 && b.iter().take(4).all(|v| v.is_finite())).map(|b| [b[0] as f32, b[1] as f32, b[2] as f32, b[3] as f32]);
    if let Some(s) = raw.score.filter(|s| s.is_finite()) {
        ann.score = s as f32;
    }
    let mut more = AnnMore { area: raw.area, ..Default::default() };
    if let Some(seg) = &raw.segmentation {
        let (rings, keep) = parse_segmentation(seg);
        ann.poly = rings.map(Box::new);
        if keep {
            more.seg_raw = Some(seg.to_string().into_boxed_str());
        }
    }
    more.track = raw.track_id.as_ref().and_then(track_text);
    more.keypoints = raw.keypoints.as_ref().and_then(Value::as_array).and_then(|a| a.iter().map(|v| v.as_f64().map(|f| f as f32)).collect());
    let mut extra = raw.extra;
    if let Some(Id::Text(t)) = &raw.id {
        extra.insert("id".into(), Value::String(t.clone()));
    }
    more.extra = extra_text(extra);
    if more != AnnMore::default() {
        ann.more = Some(Box::new(more));
    }
    ann
}

/// Read a COCO or kwcoco file into a label set (its categories join the review's).
pub fn read(bytes: &[u8], name: &str, role: Role, source: &str, review: &mut Review) -> Result<LabelSet> {
    let raw: RawFile = serde_json::from_slice(bytes).with_context(|| format!("{name} isn't a COCO file"))?;
    let kwcoco = !raw.videos.is_empty() || raw.rest.contains_key("tracks") || raw.rest.contains_key("keypoint_categories") || source.contains(".kwcoco");
    let mut set = LabelSet::new(name, role, if kwcoco { Format::Kwcoco } else { Format::Coco }, source);
    for c in raw.categories {
        let label = c.name.clone().unwrap_or_else(|| format!("class {}", c.id));
        let shared = review.category(&label, c.supercategory.as_deref());
        set.cat_by_id.insert(c.id.clone(), shared);
        let mut extra = c.extra;
        if let Some(sc) = c.supercategory {
            extra.insert("supercategory".into(), Value::String(sc));
        }
        set.categories.push(SetCategory { id: c.id, shared, extra: extra_text(extra) });
    }
    for v in &raw.videos {
        let Some(id) = v.get("id").and_then(|i| serde_json::from_value::<Id>(i.clone()).ok()) else { continue };
        let vname = v.get("name").or_else(|| v.get("file_name")).and_then(Value::as_str).unwrap_or_default().to_string();
        let fps = ["fps", "frame_rate", "framerate"].iter().find_map(|k| v.get(*k).and_then(number));
        set.videos.push((id, vname, fps));
    }
    if !raw.videos.is_empty() {
        set.top_extra.push(("videos".into(), Value::Array(raw.videos).to_string().into_boxed_str()));
    }
    for (k, v) in raw.rest {
        set.top_extra.push((k, v.to_string().into_boxed_str()));
    }
    let mut rec_by_id = std::collections::HashMap::with_capacity(raw.images.len());
    for img in raw.images {
        let file_name = image_file(&img);
        rec_by_id.insert(img.id.clone(), set.records.len() as u32);
        set.records.push(Record {
            id: img.id,
            file_name,
            width: dim(img.width),
            height: dim(img.height),
            video_id: img.video_id,
            frame_index: img.frame_index.filter(|f| *f >= 0.0).map(|f| f as u32),
            extra: {
                let mut extra = img.extra;
                if let Some(n) = img.name {
                    extra.insert("name".into(), Value::String(n));
                }
                extra_text(extra)
            },
            image: u32::MAX,
            added: false,
        });
    }
    add_anns(&mut set, raw.annotations, &rec_by_id, review);
    Ok(set)
}

fn add_anns(set: &mut LabelSet, anns: Vec<RawAnn>, rec_by_id: &std::collections::HashMap<Id, u32>, review: &mut Review) {
    let mut next_id = anns.iter().filter_map(|a| a.id.as_ref().and_then(Id::as_int)).max().unwrap_or(0) + 1;
    let mut orphans = 0usize;
    let mut unknown = std::collections::BTreeSet::new();
    set.anns.reserve(anns.len());
    for raw in anns {
        let Some(&rec) = rec_by_id.get(&raw.image_id) else {
            orphans += 1;
            continue;
        };
        let category = match &raw.category_id {
            Some(id) => match set.cat_by_id.get(id) {
                Some(&c) => c,
                None => {
                    unknown.insert(id.to_string());
                    let shared = review.category(&format!("unknown {id}"), None);
                    set.cat_by_id.insert(id.clone(), shared);
                    set.categories.push(SetCategory { id: id.clone(), shared, extra: None });
                    shared
                }
            },
            None => review.category("unlabeled", None),
        };
        let id = match raw.id.as_ref().and_then(Id::as_int) {
            Some(n) => n,
            None => {
                next_id += 1;
                next_id - 1
            }
        };
        set.anns.push(make_ann(raw, id, rec, category));
    }
    if orphans > 0 {
        set.warnings.push(format!("{orphans} annotations point at images the file doesn't list; they were left out."));
    }
    if !unknown.is_empty() {
        set.warnings.push(format!("Category ids not in the file's categories: {}.", unknown.into_iter().take(10).collect::<Vec<_>>().join(", ")));
    }
}

// ----- predictions -----

/// Keys that name a prediction's image file.
const IMAGE_KEYS: &[&str] = &["file_name", "filename", "file", "image", "image_name", "image_file", "image_path", "img", "img_path", "path", "uri", "url", "image_url"];
/// Keys holding one image's boxes.
const BOX_LIST_KEYS: &[&str] = &["detections", "predictions", "annotations", "objects", "boxes", "results", "instances", "shapes", "labels"];
/// Keys naming a box's class (a name, or a number when there are no names).
const CLASS_KEYS: &[&str] = &["category_name", "category", "label", "class_name", "name", "class", "cls", "label_id", "class_id"];
const SCORE_KEYS: &[&str] = &["score", "confidence", "conf", "probability", "prob"];
const BOX_KEYS: &[&str] = &["bbox", "box", "xyxy", "bbox_xyxy", "box_xyxy", "xywh", "rect", "segmentation", "polygon", "points"];

/// One prediction as read: the image it names (by id, by name) and its fields.
struct Pred {
    image_id: Option<Id>,
    image: Option<String>,
    fields: Map<String, Value>,
}

fn id_of(v: Option<&Value>) -> Option<Id> {
    match v? {
        Value::Number(n) => n.as_i64().map(Id::Int),
        Value::String(s) if !s.trim().is_empty() => Some(Id::Text(s.trim().to_string())),
        _ => None,
    }
}

fn image_name_in(m: &Map<String, Value>) -> Option<String> {
    IMAGE_KEYS.iter().find_map(|k| match m.get(*k)? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Object(inner) => image_name_in(inner),
        _ => None,
    })
}

fn is_box(m: &Map<String, Value>) -> bool {
    BOX_KEYS.iter().any(|k| m.get(*k).is_some_and(|v| v.is_array() || v.is_object())) || (["x1", "y1", "x2", "y2"].iter().all(|k| m.contains_key(*k))) || (["xmin", "ymin", "xmax", "ymax"].iter().all(|k| m.contains_key(*k)))
}

/// The boxes of one image from its list: objects, or parallel arrays (torchvision: `boxes`
/// [[x1, y1, x2, y2]], with `scores` and `labels`).
fn image_preds(m: &Map<String, Value>, list: &[Value], image_id: Option<Id>, image: Option<String>, out: &mut Vec<Pred>) {
    let at = |key: &str, i: usize| m.get(key).and_then(Value::as_array).and_then(|a| a.get(i)).cloned();
    for (i, item) in list.iter().enumerate() {
        match item {
            Value::Object(d) => out.push(Pred { image_id: id_of(d.get("image_id")).or(image_id.clone()), image: image_name_in(d).or(image.clone()), fields: d.clone() }),
            Value::Array(b) if b.len() == 4 && b.iter().all(Value::is_number) => {
                let mut fields = Map::new();
                fields.insert("xyxy".into(), item.clone());
                if let Some(v) = at("scores", i).or_else(|| at("confidences", i)) {
                    fields.insert("score".into(), v);
                }
                if let Some(v) = at("labels", i).or_else(|| at("classes", i)).or_else(|| at("class_ids", i)) {
                    fields.insert("label".into(), v);
                }
                out.push(Pred { image_id: image_id.clone(), image: image.clone(), fields });
            }
            _ => {}
        }
    }
}

/// Predictions in the shapes models write them: COCO results; a list of boxes that each name
/// their image; a list of images with their boxes; `{"predictions": [...]}`; or
/// `{"image.jpg": [boxes], ...}`.
fn collect_preds(v: &Value, out: &mut Vec<Pred>) {
    match v {
        Value::Array(items) => {
            for item in items {
                let Value::Object(m) = item else { continue };
                let list = BOX_LIST_KEYS.iter().find_map(|k| m.get(*k).and_then(Value::as_array));
                match list {
                    Some(list) if !is_box(m) || m.get("boxes").is_some_and(Value::is_array) => image_preds(m, list, id_of(m.get("image_id")).or_else(|| id_of(m.get("id"))), image_name_in(m), out),
                    _ => out.push(Pred { image_id: id_of(m.get("image_id")), image: image_name_in(m), fields: m.clone() }),
                }
            }
        }
        Value::Object(m) => {
            if let Some(list) = ["predictions", "detections", "results", "annotations", "images"].iter().find_map(|k| m.get(*k)).filter(|v| v.is_array()) {
                return collect_preds(list, out);
            }
            for (name, value) in m {
                match value {
                    Value::Array(list) => image_preds(m, list, None, Some(name.clone()), out),
                    Value::Object(inner) => {
                        if let Some(list) = BOX_LIST_KEYS.iter().find_map(|k| inner.get(*k).and_then(Value::as_array)) {
                            image_preds(inner, list, None, Some(image_name_in(inner).unwrap_or_else(|| name.clone())), out);
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn num(m: &Map<String, Value>, key: &str) -> Option<f64> {
    m.get(key).and_then(number).filter(|v| v.is_finite())
}

fn nums(v: &Value) -> Option<Vec<f64>> {
    v.as_array()?.iter().map(number).collect::<Option<Vec<f64>>>().filter(|a| a.len() >= 4)
}

/// Keys a box can be written with as separate numbers, on the prediction itself.
const CORNER_KEYS: &[&str] = &["x1", "y1", "x2", "y2", "xmin", "ymin", "xmax", "ymax", "x", "y", "left", "top", "width", "height", "w", "h"];

/// [x, y, w, h] from a prediction's box, in whichever way it's written.
fn pred_box(m: &Map<String, Value>) -> Option<Vec<f64>> {
    let xyxy = |a: &[f64]| vec![a[0], a[1], a[2] - a[0], a[3] - a[1]];
    let from_obj = |o: &Map<String, Value>| -> Option<Vec<f64>> {
        if let (Some(a), Some(b), Some(c), Some(d)) = (num(o, "x1"), num(o, "y1"), num(o, "x2"), num(o, "y2")) {
            return Some(xyxy(&[a, b, c, d]));
        }
        if let (Some(a), Some(b), Some(c), Some(d)) = (num(o, "xmin"), num(o, "ymin"), num(o, "xmax"), num(o, "ymax")) {
            return Some(xyxy(&[a, b, c, d]));
        }
        let x = num(o, "x").or_else(|| num(o, "left"))?;
        let y = num(o, "y").or_else(|| num(o, "top"))?;
        let w = num(o, "width").or_else(|| num(o, "w"))?;
        let h = num(o, "height").or_else(|| num(o, "h"))?;
        Some(vec![x, y, w, h])
    };
    let says_xyxy = ["bbox_format", "box_format", "format"].iter().any(|k| m.get(*k).and_then(Value::as_str).is_some_and(|f| f.eq_ignore_ascii_case("xyxy")));
    if let Some(b) = m.get("bbox").and_then(nums) {
        return Some(if says_xyxy { xyxy(&b) } else { b[..4].to_vec() });
    }
    for key in ["xyxy", "bbox_xyxy", "box_xyxy", "box"] {
        match m.get(key) {
            Some(Value::Array(_)) => {
                if let Some(b) = m.get(key).and_then(nums) {
                    return Some(xyxy(&b));
                }
            }
            Some(Value::Object(o)) => return from_obj(o),
            _ => {}
        }
    }
    if let Some(b) = m.get("xywh").and_then(nums) {
        return Some(b[..4].to_vec());
    }
    if let Some(Value::Object(o)) = m.get("rect").or_else(|| m.get("bbox")) {
        return from_obj(o);
    }
    from_obj(m)
}

/// A prediction's class: (number, name) as far as it says.
fn pred_class(m: &Map<String, Value>) -> (Option<Id>, Option<String>) {
    let id = id_of(m.get("category_id")).filter(|i| matches!(i, Id::Int(_)) || i.as_int().is_some());
    let mut name = None;
    let mut number = None;
    for key in CLASS_KEYS {
        match m.get(*key) {
            Some(Value::String(s)) if !s.trim().is_empty() && name.is_none() => name = Some(s.trim().to_string()),
            Some(Value::Number(n)) if number.is_none() => number = n.as_i64().map(Id::Int),
            Some(Value::Object(o)) if name.is_none() => name = o.get("name").and_then(Value::as_str).map(str::to_string),
            _ => {}
        }
    }
    (id.or(number), name)
}

/// Read a model's predictions. COCO results name images by `image_id`: they're matched to the
/// images of `paired` (the COCO or kwcoco set holding them). Predictions that name their image
/// file (or have no COCO set to go with) are matched to the images by name, like any label file.
pub fn read_results(bytes: &[u8], name: &str, source: &str, paired: Option<&LabelSet>, review: &mut Review) -> Result<LabelSet> {
    let v: Value = match serde_json::from_slice(bytes) {
        Ok(v) => v,
        // JSON lines: one prediction (or one image's) per line.
        Err(e) => {
            let text = String::from_utf8_lossy(bytes);
            let lines: Vec<Value> = text.lines().filter(|l| !l.trim().is_empty()).map(serde_json::from_str).collect::<std::result::Result<_, _>>().map_err(|_| e).with_context(|| format!("{name} isn't JSON"))?;
            Value::Array(lines)
        }
    };
    let mut preds = Vec::new();
    collect_preds(&v, &mut preds);
    preds.retain(|p| is_box(&p.fields) || pred_box(&p.fields).is_some());
    if preds.is_empty() {
        bail!("No predictions found in {name}. JetStream reads COCO results ([{{\"image_id\", \"category_id\", \"bbox\", \"score\"}}, …]) and lists of boxes that name their image file (\"file_name\" or \"image\").");
    }
    let mut set = LabelSet::new(name, Role::Predictions, Format::CocoResults, source);
    // By image id, when most predictions find their image in the COCO set.
    let by_id = paired.filter(|ps| {
        let ids: std::collections::HashSet<&Id> = ps.records.iter().map(|r| &r.id).collect();
        let hits = preds.iter().filter(|p| p.image_id.as_ref().is_some_and(|i| ids.contains(i) || i.as_int().is_some_and(|n| ids.contains(&Id::Int(n))))).count();
        hits > 0 && hits * 2 >= preds.len()
    });
    let mut rec_by_id: std::collections::HashMap<Id, u32> = std::collections::HashMap::new();
    if let Some(ps) = by_id {
        set.records = ps.records.iter().map(|r| Record { extra: None, added: false, ..r.clone() }).collect();
        set.categories = ps.categories.clone();
        set.cat_by_id = ps.cat_by_id.clone();
        rec_by_id = set.records.iter().enumerate().map(|(i, r)| (r.id.clone(), i as u32)).collect();
    } else {
        let numbers_only = preds.iter().all(|p| p.image.is_none());
        if let Some(ps) = paired {
            set.warnings.push(format!("Fewer than half of the predictions' image ids are in {}: they were matched to the images by file name instead.", ps.name));
            set.categories = ps.categories.clone();
            set.cat_by_id = ps.cat_by_id.clone();
        } else if numbers_only {
            set.warnings.push("These predictions name images only by number (image_id), and there's no COCO file with them that lists the images: they were matched to file names by number (12 matches 000012.jpg). Add the COCO file they belong to for exact matching.".into());
        }
        for p in &preds {
            let Some(file) = p.image.clone().or_else(|| p.image_id.as_ref().map(Id::to_string)) else { continue };
            let key = Id::Text(file.clone());
            if !rec_by_id.contains_key(&key) {
                rec_by_id.insert(key.clone(), set.records.len() as u32);
                set.records.push(Record { id: key, file_name: file, width: None, height: None, video_id: None, frame_index: None, extra: None, image: u32::MAX, added: false });
            }
        }
    }
    // Classes: by number when the COCO set (or the file) says which, else by name.
    let mut by_name: std::collections::HashMap<String, Id> = set.categories.iter().filter_map(|c| review.categories.get(c.shared as usize).map(|cat| (cat.name.to_lowercase(), c.id.clone()))).collect();
    let mut next = set.categories.iter().filter_map(|c| c.id.as_int()).max().unwrap_or(0) + 1;
    let mut raws = Vec::with_capacity(preds.len());
    let mut all_small = true;
    for p in preds {
        let image_id = if by_id.is_some() {
            match p.image_id {
                // "12" for an image listed as 12.
                Some(i) if !rec_by_id.contains_key(&i) => i.as_int().map(Id::Int).filter(|n| rec_by_id.contains_key(n)).unwrap_or(i),
                Some(i) => i,
                None => continue,
            }
        } else {
            match p.image.clone().or_else(|| p.image_id.as_ref().map(Id::to_string)) {
                Some(f) => Id::Text(f),
                None => continue,
            }
        };
        let (class_num, label) = pred_class(&p.fields);
        let category = match (class_num, label) {
            (Some(n), _) if set.cat_by_id.contains_key(&n) || (by_id.is_some() && !matches!(&n, Id::Text(_))) => Some(n),
            (n, Some(label)) => {
                let key = label.to_lowercase();
                Some(if let Some(id) = by_name.get(&key) {
                    id.clone()
                } else {
                    let id = match n {
                        Some(n) if !set.cat_by_id.contains_key(&n) => n,
                        _ => {
                            next += 1;
                            Id::Int(next - 1)
                        }
                    };
                    let shared = review.category(&label, None);
                    set.cat_by_id.insert(id.clone(), shared);
                    set.categories.push(SetCategory { id: id.clone(), shared, extra: None });
                    by_name.insert(key, id.clone());
                    id
                })
            }
            (Some(n), None) => {
                let shared = review.category(&format!("class {n}"), None);
                set.cat_by_id.insert(n.clone(), shared);
                set.categories.push(SetCategory { id: n.clone(), shared, extra: None });
                Some(n)
            }
            (None, None) => None,
        };
        let mut fields = p.fields;
        let bbox = pred_box(&fields);
        // Read from separate numbers: those go (an edited box is written as bbox).
        let boxed = BOX_KEYS.iter().any(|k| fields.get(*k).is_some_and(|v| v.is_array() || v.is_object()));
        if bbox.is_some() && !boxed {
            for k in CORNER_KEYS {
                fields.remove(*k);
            }
        }
        // The class is kept as the category (written back by name for named predictions).
        if by_id.is_none() {
            for k in CLASS_KEYS {
                fields.remove(*k);
            }
        }
        if let Some(b) = &bbox {
            all_small &= b.iter().all(|v| (0.0..=1.0001).contains(v));
        }
        let score = SCORE_KEYS.iter().find_map(|k| num(&fields, k));
        let segmentation = fields.remove("segmentation").or_else(|| {
            let pts = fields.get("polygon").or_else(|| fields.get("points"))?;
            let flat: Vec<f64> = match pts.as_array()?.first()? {
                Value::Array(_) => pts.as_array()?.iter().filter_map(|p| Some([number(p.get(0)?)?, number(p.get(1)?)?])).flatten().collect(),
                _ => pts.as_array()?.iter().filter_map(number).collect(),
            };
            (flat.len() >= 6).then(|| json!([flat]))
        });
        let keypoints = fields.remove("keypoints");
        let id = id_of(fields.get("id")).filter(|i| matches!(i, Id::Int(_)));
        for k in ["bbox", "box", "xyxy", "bbox_xyxy", "box_xyxy", "xywh", "rect", "bbox_format", "box_format", "category_id", "image_id", "id", "score", "confidence", "conf", "probability", "prob", "polygon", "points"] {
            fields.remove(k);
        }
        raws.push(RawAnn { id, image_id, category_id: category, bbox, segmentation, score, track_id: None, keypoints, area: None, extra: fields });
    }
    if by_id.is_none() && all_small && !raws.is_empty() {
        set.units = super::Units::Normalized;
        set.warnings.push("Every box value is between 0 and 1: they were read as fractions of each picture's width and height.".into());
    }
    add_anns(&mut set, raws, &rec_by_id, review);
    Ok(set)
}

// ----- writing -----

/// A number as written: the shortest form that reads back as the same f32 (0.9, not
/// 0.8999999761581421).
fn round(v: f32) -> Value {
    if !v.is_finite() {
        return Value::Null;
    }
    json!(v.to_string().parse::<f64>().unwrap_or(0.0))
}

/// A pixel coordinate: to a thousandth of a pixel (normalized labels times the image size
/// would otherwise write 30.000002).
fn coord(v: f32) -> Value {
    if !v.is_finite() {
        return Value::Null;
    }
    json!((v as f64 * 1000.0).round() / 1000.0)
}

fn bbox_value(b: [f32; 4]) -> Value {
    Value::Array(b.iter().map(|v| coord(*v)).collect())
}

/// Shoelace area of the rings (summed).
pub fn poly_area(rings: &[Vec<f32>]) -> f64 {
    rings
        .iter()
        .map(|r| {
            let n = r.len() / 2;
            let mut a = 0.0f64;
            for i in 0..n {
                let j = (i + 1) % n;
                a += r[2 * i] as f64 * r[2 * j + 1] as f64 - r[2 * j] as f64 * r[2 * i + 1] as f64;
            }
            a.abs() / 2.0
        })
        .sum()
}

/// The segmentation to write: as given when unchanged, else the rings in the file's style.
fn segmentation_value(ann: &Ann, style: Format) -> Option<Value> {
    let raw = ann.more.as_ref().and_then(|m| m.seg_raw.as_deref());
    // The file's own segmentation (RLE masks included) until an outline replaces it: an edit
    // that only moves the box keeps the mask.
    if !ann.edited || ann.poly.is_none() {
        if let Some(text) = raw {
            return serde_json::from_str(text).ok();
        }
    }
    let rings = ann.poly.as_ref()?;
    Some(match style {
        Format::Kwcoco => {
            let pts = |r: &Vec<f32>| Value::Array(r.chunks_exact(2).map(|p| json!([coord(p[0]), coord(p[1])])).collect());
            if rings.len() == 1 {
                json!({ "exterior": pts(&rings[0]), "interiors": [] })
            } else {
                Value::Array(rings.iter().map(|r| json!({ "exterior": pts(r), "interiors": [] })).collect())
            }
        }
        _ => Value::Array(rings.iter().map(|r| Value::Array(r.iter().map(|v| coord(*v)).collect())).collect()),
    })
}

/// A set's category id for a shared category (a new id after the largest if the set lacks it).
pub(crate) fn category_ids(review: &Review, set: &LabelSet) -> std::collections::HashMap<u32, Id> {
    let mut ids: std::collections::HashMap<u32, Id> = std::collections::HashMap::new();
    for c in &set.categories {
        ids.entry(c.shared).or_insert_with(|| c.id.clone());
    }
    let mut next = set.categories.iter().filter_map(|c| c.id.as_int()).max().unwrap_or(0) + 1;
    for ann in set.live() {
        ids.entry(ann.category).or_insert_with(|| {
            next += 1;
            Id::Int(next - 1)
        });
    }
    let _ = review;
    ids
}

/// Options for a written version.
#[derive(Debug, Clone, Copy)]
pub struct WriteOptions {
    /// Leave out images marked Excluded (and their annotations).
    pub drop_excluded: bool,
    /// Prediction scores at or above this only (predictions sets).
    pub min_score: Option<f32>,
}

impl Default for WriteOptions {
    fn default() -> Self {
        Self { drop_excluded: true, min_score: None }
    }
}

pub(crate) fn excluded(review: &Review, image: u32) -> bool {
    review.states.get(image as usize).is_some_and(|s| s.status == Status::Excluded)
}

fn keep_ann(review: &Review, set: &LabelSet, ann: &Ann, opts: &WriteOptions) -> bool {
    if ann.deleted || (opts.drop_excluded && excluded(review, set.image_of(ann))) {
        return false;
    }
    match (opts.min_score, ann.score()) {
        (Some(min), Some(s)) => s >= min,
        _ => true,
    }
}

/// Annotations as COCO records (pixel units: normalized sets are converted with image sizes).
fn ann_value(review: &Review, set: &LabelSet, ann: &Ann, cat_ids: &std::collections::HashMap<u32, Id>, rec_ids: &[Id], style: Format) -> Option<Value> {
    let rec = &set.records[ann.rec as usize];
    let image = review.images.get(rec.image as usize);
    let size = image.and_then(|i| i.size());
    let scale = |v: &[f32; 4]| -> Option<[f32; 4]> {
        match set.units {
            super::Units::Pixels => Some(*v),
            super::Units::Normalized => {
                let (w, h) = size?;
                Some([v[0] * w as f32, v[1] * h as f32, v[2] * w as f32, v[3] * h as f32])
            }
        }
    };
    let mut out = extra_map(ann.more.as_ref().and_then(|m| m.extra.as_deref()));
    let id_override = out.remove("id");
    out.insert("id".into(), id_override.unwrap_or_else(|| json!(ann.id)));
    out.insert("image_id".into(), serde_json::to_value(&rec_ids[ann.rec as usize]).ok()?);
    out.insert("category_id".into(), serde_json::to_value(cat_ids.get(&ann.category)?).ok()?);
    let bbox = ann.bounds().and_then(|b| scale(&b));
    if let Some(b) = bbox {
        out.insert("bbox".into(), bbox_value(b));
    }
    let pixel_poly = ann.poly.as_ref().and_then(|rings| match set.units {
        super::Units::Pixels => Some(rings.as_ref().clone()),
        super::Units::Normalized => {
            let (w, h) = size?;
            Some(rings.iter().map(|r| r.chunks_exact(2).flat_map(|p| [p[0] * w as f32, p[1] * h as f32]).collect()).collect())
        }
    });
    let shown = Ann { poly: pixel_poly.clone().map(Box::new), ..ann.clone() };
    if let Some(seg) = segmentation_value(&shown, style) {
        out.insert("segmentation".into(), seg);
    }
    let area = match (ann.edited || set.units == super::Units::Normalized, ann.more.as_ref().and_then(|m| m.area)) {
        (false, Some(a)) => Some(a),
        _ => pixel_poly.as_ref().map(|r| poly_area(r)).filter(|a| *a > 0.0).or_else(|| bbox.map(|b| (b[2] * b[3]) as f64)),
    };
    if let Some(a) = area {
        out.insert("area".into(), json!(a));
    }
    if style != Format::CocoResults && !out.contains_key("iscrowd") && style == Format::Coco {
        out.insert("iscrowd".into(), json!(0));
    }
    if let Some(s) = ann.score() {
        out.insert("score".into(), round(s));
    }
    if let Some(m) = &ann.more {
        if let Some(t) = &m.track {
            out.insert("track_id".into(), t.parse::<i64>().map(Value::from).unwrap_or_else(|_| Value::String(t.clone())));
        }
        if let Some(k) = &m.keypoints {
            out.insert("keypoints".into(), Value::Array(k.iter().map(|v| coord(*v)).collect()));
        }
    }
    Some(Value::Object(out))
}

/// Write a set as COCO or kwcoco (`style`), with its edits, or as COCO results.
pub fn write(review: &Review, set_idx: usize, style: Format, opts: &WriteOptions) -> Result<Value> {
    let set = review.sets.get(set_idx).context("no such label set")?;
    if !matches!(style, Format::Coco | Format::Kwcoco | Format::CocoResults) {
        bail!("not a COCO style");
    }
    let cat_ids = category_ids(review, set);
    // YOLO sets name records by label file: number them, and name the image instead.
    let from_yolo = set.format == Format::Yolo;
    let rec_ids: Vec<Id> = set.records.iter().enumerate().map(|(i, r)| if from_yolo { Id::Int(i as i64 + 1) } else { r.id.clone() }).collect();
    let anns: Vec<Value> = set.anns.iter().filter(|a| keep_ann(review, set, a, opts)).filter_map(|a| ann_value(review, set, a, &cat_ids, &rec_ids, style)).collect();
    if style == Format::CocoResults {
        // Predictions read by image name (no COCO file to give ids): each says its image's
        // name and its class's name, as they were read.
        let named = set.format == Format::CocoResults && !set.records.is_empty() && set.records.iter().all(|r| matches!(&r.id, Id::Text(t) if *t == r.file_name));
        if !named {
            return Ok(Value::Array(anns));
        }
        let out = set
            .anns
            .iter()
            .filter(|a| keep_ann(review, set, a, opts))
            .filter_map(|a| ann_value(review, set, a, &cat_ids, &rec_ids, style).map(|v| (a, v)))
            .map(|(a, mut v)| {
                if let Value::Object(m) = &mut v {
                    m.remove("image_id");
                    if !IMAGE_KEYS.iter().any(|k| m.contains_key(*k)) {
                        m.insert("file_name".into(), Value::String(set.records[a.rec as usize].file_name.clone()));
                    }
                    if let Some(c) = review.categories.get(a.category as usize) {
                        m.insert("category_name".into(), Value::String(c.name.clone()));
                    }
                }
                v
            })
            .collect();
        return Ok(Value::Array(out));
    }
    let with_anns: std::collections::HashSet<u32> = set.anns.iter().filter(|a| keep_ann(review, set, a, opts)).map(|a| a.rec).collect();
    let mut images = Vec::with_capacity(set.records.len());
    for (i, rec) in set.records.iter().enumerate() {
        if rec.added && !with_anns.contains(&(i as u32)) {
            continue;
        }
        if opts.drop_excluded && excluded(review, rec.image) {
            continue;
        }
        let mut out = extra_map(rec.extra.as_deref());
        out.insert("id".into(), serde_json::to_value(&rec_ids[i])?);
        let file_name = if from_yolo {
            review.images.get(rec.image as usize).and_then(|img| img.object.as_ref()).map(|o| o.path.clone()).unwrap_or_else(|| super::yolo::image_path_for(&rec.file_name))
        } else {
            rec.file_name.clone()
        };
        out.insert("file_name".into(), Value::String(file_name));
        let size = review.images.get(rec.image as usize).and_then(|img| img.size());
        let (w, h) = match (rec.width, rec.height) {
            (Some(w), Some(h)) => (Some(w), Some(h)),
            _ => size.map(|(w, h)| (Some(w), Some(h))).unwrap_or((None, None)),
        };
        if let Some(w) = w {
            out.insert("width".into(), json!(w));
        }
        if let Some(h) = h {
            out.insert("height".into(), json!(h));
        }
        if let Some(v) = &rec.video_id {
            out.insert("video_id".into(), serde_json::to_value(v)?);
        }
        if let Some(f) = rec.frame_index {
            out.insert("frame_index".into(), json!(f));
        }
        images.push(Value::Object(out));
    }
    // Categories: the set's own (with current names), then any it gained through edits.
    let mut categories = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for c in &set.categories {
        if !seen.insert(c.shared) {
            continue;
        }
        let mut out = extra_map(c.extra.as_deref());
        out.insert("id".into(), serde_json::to_value(&c.id)?);
        out.insert("name".into(), Value::String(review.categories[c.shared as usize].name.clone()));
        categories.push(Value::Object(out));
    }
    let mut added: Vec<(&u32, &Id)> = cat_ids.iter().filter(|(shared, _)| !seen.contains(*shared)).collect();
    added.sort_by_key(|(shared, _)| **shared);
    for (shared, id) in added {
        let c = &review.categories[*shared as usize];
        let mut out = Map::new();
        out.insert("id".into(), serde_json::to_value(id)?);
        out.insert("name".into(), Value::String(c.name.clone()));
        if let Some(sc) = &c.supercategory {
            out.insert("supercategory".into(), Value::String(sc.clone()));
        }
        categories.push(Value::Object(out));
    }
    let mut top = Map::new();
    for (k, v) in &set.top_extra {
        if let Ok(value) = serde_json::from_str(v) {
            top.insert(k.clone(), value);
        }
    }
    top.insert("categories".into(), Value::Array(categories));
    top.insert("images".into(), Value::Array(images));
    top.insert("annotations".into(), Value::Array(anns));
    Ok(Value::Object(top))
}
