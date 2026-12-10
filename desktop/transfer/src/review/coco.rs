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

/// Read COCO results (a list of predictions) against `paired`, the set holding the images.
pub fn read_results(bytes: &[u8], name: &str, source: &str, paired: &LabelSet, review: &mut Review) -> Result<LabelSet> {
    let raw: Vec<RawAnn> = serde_json::from_slice(bytes).with_context(|| format!("{name} isn't a COCO results file (a list of predictions)"))?;
    let mut set = LabelSet::new(name, Role::Predictions, Format::CocoResults, source);
    set.records = paired.records.iter().map(|r| Record { extra: None, added: false, ..r.clone() }).collect();
    set.categories = paired.categories.clone();
    set.cat_by_id = paired.cat_by_id.clone();
    let rec_by_id = set.records.iter().enumerate().map(|(i, r)| (r.id.clone(), i as u32)).collect();
    add_anns(&mut set, raw, &rec_by_id, review);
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
        return Ok(Value::Array(anns));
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
