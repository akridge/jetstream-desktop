//! VIAME CSV, the detection and track format of VIAME and DIVE (Kitware). One row per box:
//!
//! ```text
//! # 1: Detection or Track-id,2: Video or Image Identifier,3: Unique Frame Identifier,4-7: Img-bbox(TL_x,TL_y,BR_x,BR_y),8: Detection or Length Confidence,9: Target Length (0 or -1 if invalid),10-11+: Repeated Species,Confidence Pairs or Attributes
//! # metadata,fps: 10,"exported_by: dive:python"
//! 3,img_0001.png,0,120,44,210,130,0.92,-1,scallop,0.92,starfish,0.05
//! 7,00:00:01.500000,15,10,20,60,90,1,-1,fish,1,(poly) 10 20 60 20 60 90 10 90,(atr) occluded true
//! ```
//!
//! The second column names an image, a video, or a time in a video (its frame then comes from
//! the third column). Times go with the video the file is named after (`clip.csv`,
//! `clip_tracks.csv` for `clip.mp4`), or the only video there is. The class is the most
//! confident species; the others, the length and the attributes are kept as they were and
//! written back with the box.

use std::collections::{BTreeMap, HashMap};

use anyhow::{bail, Result};
use serde_json::{json, Map, Value};

use super::coco::WriteOptions;
use super::{extra_map, extra_text, is_image_name, is_video_name, Ann, AnnMore, Format, Id, LabelSet, Record, Review, Role, SetCategory, Units};

pub const HEADER: &str = "# 1: Detection or Track-id,2: Video or Image Identifier,3: Unique Frame Identifier,4-7: Img-bbox(TL_x,TL_y,BR_x,BR_y),8: Detection or Length Confidence,9: Target Length (0 or -1 if invalid),10-11+: Repeated Species,Confidence Pairs or Attributes";

/// Endings of a CSV's name that aren't part of its video's name.
const NAME_SUFFIXES: &[&str] = &["_tracks", "_track", "_detections", "_dets", "_viame", "_dive", "_annotations", "_annots", "_output", "_results", ".viame"];

fn num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// A data row: at least nine fields, the third to ninth numbers.
fn is_row(fields: &[String]) -> bool {
    fields.len() >= 9 && fields[2..9].iter().all(|f| num(f).is_some()) && fields[0].trim().parse::<i64>().is_ok()
}

/// Does this text look like VIAME CSV (its header, or rows shaped like it)?
pub fn looks_like(text: &str) -> bool {
    let mut rows = 0;
    for line in text.lines().take(50) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('#') {
            if line.contains("Detection or Track-id") || line.contains("Video or Image Identifier") {
                return true;
            }
            continue;
        }
        let fields = super::sites::parse_csv(line, ',').into_iter().next().unwrap_or_default();
        if !is_row(&fields) {
            return false;
        }
        rows += 1;
        if rows >= 3 {
            return true;
        }
    }
    rows > 0
}

/// Predictions rather than ground truth: some confidence below 1 in the first rows.
pub fn has_scores(text: &str) -> bool {
    text.lines().filter(|l| !l.trim_start().starts_with('#')).take(200).filter_map(|l| super::sites::parse_csv(l, ',').into_iter().next()).filter(|f| is_row(f)).any(|f| num(&f[7]).is_some_and(|c| (0.0..0.999).contains(&c)))
}

/// "fps: 10" in a metadata comment.
fn fps_in(line: &str) -> Option<f64> {
    let at = line.find("fps")?;
    let rest = line[at + 3..].trim_start_matches([':', ' ', '"', '=']);
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
    num(&rest[..end]).filter(|f| *f > 0.0)
}

/// The video a file of times is for, from the file's own name.
pub fn video_name_for(source: &str) -> String {
    let base = super::basename(source.trim_end_matches(['/', '\\']));
    let mut name = base.strip_suffix(".csv").or_else(|| base.strip_suffix(".CSV")).unwrap_or(base).to_string();
    for suffix in NAME_SUFFIXES {
        if name.to_ascii_lowercase().ends_with(suffix) && name.len() > suffix.len() {
            name.truncate(name.len() - suffix.len());
            break;
        }
    }
    name
}

/// Read a VIAME CSV file into a label set.
pub fn read(text: &str, name: &str, role: Role, source: &str, review: &mut Review) -> Result<LabelSet> {
    let mut set = LabelSet::new(name, role, Format::ViameCsv, source);
    set.units = Units::Pixels;
    let mut fps = None;
    let mut comments = Vec::new();
    let mut body = String::with_capacity(text.len());
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('#') {
            if fps.is_none() {
                fps = fps_in(t);
            }
            if !t.contains("Detection or Track-id") {
                comments.push(t.to_string());
            }
        } else if !t.is_empty() {
            body.push_str(line);
            body.push('\n');
        }
    }
    let rows = super::sites::parse_csv(&body, ',');
    let video = video_name_for(source);
    let mut videos: BTreeMap<String, Id> = BTreeMap::new();
    let mut rec_of: HashMap<(String, i64), u32> = HashMap::new();
    let mut cat_of: HashMap<String, Id> = HashMap::new();
    let mut seen_ids: HashMap<i64, usize> = HashMap::new();
    let mut bad = 0usize;
    let mut parsed = Vec::with_capacity(rows.len());
    for fields in rows {
        if !is_row(&fields) {
            bad += 1;
            continue;
        }
        let id: i64 = fields[0].trim().parse().unwrap_or(0);
        *seen_ids.entry(id).or_default() += 1;
        parsed.push(fields);
    }
    // An id on several rows is a track (the same object over frames).
    let tracks = seen_ids.values().any(|&n| n > 1);
    let mut next_id = 1i64;
    for fields in parsed {
        let id: i64 = fields[0].trim().parse().unwrap_or(0);
        let what = fields[1].trim().to_string();
        let frame = num(&fields[2]).map(|f| f as i64).unwrap_or(0);
        let (x1, y1, x2, y2) = (num(&fields[3]).unwrap_or(0.0), num(&fields[4]).unwrap_or(0.0), num(&fields[5]).unwrap_or(0.0), num(&fields[6]).unwrap_or(0.0));
        let confidence = num(&fields[7]);
        let length = num(&fields[8]).filter(|l| *l > 0.0);
        // Species and confidence pairs, then attributes ("(poly) ...", "(atr) ...", ...).
        let mut classes: Vec<(String, f64)> = Vec::new();
        let mut attrs: Vec<String> = Vec::new();
        let mut poly: Option<Vec<f32>> = None;
        let mut i = 9;
        while i < fields.len() {
            let f = fields[i].trim();
            if f.is_empty() {
                i += 1;
                continue;
            }
            if f.starts_with('(') {
                if let Some(points) = f.strip_prefix("(poly)") {
                    let pts: Vec<f32> = points.split_whitespace().filter_map(|v| v.parse::<f32>().ok()).collect();
                    if pts.len() >= 6 && poly.is_none() {
                        poly = Some(pts);
                        i += 1;
                        continue;
                    }
                }
                attrs.push(f.to_string());
                i += 1;
                continue;
            }
            match fields.get(i + 1).and_then(|c| num(c)) {
                Some(c) => {
                    classes.push((f.to_string(), c));
                    i += 2;
                }
                None => {
                    classes.push((f.to_string(), confidence.unwrap_or(1.0)));
                    i += 1;
                }
            }
        }
        classes.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        // The record: an image by name, else a frame of a video.
        let video_frame = !is_image_name(&what) && (is_video_name(&what) || what.is_empty() || what.chars().all(|c| c.is_ascii_digit() || matches!(c, ':' | '.' | '-')));
        let key = if video_frame { (if is_video_name(&what) { what.clone() } else { video.clone() }, frame) } else { (what.clone(), -1) };
        let rec = match rec_of.get(&key) {
            Some(&r) => r,
            None => {
                let (video_id, frame_index, extra) = if video_frame {
                    let next = Id::Int(videos.len() as i64 + 1);
                    let vid = videos.entry(key.0.clone()).or_insert(next).clone();
                    (Some(vid), Some(frame.max(0) as u32), None)
                } else {
                    let mut m = Map::new();
                    m.insert("frame".into(), json!(frame));
                    (None, None, extra_text(m))
                };
                let r = set.records.len() as u32;
                set.records.push(Record { id: Id::Int(r as i64 + 1), file_name: what.clone(), width: None, height: None, video_id, frame_index, extra, image: u32::MAX, added: false });
                rec_of.insert(key, r);
                r
            }
        };
        let label = classes.first().map(|c| c.0.clone()).unwrap_or_else(|| "unlabeled".into());
        let cat_id = match cat_of.get(&label) {
            Some(c) => c.clone(),
            None => {
                let cid = Id::Int(cat_of.len() as i64 + 1);
                let shared = review.category(&label, None);
                set.cat_by_id.insert(cid.clone(), shared);
                set.categories.push(SetCategory { id: cid.clone(), shared, extra: None });
                cat_of.insert(label.clone(), cid.clone());
                cid
            }
        };
        let ann_id = if tracks { next_id } else { id };
        next_id += 1;
        let mut ann = Ann::new(ann_id, rec, set.cat_by_id[&cat_id]);
        ann.bbox = Some([x1.min(x2) as f32, y1.min(y2) as f32, (x2 - x1).abs() as f32, (y2 - y1).abs() as f32]);
        // A model's boxes: the detection's confidence (else the class's), unless it's an invalid -1.
        if role == Role::Predictions {
            if let Some(c) = confidence.filter(|c| *c >= 0.0).or_else(|| classes.first().map(|c| c.1)) {
                ann.score = c as f32;
            }
        }
        ann.poly = poly.map(|p| Box::new(vec![p]));
        let mut extra = Map::new();
        if let Some(l) = length {
            extra.insert("length".into(), json!(l));
        }
        if classes.len() > 1 {
            extra.insert("classes".into(), Value::Array(classes.iter().map(|(n, c)| json!([n, c])).collect()));
        }
        if !attrs.is_empty() {
            extra.insert("attributes".into(), json!(attrs));
        }
        let more = AnnMore { track: tracks.then(|| id.to_string()), extra: extra_text(extra), ..Default::default() };
        if more != AnnMore::default() {
            ann.more = Some(Box::new(more));
        }
        set.anns.push(ann);
    }
    if set.records.is_empty() && bad == 0 {
        bail!("{name} has no rows: a VIAME CSV file has one box per line");
    }
    if !tracks {
        // Ids repeated across sets aren't a problem; within one, every box needs its own.
        let mut ids: Vec<i64> = set.anns.iter().map(|a| a.id).collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.len() != set.anns.len() {
            for (i, a) in set.anns.iter_mut().enumerate() {
                a.id = i as i64 + 1;
            }
        }
    }
    set.videos = videos.into_iter().map(|(n, id)| (id, n, fps)).collect();
    if !comments.is_empty() {
        set.top_extra.push(("comments".into(), serde_json::to_string(&comments).unwrap_or_default().into_boxed_str()));
    }
    if bad > 0 {
        set.warnings.push(format!("{bad} lines aren't VIAME CSV rows (id, image or time, frame, four box corners, confidence, length) and were left out."));
    }
    Ok(set)
}

/// "00:01:02.500000": a frame's time in its video.
fn time_of(frame: u32, fps: f64) -> String {
    let t = frame as f64 / fps;
    let (h, m) = ((t / 3600.0).floor(), ((t % 3600.0) / 60.0).floor());
    format!("{:02}:{:02}:{:09.6}", h as u64, m as u64, t % 60.0)
}

/// A CSV field, quoted when it must be.
fn field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// A set written as VIAME CSV (pixel boxes: a set in 0–1 units needs its images' sizes).
/// Returns (text, images, labels, left out for want of a size).
pub fn write(review: &Review, set_idx: usize, opts: &WriteOptions) -> Result<(String, usize, usize, usize)> {
    let set = review.sets.get(set_idx).ok_or_else(|| anyhow::anyhow!("no such label set"))?;
    let fps = set.videos.iter().find_map(|v| v.2).or_else(|| review.images.iter().find_map(|i| i.fps));
    let mut out = String::new();
    out.push_str(HEADER);
    out.push('\n');
    let mut meta = vec!["# metadata".to_string()];
    if let Some(f) = fps {
        meta.push(format!("fps: {}", number(f)));
    }
    meta.push(field(&format!("exported_by: JetStream {}", env!("CARGO_PKG_VERSION"))));
    out.push_str(&meta.join(","));
    out.push('\n');
    // Images without a frame number get one by their order.
    let mut order: Vec<(String, u32)> = set.records.iter().enumerate().filter(|(_, r)| r.video_id.is_none()).map(|(i, r)| (r.file_name.clone(), i as u32)).collect();
    order.sort();
    let image_frame: HashMap<u32, i64> = order.iter().enumerate().map(|(n, (_, r))| (*r, n as i64)).collect();
    let short_names = set.records.iter().filter(|r| !r.added).all(|r| !r.file_name.contains('/'));
    let mut rows: Vec<(i64, i64, String)> = Vec::new();
    let mut images = std::collections::HashSet::new();
    let mut no_size = 0usize;
    for ann in set.anns.iter().filter(|a| !a.deleted) {
        let rec = &set.records[ann.rec as usize];
        if opts.drop_excluded && super::coco::excluded(review, rec.image) {
            continue;
        }
        if let (Some(min), Some(s)) = (opts.min_score, ann.score()) {
            if s < min {
                continue;
            }
        }
        let image = review.images.get(rec.image as usize);
        let scale = match set.units {
            Units::Pixels => Some((1.0, 1.0)),
            Units::Normalized => image.and_then(|i| i.size()).map(|(w, h)| (w as f32, h as f32)),
        };
        let Some((sx, sy)) = scale else {
            no_size += 1;
            continue;
        };
        let Some(b) = ann.bounds() else { continue };
        let extra = extra_map(ann.more.as_ref().and_then(|m| m.extra.as_deref()));
        let id = ann.track().and_then(|t| t.parse::<i64>().ok()).unwrap_or(ann.id);
        let (what, frame) = match (rec.video_id.as_ref(), rec.frame_index) {
            (Some(_), Some(f)) => (rec.file_name.clone(), f as i64),
            // A frame of a video the file didn't list: its time, when the frame rate is known.
            (None, Some(f)) if is_video_name(&rec.file_name) => match image.and_then(|i| i.fps).or(fps) {
                Some(rate) => (time_of(f, rate), f as i64),
                None => (super::basename(&rec.file_name).to_string(), f as i64),
            },
            _ => {
                let name = if rec.added && short_names { super::basename(&rec.file_name).to_string() } else { rec.file_name.clone() };
                let frame = extra_map(rec.extra.as_deref()).get("frame").and_then(Value::as_i64).unwrap_or_else(|| image_frame.get(&ann.rec).copied().unwrap_or(0));
                (name, frame)
            }
        };
        let class = review.categories.get(ann.category as usize).map(|c| c.name.clone()).unwrap_or_else(|| "unlabeled".into());
        let score = ann.score().map(f64::from).unwrap_or(1.0);
        let mut cols = vec![
            id.to_string(),
            field(&what),
            frame.to_string(),
            number((b[0] * sx) as f64),
            number((b[1] * sy) as f64),
            number(((b[0] + b[2]) * sx) as f64),
            number(((b[1] + b[3]) * sy) as f64),
            number(score),
            extra.get("length").and_then(Value::as_f64).map(number).unwrap_or_else(|| "-1".into()),
            field(&class),
            number(score),
        ];
        // The other species as they were (the one now chosen, if edited, comes first).
        for pair in extra.get("classes").and_then(Value::as_array).into_iter().flatten() {
            if let (Some(n), Some(c)) = (pair.get(0).and_then(Value::as_str), pair.get(1).and_then(Value::as_f64)) {
                if n != class {
                    cols.push(field(n));
                    cols.push(number(c));
                }
            }
        }
        if let Some(ring) = ann.poly.as_ref().and_then(|r| r.first()) {
            let pts: Vec<String> = ring.chunks_exact(2).flat_map(|p| [number((p[0] * sx) as f64), number((p[1] * sy) as f64)]).collect();
            cols.push(field(&format!("(poly) {}", pts.join(" "))));
        }
        for a in extra.get("attributes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            cols.push(field(a));
        }
        images.insert(ann.rec);
        rows.push((frame, id, cols.join(",")));
    }
    rows.sort_by_key(|r| (r.0, r.1));
    let labels = rows.len();
    for (_, _, row) in rows {
        out.push_str(&row);
        out.push('\n');
    }
    Ok((out, images.len(), labels, no_size))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# 1: Detection or Track-id,2: Video or Image Identifier,3: Unique Frame Identifier,4-7: Img-bbox(TL_x,TL_y,BR_x,BR_y),8: Detection or Length Confidence,9: Target Length (0 or -1 if invalid),10-11+: Repeated Species,Confidence Pairs or Attributes\n\
# metadata,fps: 10,\"exported_by: dive:python\"\n\
0,img_0001.png,0,120,44,210,130,0.92,-1,scallop,0.92,starfish,0.05\n\
1,img_0001.png,0,10,10,20,30,0.40,12.5,starfish,0.4,(poly) 10 10 20 10 20 30 10 30,(atr) occluded true\n\
2,img_0002.png,1,5,5,15,15,0.7,-1,scallop,0.7\n";

    #[test]
    fn reads_detections_on_images() {
        assert!(looks_like(SAMPLE));
        assert!(has_scores(SAMPLE));
        let mut review = Review::default();
        let set = read(SAMPLE, "model", Role::Predictions, "gs://b/run/detections.csv", &mut review).unwrap();
        assert_eq!((set.records.len(), set.anns.len()), (2, 3));
        assert_eq!(set.anns[0].bbox, Some([120.0, 44.0, 90.0, 86.0]));
        assert!((set.anns[0].score - 0.92).abs() < 1e-6);
        assert_eq!(review.categories[set.anns[0].category as usize].name, "scallop");
        assert_eq!(set.anns[1].poly.as_ref().unwrap()[0].len(), 8);
        assert!(set.anns[0].track().is_none(), "one row per id: detections, not tracks");
        let extra = extra_map(set.anns[1].more.as_ref().unwrap().extra.as_deref());
        assert_eq!(extra["length"], json!(12.5));
        assert_eq!(extra["attributes"], json!(["(atr) occluded true"]));
        assert_eq!(set.videos, vec![]);
    }

    #[test]
    fn reads_tracks_on_video_frames() {
        let text = "# metadata,fps: 5\n7,00:00:00.000,0,1,2,11,12,1,-1,fish,1\n7,00:00:00.200,1,2,3,12,13,1,-1,fish,1\n9,00:00:00.200,1,50,50,60,60,1,-1,crab,1\n";
        assert!(looks_like(text) && !has_scores(text));
        let mut review = Review::default();
        let set = read(text, "gt", Role::GroundTruth, "gs://b/labels/clip_tracks.csv", &mut review).unwrap();
        assert_eq!(set.videos, vec![(Id::Int(1), "clip".to_string(), Some(5.0))]);
        assert_eq!(set.records.len(), 2);
        assert_eq!((set.records[1].video_id.clone(), set.records[1].frame_index), (Some(Id::Int(1)), Some(1)));
        assert_eq!(set.anns.iter().map(|a| a.track()).collect::<Vec<_>>(), vec![Some("7"), Some("7"), Some("9")]);
        let ids: std::collections::HashSet<i64> = set.anns.iter().map(|a| a.id).collect();
        assert_eq!(ids.len(), 3, "boxes keep ids of their own");
    }

    #[test]
    fn not_viame() {
        assert!(!looks_like("site,lat,lon\nA,19.5,-155.9\n"));
        assert!(!looks_like("path,site\ngs://b/a.jpg,A\n"));
        assert_eq!(video_name_for("gs://b/x/clip.mp4.csv"), "clip.mp4");
        assert_eq!(video_name_for("C:\\data\\dive_DETECTIONS.csv"), "dive");
    }
}
