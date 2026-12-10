//! YOLO labels: one text file per image (same name, `.txt`), usually in a `labels/` folder next
//! to `images/`, with class names in `data.yaml`. Each line is one object, 0–1 of the image:
//!
//! | task | values after the class |
//! |---|---|
//! | detect | `cx cy w h` (+ confidence in predictions) |
//! | segment | `x1 y1 x2 y2 ...` (+ confidence) |
//! | obb | `x1 y1 x2 y2 x3 y3 x4 y4` (+ confidence) |
//! | pose | `cx cy w h` then keypoints `x y [visible]` (+ confidence) |
//!
//! Nine values fit both an OBB box and a four-point outline, so the task comes from
//! `data.yaml` or the user when the numbers can't tell. A missing label file means the image
//! isn't labeled; an empty one means it has no objects.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;

use super::{Ann, AnnMore, Format, Id, LabelSet, Record, Review, Role, SetCategory, Units, YoloInfo, YoloTask};

/// What `data.yaml` says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DataYaml {
    pub names: Vec<(i64, String)>,
    pub kpt_shape: Option<(usize, usize)>,
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    let s = s.split(" #").next().unwrap_or(s).trim();
    s.trim_matches(|c| c == '\'' || c == '"').to_string()
}

fn inline_list(s: &str) -> Option<Vec<String>> {
    let s = s.trim();
    let inner = s.strip_prefix('[')?.strip_suffix(']')?;
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for c in inner.chars() {
        match (quote, c) {
            (None, '\'' | '"') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, ',') => {
                out.push(unquote(&cur));
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(unquote(&cur));
    }
    Some(out)
}

/// Read `names` (a list, an inline list, or an `id: name` map) and `kpt_shape` from data.yaml.
/// Just enough YAML for the files YOLO tools write.
pub fn parse_data_yaml(text: &str) -> DataYaml {
    let mut out = DataYaml::default();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if indent == 0 {
            if let Some(rest) = trimmed.strip_prefix("names:") {
                if let Some(list) = inline_list(rest) {
                    out.names = list.into_iter().enumerate().map(|(i, n)| (i as i64, n)).collect();
                } else if let Some(map) = rest.trim().strip_prefix('{').and_then(|r| r.strip_suffix('}')) {
                    for part in map.split(',') {
                        if let Some((k, v)) = part.split_once(':') {
                            if let Ok(id) = unquote(k).parse() {
                                out.names.push((id, unquote(v)));
                            }
                        }
                    }
                } else {
                    let mut j = i + 1;
                    let mut index = 0;
                    while j < lines.len() {
                        let l = lines[j];
                        let t = l.trim_start();
                        if t.is_empty() || t.starts_with('#') {
                            j += 1;
                            continue;
                        }
                        if l.len() == t.len() {
                            break;
                        }
                        if let Some(item) = t.strip_prefix("- ") {
                            out.names.push((index, unquote(item)));
                            index += 1;
                        } else if let Some((k, v)) = t.split_once(':') {
                            if let Ok(id) = unquote(k).parse() {
                                out.names.push((id, unquote(v)));
                            }
                        }
                        j += 1;
                    }
                    i = j;
                    continue;
                }
            } else if let Some(rest) = trimmed.strip_prefix("kpt_shape:") {
                if let Some(list) = inline_list(rest) {
                    let nums: Vec<usize> = list.iter().filter_map(|v| v.parse().ok()).collect();
                    if nums.len() == 2 {
                        out.kpt_shape = Some((nums[0], nums[1]));
                    }
                }
            }
        }
        i += 1;
    }
    out.names.sort_by_key(|(id, _)| *id);
    out
}

/// One object line.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub class: i64,
    /// [x, y, w, h] from the top left (0–1).
    pub bbox: Option<[f32; 4]>,
    pub poly: Option<Vec<f32>>,
    pub keypoints: Option<Vec<f32>>,
    pub score: Option<f32>,
}

fn tokens(text: &str) -> Vec<Vec<f32>> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.split_whitespace().filter_map(|t| t.parse::<f32>().ok()).collect::<Vec<f32>>())
        .filter(|v| !v.is_empty())
        .collect()
}

/// The task the lines look like (None when they don't say).
pub fn guess_task(lines: &[Vec<f32>], kpt_shape: Option<(usize, usize)>) -> Option<YoloTask> {
    if kpt_shape.is_some() {
        return Some(YoloTask::Pose);
    }
    let lens: std::collections::BTreeSet<usize> = lines.iter().map(Vec::len).collect();
    let max = *lens.iter().max()?;
    if max <= 6 {
        return Some(YoloTask::Detect);
    }
    if lens.len() == 1 && (max == 9 || max == 10) {
        return Some(YoloTask::Obb);
    }
    Some(YoloTask::Segment)
}

/// Parse one label file's text.
pub fn parse(text: &str, task: YoloTask, kpt_shape: Option<(usize, usize)>) -> (Vec<Line>, usize) {
    let mut bad = 0;
    let mut out = Vec::new();
    for v in tokens(text) {
        let class = v[0] as i64;
        let rest = &v[1..];
        let line = match task {
            YoloTask::Detect if rest.len() >= 4 => Some(Line {
                class,
                bbox: Some([rest[0] - rest[2] / 2.0, rest[1] - rest[3] / 2.0, rest[2], rest[3]]),
                poly: None,
                keypoints: None,
                score: rest.get(4).copied(),
            }),
            YoloTask::Obb if rest.len() >= 8 => Some(Line { class, bbox: None, poly: Some(rest[..8].to_vec()), keypoints: None, score: rest.get(8).copied() }),
            YoloTask::Segment if rest.len() >= 6 => {
                let (coords, score) = if rest.len() % 2 == 1 { (&rest[..rest.len() - 1], rest.last().copied()) } else { (rest, None) };
                Some(Line { class, bbox: None, poly: Some(coords.to_vec()), keypoints: None, score })
            }
            YoloTask::Pose if rest.len() >= 4 => {
                let (n, dims) = kpt_shape.unwrap_or(((rest.len() - 4) / 3, 3));
                let k = n * dims;
                let kp = rest.get(4..4 + k).map(|kp| {
                    // Always [x, y, v] per point (v = 2 when the file doesn't say).
                    kp.chunks(dims.max(2)).flat_map(|p| [p[0], p[1], if dims >= 3 { p[2] } else { 2.0 }]).collect::<Vec<f32>>()
                });
                Some(Line { class, bbox: Some([rest[0] - rest[2] / 2.0, rest[1] - rest[3] / 2.0, rest[2], rest[3]]), poly: None, keypoints: kp, score: rest.get(4 + k).copied() })
            }
            // A plain box among outlines (mixed datasets): keep it as a box.
            _ if rest.len() == 4 || rest.len() == 5 => Some(Line {
                class,
                bbox: Some([rest[0] - rest[2] / 2.0, rest[1] - rest[3] / 2.0, rest[2], rest[3]]),
                poly: None,
                keypoints: None,
                score: rest.get(4).copied(),
            }),
            _ => None,
        };
        match line {
            Some(l) => out.push(l),
            None => bad += 1,
        }
    }
    (out, bad)
}

/// The label file an image would have: …/images/…/x.jpg -> …/labels/…/x.txt.
pub fn label_path_for(image_path: &str) -> String {
    let swapped = match image_path.rfind("images/") {
        Some(at) if at == 0 || image_path.as_bytes()[at - 1] == b'/' => format!("{}labels/{}", &image_path[..at], &image_path[at + 7..]),
        _ => image_path.to_string(),
    };
    match swapped.rfind('.') {
        Some(dot) if dot > swapped.rfind('/').map_or(0, |s| s + 1) => format!("{}.txt", &swapped[..dot]),
        _ => format!("{swapped}.txt"),
    }
}

/// Where a label file's image probably is (extension unknown): …/labels/…/x.txt -> …/images/…/x.
pub fn image_path_for(label_path: &str) -> String {
    let swapped = match label_path.rfind("labels/") {
        Some(at) if at == 0 || label_path.as_bytes()[at - 1] == b'/' => format!("{}images/{}", &label_path[..at], &label_path[at + 7..]),
        _ => label_path.to_string(),
    };
    swapped.strip_suffix(".txt").unwrap_or(&swapped).to_string()
}

/// A label set from label files (path relative to the labels root, text).
#[allow(clippy::too_many_arguments)]
pub fn read(files: Vec<(String, String)>, yaml: Option<&DataYaml>, task: Option<YoloTask>, name: &str, role: Role, source: &str, root: &str, review: &mut Review) -> Result<LabelSet> {
    let mut set = LabelSet::new(name, role, Format::Yolo, source);
    set.units = Units::Normalized;
    let kpt_shape = yaml.and_then(|y| y.kpt_shape);
    let task = task.or_else(|| {
        let sample: Vec<Vec<f32>> = files.iter().take(500).flat_map(|(_, t)| tokens(t)).collect();
        guess_task(&sample, kpt_shape)
    });
    let task = task.unwrap_or(YoloTask::Detect);
    set.yolo = Some(YoloInfo { task: Some(task), kpt_shape, root: root.to_string() });
    let mut names: BTreeMap<i64, String> = yaml.map(|y| y.names.iter().cloned().collect()).unwrap_or_default();
    let mut bad = 0;
    let mut parsed = Vec::with_capacity(files.len());
    for (path, text) in files {
        let (lines, b) = parse(&text, task, kpt_shape);
        bad += b;
        for l in &lines {
            names.entry(l.class).or_insert_with(|| format!("class {}", l.class));
        }
        parsed.push((path, lines));
    }
    for (id, label) in &names {
        let shared = review.category(label, None);
        set.cat_by_id.insert(Id::Int(*id), shared);
        set.categories.push(SetCategory { id: Id::Int(*id), shared, extra: None });
    }
    let mut next = 1i64;
    for (path, lines) in parsed {
        let rec = set.records.len() as u32;
        set.records.push(Record { id: Id::Text(path.clone()), file_name: path, width: None, height: None, video_id: None, frame_index: None, extra: None, image: u32::MAX, added: false });
        for l in lines {
            let mut ann = Ann::new(next, rec, set.cat_by_id[&Id::Int(l.class)]);
            next += 1;
            ann.bbox = l.bbox;
            ann.poly = l.poly.map(|p| Box::new(vec![p]));
            if let Some(s) = l.score {
                ann.score = s;
            }
            if let Some(kp) = l.keypoints {
                ann.more = Some(Box::new(AnnMore { keypoints: Some(kp), ..Default::default() }));
            }
            set.anns.push(ann);
        }
    }
    if bad > 0 {
        set.warnings.push(format!("{bad} label lines didn't fit the {} format and were left out.", task_name(task)));
    }
    Ok(set)
}

pub fn task_name(task: YoloTask) -> &'static str {
    match task {
        YoloTask::Detect => "detect",
        YoloTask::Segment => "segment",
        YoloTask::Obb => "obb",
        YoloTask::Pose => "pose",
    }
}

fn fmt(v: f32) -> String {
    let v = if v.abs() < 1e-7 { 0.0 } else { v };
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".into()
    } else {
        s.to_string()
    }
}

/// A written YOLO version: label files (path relative to the folder, text), data.yaml, and how
/// many images were skipped because their size isn't known (pixel labels need it).
pub struct Written {
    pub files: Vec<(String, String)>,
    pub yaml: String,
    pub no_size: usize,
}

/// Write any set as YOLO (detect boxes, or outlines when the set has them and `task` says so).
pub fn write(review: &Review, set_idx: usize, task: YoloTask, opts: &super::coco::WriteOptions) -> Result<Written> {
    let set = &review.sets[set_idx];
    // Class index per shared category: the set's own ids when it's YOLO, else 0.. in name order.
    let mut class_of: HashMap<u32, i64> = HashMap::new();
    if set.format == Format::Yolo {
        for c in &set.categories {
            if let Some(id) = c.id.as_int() {
                class_of.entry(c.shared).or_insert(id);
            }
        }
    } else {
        let mut used: Vec<u32> = set.categories.iter().map(|c| c.shared).collect();
        used.sort();
        used.dedup();
        for (i, c) in used.into_iter().enumerate() {
            class_of.insert(c, i as i64);
        }
    }
    let mut next = class_of.values().max().map_or(0, |m| m + 1);
    for a in set.live() {
        class_of.entry(a.category).or_insert_with(|| {
            next += 1;
            next - 1
        });
    }
    let mut by_rec: BTreeMap<u32, Vec<&Ann>> = BTreeMap::new();
    for a in set.anns.iter() {
        if a.deleted || (opts.drop_excluded && super::coco::excluded(review, set.image_of(a))) {
            continue;
        }
        if let (Some(min), Some(s)) = (opts.min_score, a.score()) {
            if s < min {
                continue;
            }
        }
        by_rec.entry(a.rec).or_default().push(a);
    }
    let mut files = Vec::new();
    let mut no_size = 0;
    for (i, rec) in set.records.iter().enumerate() {
        let image = review.images.get(rec.image as usize);
        if opts.drop_excluded && super::coco::excluded(review, rec.image) {
            continue;
        }
        let anns = by_rec.get(&(i as u32));
        if rec.added && anns.is_none() {
            continue;
        }
        let path = if set.format == Format::Yolo { rec.file_name.clone() } else { label_path_for(image.and_then(|i| i.object.as_ref()).map(|o| o.path.as_str()).unwrap_or(&rec.file_name)) };
        let size = image.and_then(|i| i.size());
        let norm = |x: f32, y: f32| -> Option<(f32, f32)> {
            match set.units {
                Units::Normalized => Some((x, y)),
                Units::Pixels => size.map(|(w, h)| (x / w as f32, y / h as f32)),
            }
        };
        if set.units == Units::Pixels && size.is_none() && anns.is_some() {
            no_size += 1;
            continue;
        }
        let mut text = String::new();
        for a in anns.into_iter().flatten() {
            let class = class_of[&a.category];
            let ring = a.poly.as_ref().and_then(|p| p.first());
            let mut parts = vec![class.to_string()];
            match (task, ring) {
                (YoloTask::Segment | YoloTask::Obb, Some(ring)) => {
                    let pts: Vec<&[f32]> = ring.chunks_exact(2).collect();
                    let pts: Vec<&[f32]> = if task == YoloTask::Obb && pts.len() != 4 { continue } else { pts };
                    for p in pts {
                        let (x, y) = norm(p[0], p[1]).unwrap_or((0.0, 0.0));
                        parts.push(fmt(x));
                        parts.push(fmt(y));
                    }
                }
                _ => {
                    let Some(b) = a.bounds() else { continue };
                    let (x, y) = norm(b[0], b[1]).unwrap_or((0.0, 0.0));
                    let (x2, y2) = norm(b[0] + b[2], b[1] + b[3]).unwrap_or((0.0, 0.0));
                    let (w, h) = (x2 - x, y2 - y);
                    parts.extend([fmt(x + w / 2.0), fmt(y + h / 2.0), fmt(w), fmt(h)]);
                    if task == YoloTask::Pose {
                        if let Some(kp) = a.more.as_ref().and_then(|m| m.keypoints.as_ref()) {
                            for p in kp.chunks_exact(3) {
                                let (px, py) = norm(p[0], p[1]).unwrap_or((0.0, 0.0));
                                parts.extend([fmt(px), fmt(py), fmt(p[2])]);
                            }
                        }
                    }
                }
            }
            if set.role == Role::Predictions {
                if let Some(s) = a.score() {
                    parts.push(fmt(s));
                }
            }
            text.push_str(&parts.join(" "));
            text.push('\n');
        }
        files.push((path, text));
    }
    let mut classes: Vec<(i64, String)> = class_of.iter().map(|(shared, id)| (*id, review.categories[*shared as usize].name.clone())).collect();
    classes.sort();
    classes.dedup_by_key(|(id, _)| *id);
    let mut yaml = String::from("# Written by JetStream Dataset review\nnames:\n");
    for (id, name) in classes {
        let quoted = if name.contains([':', '#', '\'', '"']) || name.trim() != name { format!("'{}'", name.replace('\'', "''")) } else { name };
        yaml.push_str(&format!("  {id}: {quoted}\n"));
    }
    if let Some((n, d)) = set.yolo.as_ref().and_then(|y| y.kpt_shape) {
        yaml.push_str(&format!("kpt_shape: [{n}, {d}]\n"));
    }
    Ok(Written { files, yaml, no_size })
}
