//! Writing corrected labels as new versions (COCO, kwcoco, COCO results, or a YOLO folder), the
//! edit log and image list as CSV, and a subset of images as an image catalog.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::coco::{self, WriteOptions};
use super::issues::{self, Issues};
use super::store::EditRow;
use super::{yolo, Format, ImageKind, LabelSet, Review, YoloTask};
use crate::receipt::csv_field;

fn yes() -> bool {
    true
}

/// What to write.
#[derive(Debug, Clone, Deserialize)]
pub struct VersionRequest {
    pub set: usize,
    /// coco, kwcoco, coco_results or yolo.
    pub format: Format,
    #[serde(default)]
    pub yolo_task: Option<YoloTask>,
    #[serde(default = "yes")]
    pub drop_excluded: bool,
    #[serde(default)]
    pub min_score: Option<f32>,
    #[serde(default)]
    pub note: Option<String>,
}

impl VersionRequest {
    fn options(&self) -> WriteOptions {
        WriteOptions { drop_excluded: self.drop_excluded, min_score: self.min_score }
    }
}

/// A version written to disk.
#[derive(Debug, Clone, Serialize)]
pub struct Written {
    /// The file, or the folder for YOLO.
    pub path: PathBuf,
    pub folder: bool,
    pub name: String,
    pub images: usize,
    pub labels: usize,
    /// YOLO: images left out because their size isn't known (pixel labels need it).
    pub no_size: usize,
    pub bytes: u64,
}

pub fn format_name(format: Format) -> &'static str {
    match format {
        Format::Coco => "coco",
        Format::Kwcoco => "kwcoco",
        Format::CocoResults => "coco_results",
        Format::Yolo => "yolo",
        Format::ViameCsv => "viame_csv",
        Format::Oasis => "oasis",
        Format::Sites => "sites",
        Format::Unknown => "unknown",
    }
}

/// A file-name-safe stem for a set: its source file's name without extensions.
pub fn set_stem(set: &LabelSet) -> String {
    let base = super::basename(set.source.trim_end_matches(['/', '\\']));
    let mut stem = base.to_string();
    for ext in [".json", ".csv", ".kwcoco", ".mscoco", ".yaml", ".yml"] {
        if stem.to_ascii_lowercase().ends_with(ext) && stem.len() > ext.len() {
            stem.truncate(stem.len() - ext.len());
        }
    }
    let cleaned: String = stem.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' }).collect();
    let cleaned = cleaned.trim_matches(['.', '_']).to_string();
    if cleaned.is_empty() {
        "labels".into()
    } else {
        cleaned
    }
}

/// `instances.v3.json`, `train.v3.kwcoco.json`, `results.v3.json`, `tracks.v3.csv`, or the folder `labels.v3`.
pub fn version_name(set: &LabelSet, format: Format, n: u32) -> String {
    let stem = set_stem(set);
    match format {
        Format::Kwcoco => format!("{stem}.v{n}.kwcoco.json"),
        Format::Yolo => format!("{stem}.v{n}"),
        Format::ViameCsv => format!("{stem}.v{n}.csv"),
        _ => format!("{stem}.v{n}.json"),
    }
}

/// The YOLO task for a set written as YOLO: its own, else outlines when it has any.
pub fn default_yolo_task(set: &LabelSet) -> YoloTask {
    if let Some(t) = set.yolo.as_ref().and_then(|y| y.task) {
        return t;
    }
    if set.live().any(|a| a.poly.is_some()) {
        YoloTask::Segment
    } else {
        YoloTask::Detect
    }
}

/// Label paths inside a YOLO version folder: from their `labels/` folder on, else under
/// `labels/` relative to the folder they share.
fn yolo_relative(paths: &[String]) -> Vec<String> {
    let dir_of = |p: &str| p.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
    let mut common: Option<String> = None;
    for p in paths {
        let d = dir_of(p);
        common = Some(match common {
            None => d,
            Some(c) => {
                let mut shared = Vec::new();
                for (a, b) in c.split('/').zip(d.split('/')) {
                    if a != b {
                        break;
                    }
                    shared.push(a);
                }
                shared.join("/")
            }
        });
    }
    let common = common.unwrap_or_default();
    paths
        .iter()
        .map(|p| {
            let p = p.replace('\\', "/");
            if let Some(i) = p.rfind("/labels/") {
                return p[i + 1..].to_string();
            }
            if p.starts_with("labels/") {
                return p;
            }
            let rest = p.strip_prefix(&common).unwrap_or(&p).trim_start_matches('/');
            format!("labels/{rest}")
        })
        .map(|p| p.split('/').filter(|s| !s.is_empty() && *s != "." && *s != "..").collect::<Vec<_>>().join("/"))
        .collect()
}

/// Write a version of a set into `dir` (the review's versions folder) as `version_name`.
pub fn write_version(review: &Review, req: &VersionRequest, dir: &Path, n: u32) -> Result<Written> {
    let set = review.sets.get(req.set).context("No such label set")?;
    let opts = req.options();
    std::fs::create_dir_all(dir)?;
    let name = version_name(set, req.format, n);
    let path = dir.join(&name);
    if path.exists() {
        bail!("{} already exists", path.display());
    }
    match req.format {
        Format::Coco | Format::Kwcoco | Format::CocoResults => {
            let value = coco::write(review, req.set, req.format, &opts)?;
            let (images, labels) = match &value {
                Value::Array(a) => (a.iter().filter_map(|v| v.get("image_id")).map(|v| v.to_string()).collect::<std::collections::HashSet<_>>().len(), a.len()),
                v => (v["images"].as_array().map_or(0, Vec::len), v["annotations"].as_array().map_or(0, Vec::len)),
            };
            let tmp = dir.join(format!(".{name}.part"));
            {
                let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp).with_context(|| format!("could not write {}", tmp.display()))?);
                serde_json::to_writer(&mut out, &value)?;
                out.flush()?;
            }
            std::fs::rename(&tmp, &path)?;
            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            Ok(Written { path, folder: false, name, images, labels, no_size: 0, bytes })
        }
        Format::Yolo => {
            let task = req.yolo_task.unwrap_or_else(|| default_yolo_task(set));
            let written = yolo::write(review, req.set, task, &opts)?;
            let paths: Vec<String> = written.files.iter().map(|(p, _)| p.clone()).collect();
            let rel = yolo_relative(&paths);
            let tmp = dir.join(format!(".{name}.part"));
            if tmp.exists() {
                std::fs::remove_dir_all(&tmp)?;
            }
            let mut bytes = 0u64;
            let mut labels = 0usize;
            for (rel, (_, text)) in rel.iter().zip(&written.files) {
                let file = tmp.join(rel);
                if let Some(parent) = file.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&file, text).with_context(|| format!("could not write {}", file.display()))?;
                bytes += text.len() as u64;
                labels += text.lines().filter(|l| !l.trim().is_empty()).count();
            }
            std::fs::create_dir_all(&tmp)?;
            std::fs::write(tmp.join("data.yaml"), &written.yaml)?;
            bytes += written.yaml.len() as u64;
            std::fs::rename(&tmp, &path)?;
            Ok(Written { path, folder: true, name, images: written.files.len(), labels, no_size: written.no_size, bytes })
        }
        Format::ViameCsv => {
            let (text, images, labels, no_size) = super::viame::write(review, req.set, &opts)?;
            let tmp = dir.join(format!(".{name}.part"));
            std::fs::write(&tmp, &text).with_context(|| format!("could not write {}", tmp.display()))?;
            std::fs::rename(&tmp, &path)?;
            Ok(Written { path, folder: false, name, images, labels, no_size, bytes: text.len() as u64 })
        }
        other => bail!("Can't write labels as {}", format_name(other)),
    }
}

/// The files of a written version with their paths inside it (one file, or a YOLO folder).
pub fn version_files(path: &Path) -> Result<Vec<(PathBuf, String)>> {
    if path.is_file() {
        let name = path.file_name().context("no file name")?.to_string_lossy().to_string();
        return Ok(vec![(path.to_path_buf(), name)]);
    }
    let mut out = Vec::new();
    for entry in walkdir::WalkDir::new(path).sort_by_file_name() {
        let entry = entry?;
        if entry.file_type().is_file() {
            let rel = entry.path().strip_prefix(path)?.to_string_lossy().replace('\\', "/");
            out.push((entry.path().to_path_buf(), rel));
        }
    }
    Ok(out)
}

/// Where to upload a version by default: beside the set's source when it came from a bucket.
/// For a file: `gs://bucket/dir/<name>`; for a YOLO folder: `gs://bucket/<parent>/<name>/`.
pub fn default_upload(set: &LabelSet, name: &str) -> Option<String> {
    let source = set.source.trim_end_matches('/');
    let rest = source.strip_prefix("gs://")?;
    let (bucket, path) = rest.split_once('/').unwrap_or((rest, ""));
    let mut dir = path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
    if set.format == Format::Yolo && !path.is_empty() && !path.contains('.') {
        // A labels folder: the version goes beside it.
        dir = path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
    }
    let prefix = if dir.is_empty() { String::new() } else { format!("{dir}/") };
    Some(format!("gs://{bucket}/{prefix}{name}"))
}

/// Upload a written version to `dest` (gs://bucket/path; a folder for YOLO versions), never
/// replacing an object that exists. Returns the gs:// URI of the file or folder.
pub async fn upload(client: &crate::gcs::GcsClient, path: &Path, dest: &str, progress: &crate::fileops::OpProgress) -> Result<String> {
    use std::sync::atomic::Ordering;
    let (bucket, mut object) = super::load::split_uri(dest.trim())?;
    let files = version_files(path)?;
    let folder = path.is_dir();
    if object.is_empty() || object.ends_with('/') {
        object.push_str(&path.file_name().context("no file name")?.to_string_lossy());
    }
    let object = object.trim_end_matches('/').to_string();
    progress.total.store(files.len() as u64, Ordering::Relaxed);
    for (file, rel) in files {
        if progress.cancel.load(Ordering::Relaxed) {
            bail!("stopped");
        }
        let name = if folder { format!("{object}/{rel}") } else { object.clone() };
        let data = std::fs::read(&file).with_context(|| format!("could not read {}", file.display()))?;
        let crc = crc32c::crc32c(&data);
        let len = data.len() as u64;
        match client.upload_multipart(&bucket, &name, data, crc, true).await {
            Ok(_) => {}
            Err(crate::gcs::GcsError::AlreadyExists) => bail!("gs://{bucket}/{name} already exists: versions never replace files. Choose another place or name."),
            Err(e) => bail!("Couldn't upload gs://{bucket}/{name}: {e}"),
        }
        progress.done.fetch_add(1, Ordering::Relaxed);
        progress.bytes.fetch_add(len, Ordering::Relaxed);
    }
    Ok(format!("gs://{bucket}/{object}{}", if folder { "/" } else { "" }))
}

/// Copy a written version to a file or folder on this computer (never replacing one).
pub fn copy_to(path: &Path, dest: &Path) -> Result<PathBuf> {
    if path.is_file() {
        if dest.exists() {
            bail!("{} already exists", dest.display());
        }
        std::fs::copy(path, dest).with_context(|| format!("could not write {}", dest.display()))?;
        return Ok(dest.to_path_buf());
    }
    // A folder: into dest (a folder the person chose) under the version's name.
    let target = dest.join(path.file_name().context("no folder name")?);
    if target.exists() {
        bail!("{} already exists", target.display());
    }
    for (file, rel) in version_files(path)? {
        let to = target.join(&rel);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&file, &to).with_context(|| format!("could not write {}", to.display()))?;
    }
    Ok(target)
}

/// The edit log as CSV.
pub fn edits_csv(rows: &[(EditRow, String)]) -> String {
    let mut out = String::from("seq,time,edit,operation\n");
    for (row, op) in rows {
        out.push_str(&format!("{},{},{},{}\n", row.seq, csv_field(&row.at), csv_field(&row.label), csv_field(op)));
    }
    out
}

/// One row per image: where it is, its review state, labels per set and problems.
pub fn images_csv(review: &Review, issues: Option<&Issues>, images: &[u32]) -> String {
    let mut out = String::from("image,uri,kind,group,site,status,tags,note");
    for s in &review.sets {
        out.push(',');
        out.push_str(&csv_field(&format!("labels: {}", s.name)));
    }
    out.push_str(",problems\n");
    for &i in images {
        let Some(img) = review.images.get(i as usize) else { continue };
        let state = review.states.get(i as usize).cloned().unwrap_or_default();
        let kind = match img.kind {
            ImageKind::Still => "image",
            ImageKind::Video => "video",
            ImageKind::Frame => "frame",
        };
        let site = img.site.and_then(|s| review.sites.get(s as usize)).map(|s| s.key.as_str()).unwrap_or("");
        let status = serde_json::to_value(state.status).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let mut row = vec![
            csv_field(&img.key),
            csv_field(&img.object.as_ref().map(|o| o.uri()).unwrap_or_default()),
            kind.to_string(),
            csv_field(img.group.as_deref().unwrap_or("")),
            csv_field(site),
            status,
            csv_field(&state.tags.join("; ")),
            csv_field(state.note.as_deref().unwrap_or("")),
        ];
        for s in &review.sets {
            row.push(s.on_image(i).count().to_string());
        }
        let bits = issues.and_then(|x| x.per_image.get(i as usize)).copied().unwrap_or(0);
        let names: Vec<String> = issues::ALL.iter().filter(|k| bits & k.bit() != 0).filter_map(|k| serde_json::to_value(k).ok()?.as_str().map(str::to_string)).collect();
        row.push(csv_field(&names.join("; ")));
        out.push_str(&row.join(","));
        out.push('\n');
    }
    out
}

/// Images as an image catalog (the Catalogs view's format): gs:// URIs, grouped by catalog
/// group, and by site when sites are linked. Frames stand for their video.
pub fn subset_catalog(review: &Review, images: &[u32]) -> Value {
    let mut flat: Vec<String> = Vec::new();
    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut by_site: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut seen = std::collections::HashSet::new();
    for &i in images {
        let Some(mut img) = review.images.get(i as usize) else { continue };
        if img.kind == ImageKind::Frame {
            match img.parent.and_then(|p| review.images.get(p as usize)) {
                Some(parent) => img = parent,
                None => continue,
            }
        }
        let Some(obj) = &img.object else { continue };
        let uri = obj.uri();
        if !seen.insert(uri.clone()) {
            continue;
        }
        flat.push(uri.clone());
        grouped.entry(img.group.clone().unwrap_or_else(|| "ungrouped".into())).or_default().push(uri.clone());
        if let Some(site) = img.site.and_then(|s| review.sites.get(s as usize)) {
            by_site.entry(site.key.clone()).or_default().push(uri);
        }
    }
    let mut out = serde_json::Map::new();
    out.insert("instances".into(), json!(flat));
    out.insert("instances_grouped".into(), json!(grouped));
    if !by_site.is_empty() {
        out.insert("site_instances".into(), json!(by_site));
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::{edits, fixtures, Status};

    #[test]
    fn coco_and_yolo_versions() {
        let tmp = tempfile::tempdir().unwrap();
        let mut review = fixtures::review_with_preds();
        let b = review.images[1].key.clone();
        edits::apply(&mut review, &edits::Op::SetState { images: vec![b], status: Some(Status::Excluded), add_tags: vec![], remove_tags: vec![], note: None }).unwrap();
        let first = review.sets[0].anns[0].id;
        edits::apply(&mut review, &edits::Op::SetGeometry { set: 0, id: first, bbox: Some([11.0, 11.0, 20.0, 20.0]), poly: None }).unwrap();

        let req = VersionRequest { set: 0, format: Format::Coco, yolo_task: None, drop_excluded: true, min_score: None, note: None };
        let w = write_version(&review, &req, tmp.path(), 1).unwrap();
        assert_eq!((w.name.as_str(), w.images, w.labels), ("gt.v1.json", 1, 2));
        let v: Value = serde_json::from_slice(&std::fs::read(&w.path).unwrap()).unwrap();
        assert_eq!(v["annotations"][0]["bbox"], json!([11.0, 11.0, 20.0, 20.0]));
        assert_eq!(v["annotations"][0]["area"], json!(400.0));
        assert!(write_version(&review, &req, tmp.path(), 1).is_err(), "versions are never overwritten");

        let w = write_version(&review, &VersionRequest { set: 1, format: Format::Yolo, min_score: Some(0.5), ..req.clone() }, tmp.path(), 1).unwrap();
        assert!(w.folder);
        let files = version_files(&w.path).unwrap();
        let names: Vec<&str> = files.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(names, vec!["data.yaml", "labels/a.txt"]);
        let a = std::fs::read_to_string(&files[1].0).unwrap();
        // fish 0.9 and coral 0.95 kept, 0.3 dropped; centers normalized.
        assert_eq!(a.lines().count(), 2);
        assert!(a.starts_with("0 0.2 0.2 0.2 0.2 0.9"), "{a}");
        let yaml = std::fs::read_to_string(&files[0].0).unwrap();
        assert!(yaml.contains("0: fish") && yaml.contains("1: coral"), "{yaml}");
    }

    #[test]
    fn names_targets_and_tables() {
        let review = fixtures::review_with_preds();
        let mut set = review.sets[0].clone();
        set.source = "gs://bkt/ds/annotations/instances_val.json".into();
        assert_eq!(version_name(&set, Format::Coco, 2), "instances_val.v2.json");
        assert_eq!(default_upload(&set, "instances_val.v2.json").unwrap(), "gs://bkt/ds/annotations/instances_val.v2.json");
        set.source = "/home/me/train.kwcoco.json".into();
        assert_eq!(version_name(&set, Format::Kwcoco, 1), "train.v1.kwcoco.json");
        assert!(default_upload(&set, "x").is_none());
        set.format = Format::Yolo;
        set.source = "gs://bkt/ds/labels".into();
        assert_eq!(default_upload(&set, "labels.v1").unwrap(), "gs://bkt/ds/labels.v1");

        assert_eq!(yolo_relative(&["ds/labels/train/a.txt".into(), "ds/labels/val/b.txt".into()]), vec!["labels/train/a.txt", "labels/val/b.txt"]);
        assert_eq!(yolo_relative(&["x/y/a.txt".into(), "x/y/z/b.txt".into()]), vec!["labels/a.txt", "labels/z/b.txt"]);

        let csv = images_csv(&review, None, &[0, 1]);
        assert!(csv.starts_with("image,uri,kind,group,site,status,tags,note,labels: gt,labels: model,problems\n"), "{csv}");
        assert!(csv.contains("a.jpg,gs://b/a.jpg,image,site_1,,unreviewed,,,2,3,"), "{csv}");
        let cat = subset_catalog(&review, &[1, 0, 1]);
        assert_eq!(cat["instances"], json!(["gs://b/b.jpg", "gs://b/a.jpg"]));
        assert_eq!(cat["instances_grouped"]["site_1"].as_array().unwrap().len(), 2);
        assert!(cat.get("site_instances").is_none());
    }
}
