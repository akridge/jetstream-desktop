//! Matching label records to the images in storage, by name. In order, the first unique hit wins:
//!
//! 1. **exact** path (or gs:// URI),
//! 2. **suffix**: the record's path is the end of one object's path (`train/a.jpg` matches
//!    `survey/images/train/a.jpg`); among objects with the same file name, the one sharing the
//!    most trailing folders,
//! 3. **basename**: the only object with that file name,
//! 4. **stem**: the file name without its extension (YOLO, `.JPG` vs `.jpg`, converted images).
//!
//! Several equally good candidates make the record *ambiguous*: it isn't guessed, and Issues
//! lists the candidates. A record with a frame number that matches a video (or a YOLO label
//! named `<video>_<frame>.txt`) becomes a row for that frame of the video.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{basename, extension, is_video_name, stem, Format, Image, ImageKind, LabelSet, Obj, Role};

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JoinOptions {
    #[serde(default = "yes")]
    pub ignore_case: bool,
    /// Taken off the start of record paths ("/data/coco/").
    #[serde(default)]
    pub strip_prefix: String,
    /// gs://bucket/prefix/ that record paths are relative to (used without an image source).
    #[serde(default)]
    pub root: String,
}

impl Default for JoinOptions {
    fn default() -> Self {
        Self { ignore_case: true, strip_prefix: String::new(), root: String::new() }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SetJoin {
    pub name: String,
    pub records: usize,
    pub exact: usize,
    pub suffix: usize,
    pub basename: usize,
    pub stem: usize,
    pub frames: usize,
    pub missing: usize,
    pub ambiguous: usize,
    /// The same image matched by more than one record.
    pub duplicates: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Ambiguous {
    pub set: usize,
    pub record: String,
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct JoinReport {
    pub storage_images: usize,
    pub storage_videos: usize,
    pub sets: Vec<SetJoin>,
    /// Images in storage with no record in any ground-truth set (any set without one).
    pub unlabeled: usize,
    /// Up to 2,000 ambiguous records with their candidates.
    pub ambiguous: Vec<Ambiguous>,
}

const AMBIGUOUS_KEPT: usize = 2000;

#[derive(Debug, PartialEq)]
enum Hit {
    Exact(u32),
    Suffix(u32),
    Basename(u32),
    Stem(u32),
    Ambiguous(Vec<u32>),
    None,
}

struct Index {
    paths: Vec<String>,
    by_path: HashMap<String, u32>,
    by_base: HashMap<String, Vec<u32>>,
    by_stem: HashMap<String, Vec<u32>>,
    videos_by_stem: HashMap<String, Vec<u32>>,
    ignore_case: bool,
}

/// How many path segments two paths share at their ends.
fn shared_tail(a: &str, b: &str) -> usize {
    a.rsplit('/').zip(b.rsplit('/')).take_while(|(x, y)| x == y).count()
}

impl Index {
    fn new(objects: &[Obj], ignore_case: bool) -> Self {
        let norm = |s: &str| if ignore_case { s.to_lowercase() } else { s.to_string() };
        let mut index = Index { paths: Vec::with_capacity(objects.len()), by_path: HashMap::new(), by_base: HashMap::new(), by_stem: HashMap::new(), videos_by_stem: HashMap::new(), ignore_case };
        for (i, o) in objects.iter().enumerate() {
            let p = norm(&o.path);
            index.by_path.insert(p.clone(), i as u32);
            index.by_path.insert(norm(&o.uri()), i as u32);
            index.by_base.entry(basename(&p).to_string()).or_default().push(i as u32);
            index.by_stem.entry(stem(&p).to_string()).or_default().push(i as u32);
            if is_video_name(&p) {
                index.videos_by_stem.entry(stem(&p).to_string()).or_default().push(i as u32);
            }
            index.paths.push(p);
        }
        index
    }

    fn norm(&self, s: &str) -> String {
        if self.ignore_case {
            s.to_lowercase()
        } else {
            s.to_string()
        }
    }

    /// The best of `candidates` for `path` by shared trailing folders (without extensions for stems).
    fn best(&self, path: &str, candidates: &[u32], by_stem: bool) -> Option<Result<u32, Vec<u32>>> {
        if candidates.is_empty() {
            return None;
        }
        if candidates.len() == 1 {
            return Some(Ok(candidates[0]));
        }
        let strip = |p: &str| -> String {
            if by_stem {
                let s = stem(p);
                match p.rfind('/') {
                    Some(at) => format!("{}/{s}", &p[..at]),
                    None => s.to_string(),
                }
            } else {
                p.to_string()
            }
        };
        let want = strip(path);
        let scored: Vec<(usize, u32)> = candidates.iter().map(|&c| (shared_tail(&strip(&self.paths[c as usize]), &want), c)).collect();
        let top = scored.iter().map(|(s, _)| *s).max().unwrap_or(0);
        let best: Vec<u32> = scored.iter().filter(|(s, _)| *s == top).map(|(_, c)| *c).collect();
        Some(if best.len() == 1 { Ok(best[0]) } else { Err(best) })
    }

    fn find(&self, path: &str, yolo: bool) -> Hit {
        let p = self.norm(path);
        if !yolo {
            if let Some(&i) = self.by_path.get(&p) {
                return Hit::Exact(i);
            }
            if let Some(found) = self.by_base.get(basename(&p)).and_then(|c| self.best(&p, c, false)) {
                return match found {
                    Ok(i) if self.paths[i as usize].ends_with(&format!("/{p}")) && p.contains('/') => Hit::Suffix(i),
                    Ok(i) => Hit::Basename(i),
                    Err(all) => Hit::Ambiguous(all),
                };
            }
        }
        // YOLO paths have no extension: match by stem (also catches .JPG vs .jpg).
        let key = if yolo { basename(&p).to_string() } else { stem(&p).to_string() };
        match self.by_stem.get(&key).map(|c| c.iter().copied().filter(|&i| !is_video_name(&self.paths[i as usize])).collect::<Vec<u32>>()).and_then(|c| self.best(&p, &c, true)) {
            Some(Ok(i)) => Hit::Stem(i),
            Some(Err(all)) => Hit::Ambiguous(all),
            None => Hit::None,
        }
    }

    /// A video whose name (without extension) is `video_stem`.
    fn video(&self, path: &str, video_stem: &str) -> Option<u32> {
        let found = self.videos_by_stem.get(&self.norm(video_stem))?;
        self.best(&self.norm(path), found, true)?.ok()
    }
}

/// Record path as a bucket path: gs://bucket/ and leading ./ or / removed, the strip prefix taken
/// off, backslashes turned around.
fn clean(name: &str, opts: &JoinOptions) -> String {
    let mut p = name.replace('\\', "/");
    if let Some(rest) = p.strip_prefix("gs://") {
        p = rest.split_once('/').map(|(_, path)| path.to_string()).unwrap_or_default();
    }
    let strip = opts.strip_prefix.trim().replace('\\', "/");
    if !strip.is_empty() {
        if let Some(rest) = p.strip_prefix(strip.trim_start_matches('/')).or_else(|| p.strip_prefix(&strip)) {
            p = rest.to_string();
        }
    }
    let p = p.trim_start_matches("./").trim_start_matches('/');
    p.to_string()
}

fn bucket_of(uri: &str) -> Option<(&str, &str)> {
    uri.strip_prefix("gs://")?.split_once('/')
}

/// "clip_000123" -> ("clip", 123).
fn frame_suffix(name: &str) -> Option<(&str, u32)> {
    let (head, tail) = name.rsplit_once('_')?;
    (!head.is_empty() && !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit())).then(|| tail.parse().ok().map(|n| (head, n)))?
}

/// The joined images. `objects` is the image source (empty: labels only, resolved against the
/// root or their own gs:// paths); `groups` gives an object's group by path.
pub fn join(objects: Vec<Obj>, groups: &HashMap<String, String>, sets: &mut [LabelSet], opts: &JoinOptions) -> (Vec<Image>, JoinReport) {
    let labels_only = objects.is_empty();
    let index = Index::new(&objects, opts.ignore_case);
    let mut report = JoinReport { storage_images: objects.iter().filter(|o| !is_video_name(&o.path)).count(), storage_videos: objects.iter().filter(|o| is_video_name(&o.path)).count(), ..Default::default() };
    let mut images: Vec<Image> = objects
        .into_iter()
        .map(|o| {
            let group = groups.get(&o.path).cloned().or_else(|| default_group(&o.path));
            Image { key: o.path.clone(), name: basename(&o.path).to_string(), kind: if is_video_name(&o.path) { ImageKind::Video } else { ImageKind::Still }, group, object: Some(o), ..Default::default() }
        })
        .collect();
    let mut extra_rows: HashMap<String, u32> = HashMap::new();
    let mut video_ids: HashMap<String, u32> = HashMap::new();
    let mut labeled = vec![false; images.len()];
    let has_gt = sets.iter().any(|s| s.role == Role::GroundTruth);
    let root = bucket_of(opts.root.trim()).map(|(b, p)| (b.to_string(), p.trim_end_matches('/').to_string()));

    for (si, set) in sets.iter_mut().enumerate() {
        let yolo = set.format == Format::Yolo;
        let mut stats = SetJoin { name: set.name.clone(), records: set.records.len(), ..Default::default() };
        let mut seen = vec![false; images.len()];
        let videos: HashMap<super::Id, (String, Option<f64>)> = set.videos.iter().map(|(id, n, fps)| (id.clone(), (n.clone(), *fps))).collect();
        for rec in set.records.iter_mut() {
            let path = clean(&rec.file_name, opts);
            let lookup = if yolo { super::yolo::image_path_for(&path) } else { path.clone() };
            let mut hit = if labels_only { Hit::None } else { index.find(&lookup, yolo) };
            // A frame of a video: by frame number on a record naming the video, or `<video>_<n>`.
            let mut frame: Option<(u32, u32)> = None;
            if !labels_only {
                match &hit {
                    Hit::Exact(i) | Hit::Suffix(i) | Hit::Basename(i) | Hit::Stem(i) if is_video_name(&index.paths[*i as usize]) => {
                        frame = Some((*i, rec.frame_index.unwrap_or(0)));
                    }
                    Hit::None => {
                        // kwcoco: the record's video, by name, at its frame index.
                        let named = rec.video_id.as_ref().and_then(|v| videos.get(v)).filter(|(name, _)| !name.is_empty()).zip(rec.frame_index);
                        if let Some(((vname, _), n)) = named {
                            match index.find(&clean(vname, opts), false) {
                                Hit::Exact(v) | Hit::Suffix(v) | Hit::Basename(v) | Hit::Stem(v) if is_video_name(&index.paths[v as usize]) => frame = Some((v, n)),
                                _ => {}
                            }
                        }
                        if frame.is_none() {
                            if let Some((vstem, n)) = frame_suffix(stem(&lookup)) {
                                if let Some(v) = index.video(&lookup, vstem) {
                                    frame = Some((v, n));
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            let row = if let Some((video, n)) = frame {
                stats.frames += 1;
                let video_key = images[video as usize].key.clone();
                let key = format!("{video_key}#{n}");
                *extra_rows.entry(key.clone()).or_insert_with(|| {
                    let parent = &images[video as usize];
                    let row = Image { key, name: format!("{} · frame {n}", parent.name), kind: ImageKind::Frame, object: parent.object.clone(), parent: Some(video), frame: Some(n), group: parent.group.clone(), ..Default::default() };
                    images.push(row);
                    labeled.push(false);
                    seen.push(false);
                    (images.len() - 1) as u32
                })
            } else {
                match hit {
                    Hit::Exact(i) => {
                        stats.exact += 1;
                        i
                    }
                    Hit::Suffix(i) => {
                        stats.suffix += 1;
                        i
                    }
                    Hit::Basename(i) => {
                        stats.basename += 1;
                        i
                    }
                    Hit::Stem(i) => {
                        stats.stem += 1;
                        i
                    }
                    Hit::Ambiguous(ref mut all) => {
                        stats.ambiguous += 1;
                        if report.ambiguous.len() < AMBIGUOUS_KEPT {
                            all.truncate(10);
                            report.ambiguous.push(Ambiguous { set: si, record: rec.file_name.clone(), candidates: all.iter().map(|&i| index.paths[i as usize].clone()).collect() });
                        }
                        let row = missing_row(&mut images, &mut extra_rows, &mut labeled, &mut seen, &path, rec, None);
                        images[row as usize].ambiguous = true;
                        row
                    }
                    Hit::None => {
                        // Labels only: resolve against the record's own gs:// URI or the root.
                        let obj = if labels_only {
                            if let Some((b, p)) = bucket_of(&rec.file_name) {
                                Some(Obj { bucket: b.to_string(), path: p.to_string(), ..Default::default() })
                            } else {
                                root.as_ref().map(|(b, p)| Obj { bucket: b.clone(), path: if p.is_empty() { lookup.clone() } else { format!("{p}/{lookup}") }, ..Default::default() })
                            }
                        } else {
                            None
                        };
                        if obj.is_none() {
                            stats.missing += 1;
                        } else {
                            stats.exact += 1;
                        }
                        let key = obj.as_ref().map(|o| o.path.clone()).unwrap_or_else(|| path.clone());
                        missing_row(&mut images, &mut extra_rows, &mut labeled, &mut seen, &key, rec, obj)
                    }
                }
            };
            if seen[row as usize] && !yolo {
                stats.duplicates += 1;
            }
            seen[row as usize] = true;
            if set.role == Role::GroundTruth || !has_gt {
                labeled[row as usize] = true;
            }
            rec.image = row;
            // What the record says about the image.
            let img = &mut images[row as usize];
            if img.width.is_none() {
                img.width = rec.width;
                img.height = rec.height;
            }
            if let Some(f) = rec.frame_index {
                img.frame.get_or_insert(f);
            }
            if let Some(vid) = rec.video_id.as_ref().and_then(|v| videos.get(v)) {
                let next = video_ids.len() as u32;
                img.video = Some(*video_ids.entry(vid.0.clone()).or_insert(next));
                if img.fps.is_none() {
                    img.fps = vid.1;
                }
            }
            if let Some(extra) = rec.extra.as_deref() {
                let map = super::extra_map(Some(extra));
                let (lat, lon, site) = super::coco::record_place(&map);
                if img.lat.is_none() && lat.is_some() && lon.is_some() {
                    img.lat = lat;
                    img.lon = lon;
                }
                if img.site_field.is_none() {
                    img.site_field = site;
                }
            }
        }
        report.sets.push(stats);
    }
    // fps of a video file: from any frame row that knows it.
    let fps: Vec<(u32, f64)> = images.iter().filter_map(|i| Some((i.parent?, i.fps?))).collect();
    for (parent, f) in fps {
        images[parent as usize].fps.get_or_insert(f);
    }
    report.unlabeled = images.iter().zip(&labeled).filter(|(img, l)| !**l && img.kind == ImageKind::Still && img.object.as_ref().is_some_and(|o| o.verified)).count();
    (images, report)
}

fn missing_row(images: &mut Vec<Image>, extra_rows: &mut HashMap<String, u32>, labeled: &mut Vec<bool>, seen: &mut Vec<bool>, key: &str, rec: &super::Record, obj: Option<Obj>) -> u32 {
    *extra_rows.entry(key.to_string()).or_insert_with(|| {
        let kind = if is_video_name(key) { ImageKind::Video } else { ImageKind::Still };
        images.push(Image { key: key.to_string(), name: basename(key).to_string(), kind, group: default_group(key), object: obj, width: rec.width, height: rec.height, ..Default::default() });
        labeled.push(false);
        seen.push(false);
        (images.len() - 1) as u32
    })
}

/// The folder an object is in (its last folder name), as its group when no catalog says.
fn default_group(path: &str) -> Option<String> {
    let dir = path.rsplit_once('/')?.0;
    let last = dir.rsplit('/').next()?;
    // "images" or "train" alone says little: use the last two folders then.
    if ["images", "imgs", "img", "frames", "train", "val", "valid", "test"].contains(&last.to_ascii_lowercase().as_str()) {
        let parts: Vec<&str> = dir.rsplit('/').take(2).collect();
        return Some(parts.into_iter().rev().collect::<Vec<_>>().join("/"));
    }
    Some(last.to_string())
}

#[allow(dead_code)]
fn is_image_ext(name: &str) -> bool {
    super::IMAGE_EXTENSIONS.contains(&extension(name).as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::{Id, Record};

    fn obj(path: &str) -> Obj {
        Obj { bucket: "b".into(), path: path.into(), verified: true, ..Default::default() }
    }

    fn set_with(format: Format, names: &[&str]) -> LabelSet {
        let mut s = LabelSet::new("gt", Role::GroundTruth, format, "x");
        for (i, n) in names.iter().enumerate() {
            s.records.push(Record { id: Id::Int(i as i64), file_name: n.to_string(), width: None, height: None, video_id: None, frame_index: None, extra: None, image: u32::MAX, added: false });
        }
        s
    }

    #[test]
    fn strategies_in_order() {
        let objects = vec![obj("survey/images/train/a.jpg"), obj("survey/images/val/a.jpg"), obj("survey/images/train/b.JPG"), obj("other/c.png"), obj("x/d.jpg"), obj("y/d.jpg")];
        let mut sets = vec![set_with(Format::Coco, &["survey/images/train/b.JPG", "train/a.jpg", "c.png", "b.png", "d.jpg", "nope.jpg", "gs://b/other/c.png", "C:\\data\\val\\a.jpg"])];
        let (images, report) = join(objects, &HashMap::new(), &mut sets, &JoinOptions::default());
        let r = &report.sets[0];
        assert_eq!((r.exact, r.suffix, r.basename, r.stem, r.ambiguous, r.missing), (2, 1, 2, 1, 1, 1));
        let key = |i: usize| images[sets[0].records[i].image as usize].key.clone();
        assert_eq!(key(1), "survey/images/train/a.jpg");
        assert_eq!(key(3), "survey/images/train/b.JPG");
        assert_eq!(key(7), "survey/images/val/a.jpg");
        assert!(images[sets[0].records[5].image as usize].object.is_none());
        assert_eq!(report.ambiguous[0].candidates.len(), 2);
        assert_eq!(r.duplicates, 2); // c.png twice, and b.JPG by exact name and by stem
        assert_eq!(report.unlabeled, 2); // x/d.jpg and y/d.jpg
    }

    #[test]
    fn yolo_by_stem_and_frames() {
        let objects = vec![obj("ds/images/train/a.jpg"), obj("ds/images/val/a.jpg"), obj("ds/videos/clip.mp4")];
        let mut sets = vec![set_with(Format::Yolo, &["ds/labels/val/a.txt", "ds/labels/clip_000012.txt"])];
        let (images, report) = join(objects, &HashMap::new(), &mut sets, &JoinOptions::default());
        assert_eq!(images[sets[0].records[0].image as usize].key, "ds/images/val/a.jpg");
        let frame = &images[sets[0].records[1].image as usize];
        assert_eq!((frame.kind, frame.frame, frame.parent), (ImageKind::Frame, Some(12), Some(2)));
        assert_eq!(frame.key, "ds/videos/clip.mp4#12");
        assert_eq!(report.sets[0].frames, 1);
    }

    #[test]
    fn labels_only_with_root() {
        let mut sets = vec![set_with(Format::Coco, &["a.jpg", "gs://other/z.png"])];
        let (images, _) = join(Vec::new(), &HashMap::new(), &mut sets, &JoinOptions { root: "gs://b/data/".into(), ..Default::default() });
        let o = images[sets[0].records[0].image as usize].object.as_ref().unwrap();
        assert_eq!((o.bucket.as_str(), o.path.as_str(), o.verified), ("b", "data/a.jpg", false));
        assert_eq!(images[sets[0].records[1].image as usize].object.as_ref().unwrap().bucket, "other");
    }

    #[test]
    fn strip_prefix_and_groups() {
        let mut sets = vec![set_with(Format::Coco, &["/mnt/data/images/train/a.jpg"])];
        let (images, r) = join(vec![obj("images/train/a.jpg")], &HashMap::new(), &mut sets, &JoinOptions { strip_prefix: "/mnt/data/".into(), ..Default::default() });
        assert_eq!(r.sets[0].exact, 1);
        assert_eq!(images[0].group.as_deref(), Some("images/train"));
        assert_eq!(default_group("site_A/2019/x.jpg").as_deref(), Some("2019"));
    }
}
