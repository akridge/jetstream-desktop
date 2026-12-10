//! Opening a review: reading its sources (files on this computer or in a bucket), listing the
//! images, reading each label set, joining them, and linking sites.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use anyhow::{bail, Context, Result};
use futures::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::sites::{SiteLink, SitesSpec};
use super::sniff::{sniff, Sniffed};
use super::{basename, Format, JoinOptions, LabelSet, LabelSpace, Obj, Review, Role, YoloTask};
use crate::catalog::{self, CatalogRequest, Listing};
use crate::fileops::OpProgress;
use crate::gcs::GcsClient;

/// gs:// URIs by group.
pub type Groups = BTreeMap<String, Vec<String>>;
/// Label files (path, text) and the class names found with them.
type LabelFiles = (Vec<(String, String)>, Option<super::yolo::DataYaml>);

/// Where the images come from.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum ImageSource {
    /// Labels only: images are named by the label files (gs:// paths or the join root).
    None,
    /// Every image and video under gs://bucket/prefix/.
    Prefix { gcs_prefix: String },
    /// A catalog's listing request (listed again when the review is opened later).
    Listing { request: CatalogRequest },
    /// An OASIS catalog JSON, on this computer or gs://.
    Catalog { path: String },
    /// gs:// URIs (a saved catalog), with their groups.
    Uris {
        uris: Vec<String>,
        #[serde(default)]
        groups: BTreeMap<String, Vec<String>>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SetSpec {
    pub name: String,
    #[serde(default)]
    pub role: Role,
    /// A file, a folder (YOLO), or gs://bucket/path (a prefix ending in "/" for YOLO folders).
    pub path: String,
    /// Detected when not given.
    #[serde(default)]
    pub format: Option<Format>,
    #[serde(default)]
    pub yolo_task: Option<YoloTask>,
    /// data.yaml (or classes.txt) for YOLO, when it isn't next to the labels.
    #[serde(default)]
    pub yolo_yaml: Option<String>,
    /// COCO results: the set (index) holding the images; the first COCO set by default.
    #[serde(default)]
    pub pair_with: Option<usize>,
    #[serde(default)]
    pub label_space: LabelSpace,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewSpec {
    pub name: String,
    pub images: ImageSource,
    #[serde(default)]
    pub sets: Vec<SetSpec>,
    #[serde(default)]
    pub sites: Option<SitesSpec>,
    #[serde(default)]
    pub join: JoinOptions,
}

impl ReviewSpec {
    /// The images and label files, in a few words (for the list of reviews).
    pub fn sources(&self) -> String {
        let images = match &self.images {
            ImageSource::None => "labels only".to_string(),
            ImageSource::Prefix { gcs_prefix } => gcs_prefix.clone(),
            ImageSource::Listing { request } => request.gcs_prefix.clone(),
            ImageSource::Catalog { path } => basename(path).to_string(),
            ImageSource::Uris { uris, .. } => format!("{} files", uris.len()),
        };
        let mut parts = vec![images];
        match self.sets.len() {
            0 => {}
            1 => parts.push(basename(self.sets[0].path.trim_end_matches('/')).to_string()),
            n => parts.push(format!("{n} label sets")),
        }
        if self.sites.is_some() {
            parts.push("sites".into());
        }
        parts.join(" · ")
    }

    /// Identifies the dataset (images and label files, not the name or options): opening the
    /// same sources again resumes the same review.
    pub fn fingerprint(&self) -> String {
        let images = match &self.images {
            ImageSource::Uris { uris, .. } => {
                let mut sorted: Vec<&String> = uris.iter().collect();
                sorted.sort();
                serde_json::to_string(&sorted).unwrap_or_default()
            }
            other => serde_json::to_string(other).unwrap_or_default(),
        };
        let mut sets: Vec<String> = self.sets.iter().map(|s| format!("{}|{:?}", s.path, s.role)).collect();
        sets.sort();
        fnv(&format!("{images}\n{}", sets.join("\n")))
    }
}

/// Bytes of a file read whole (large label files are fine; 4 GB at most).
const MAX_FILE: u64 = 4 * 1024 * 1024 * 1024;
const HEAD: u64 = 64 * 1024;

pub fn split_uri(uri: &str) -> Result<(String, String)> {
    let rest = uri.strip_prefix("gs://").context("expected gs://bucket/path")?;
    let (bucket, path) = rest.split_once('/').unwrap_or((rest, ""));
    if bucket.is_empty() {
        bail!("expected gs://bucket/path");
    }
    Ok((bucket.to_string(), path.to_string()))
}

fn need(client: Option<&GcsClient>) -> Result<&GcsClient> {
    client.context("Sign in to Google Cloud to read files from a bucket")
}

/// A local file or a gs:// object, whole.
pub async fn read_bytes(client: Option<&GcsClient>, path: &str) -> Result<Vec<u8>> {
    if path.starts_with("gs://") {
        let (bucket, name) = split_uri(path)?;
        let response = need(client)?.download(&bucket, &name, None).await.map_err(|e| anyhow::anyhow!("Couldn't read {path}: {e}"))?;
        let bytes = response.bytes().await.with_context(|| format!("Couldn't read {path}"))?;
        if bytes.len() as u64 > MAX_FILE {
            bail!("{path} is too large");
        }
        return Ok(bytes.to_vec());
    }
    let p = PathBuf::from(path);
    let path_owned = path.to_string();
    tokio::task::spawn_blocking(move || std::fs::read(&p).with_context(|| format!("Couldn't read {path_owned}"))).await?
}

/// The first 64 KB of a file.
pub async fn read_head(client: Option<&GcsClient>, path: &str) -> Result<Vec<u8>> {
    if path.starts_with("gs://") {
        let (bucket, name) = split_uri(path)?;
        if name.is_empty() || name.ends_with('/') {
            return Ok(Vec::new());
        }
        return need(client)?.download_range(&bucket, &name, None, 0, HEAD - 1).await.map_err(|e| anyhow::anyhow!("Couldn't read {path}: {e}"));
    }
    let p = PathBuf::from(path);
    if p.is_dir() {
        return Ok(Vec::new());
    }
    tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
        use std::io::Read;
        let mut f = std::fs::File::open(&p)?;
        let mut buf = vec![0u8; HEAD as usize];
        let n = f.read(&mut buf)?;
        buf.truncate(n);
        Ok(buf)
    })
    .await?
}

/// What a source is (a folder or gs:// prefix counts as YOLO labels).
pub async fn sniff_source(client: Option<&GcsClient>, path: &str) -> Result<Sniffed> {
    let is_folder = path.ends_with('/') || (!path.starts_with("gs://") && Path::new(path).is_dir());
    if is_folder {
        return Ok(sniff(&format!("{}/", path.trim_end_matches(['/', '\\'])), b""));
    }
    let head = read_head(client, path).await?;
    Ok(sniff(path, &head))
}

// ----- images -----

fn image_request(gcs_prefix: &str, kinds: &[&str]) -> Result<CatalogRequest> {
    serde_json::from_value(serde_json::json!({ "gcs_prefix": gcs_prefix, "kinds": kinds, "group_by_mode": "none" })).context("bad request")
}

/// The image source's objects and their groups (path -> group), with warnings.
pub async fn load_images(client: Option<&GcsClient>, source: &ImageSource, listed: Option<&Listing>, progress: &OpProgress) -> Result<(Vec<Obj>, HashMap<String, String>, Vec<String>)> {
    progress.stage.store(1, Ordering::Relaxed);
    let mut warnings = Vec::new();
    let from_listing = |listing: &Listing, grouping: Option<&catalog::Grouping>| -> Result<(Vec<Obj>, HashMap<String, String>)> {
        let objects = listing.files.iter().map(|f| Obj::from_row(&listing.bucket, f)).collect();
        let mut groups = HashMap::new();
        if let Some(g) = grouping.filter(|g| g.group_by_mode != catalog::GroupByMode::None) {
            let built = catalog::build(listing, &catalog::Grouping { selected_groups: Vec::new(), ..g.clone() }, &super::now_iso())?;
            for (group, uris) in &built.grouped_instances {
                for uri in uris {
                    if let Ok((_, path)) = split_uri(uri) {
                        groups.insert(path, group.clone());
                    }
                }
            }
        }
        Ok((objects, groups))
    };
    let (objects, groups) = match source {
        ImageSource::None => (Vec::new(), HashMap::new()),
        ImageSource::Prefix { gcs_prefix } => {
            let request = image_request(gcs_prefix, &["images", "video"])?;
            let listing = catalog::scan(need(client)?, &request, progress).await?;
            if listing.truncated {
                warnings.push(format!("Stopped listing at {} images.", listing.files.len()));
            }
            from_listing(&listing, None)?
        }
        ImageSource::Listing { request } => {
            let listing = match listed {
                Some(l) => l.clone(),
                None => catalog::scan(need(client)?, request, progress).await?,
            };
            from_listing(&listing, Some(&request.grouping))?
        }
        ImageSource::Catalog { path } => {
            let bytes = read_bytes(client, path).await?;
            let (uris, groups) = parse_oasis(&bytes)?;
            resolve_uris(client, &uris, &groups, progress, &mut warnings).await?
        }
        ImageSource::Uris { uris, groups } => resolve_uris(client, uris, groups, progress, &mut warnings).await?,
    };
    Ok((objects, groups, warnings))
}

/// gs:// URIs and groups from an OASIS catalog (or a saved catalog's JSON).
pub fn parse_oasis(bytes: &[u8]) -> Result<(Vec<String>, Groups)> {
    let v: Value = serde_json::from_slice(bytes).context("The catalog isn't JSON")?;
    let v = v.get("catalog").cloned().unwrap_or(v);
    let list = |v: &Value| -> Vec<String> { v.as_array().map(|a| a.iter().filter_map(|u| u.as_str().map(str::to_string)).collect()).unwrap_or_default() };
    let map = |v: &Value| -> BTreeMap<String, Vec<String>> { v.as_object().map(|m| m.iter().map(|(k, u)| (k.clone(), list(u))).collect()).unwrap_or_default() };
    let mut groups = BTreeMap::new();
    let mut uris = Vec::new();
    for key in ["instances_grouped", "grouped_instances"] {
        if let Some(g) = v.get(key) {
            groups = map(g);
        }
    }
    match v.get("instances") {
        Some(Value::Array(_)) => uris = list(&v["instances"]),
        Some(Value::Object(_)) if groups.is_empty() => groups = map(&v["instances"]),
        _ => {}
    }
    if uris.is_empty() {
        uris = list(v.get("flat_instances").unwrap_or(&Value::Null));
    }
    if uris.is_empty() {
        uris = groups.values().flatten().cloned().collect();
    }
    if uris.is_empty() {
        bail!("The catalog has no gs:// paths");
    }
    Ok((uris, groups))
}

/// List the folders the URIs are in and keep their objects (URIs not found are named, unverified).
async fn resolve_uris(client: Option<&GcsClient>, uris: &[String], groups: &BTreeMap<String, Vec<String>>, progress: &OpProgress, warnings: &mut Vec<String>) -> Result<(Vec<Obj>, HashMap<String, String>)> {
    let mut by_bucket: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for uri in uris {
        let (b, p) = split_uri(uri)?;
        by_bucket.entry(b).or_default().push(p);
    }
    let mut objects = Vec::new();
    for (bucket, paths) in &by_bucket {
        // The folder all the paths are in.
        let mut common = paths[0].rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
        for p in paths {
            while !p.starts_with(&common) {
                common = common.trim_end_matches('/').rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
            }
        }
        let request = image_request(&format!("gs://{bucket}/{common}"), &["all"])?;
        let listing = catalog::scan(need(client)?, &request, progress).await?;
        let found: HashMap<&str, &catalog::FileRow> = listing.files.iter().map(|f| (f.name.as_str(), f)).collect();
        let mut missing = 0;
        for p in paths {
            match found.get(p.as_str()) {
                Some(row) => objects.push(Obj::from_row(bucket, row)),
                None => {
                    missing += 1;
                    objects.push(Obj { bucket: bucket.clone(), path: p.clone(), ..Default::default() });
                }
            }
        }
        if missing > 0 {
            warnings.push(format!("{missing} catalog entries in gs://{bucket} weren't found in the bucket."));
        }
    }
    let mut by_path = HashMap::new();
    for (group, list) in groups {
        for uri in list {
            if let Ok((_, p)) = split_uri(uri) {
                by_path.insert(p, group.clone());
            }
        }
    }
    Ok((objects, by_path))
}

// ----- YOLO label folders -----

fn fnv(text: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn is_names_file(name: &str) -> bool {
    let b = basename(name).to_ascii_lowercase();
    b == "classes.txt" || b == "labels.txt" || b.ends_with(".names") || b == "readme.txt" || b == "notes.txt"
}

/// Class names from data.yaml or a classes.txt (one per line).
fn names_from(text: &str, name: &str) -> super::yolo::DataYaml {
    if name.ends_with(".txt") || name.ends_with(".names") {
        super::yolo::DataYaml { names: text.lines().map(str::trim).filter(|l| !l.is_empty()).enumerate().map(|(i, n)| (i as i64, n.to_string())).collect(), kpt_shape: None }
    } else {
        super::yolo::parse_data_yaml(text)
    }
}

/// Label files under a folder or gs:// prefix: (path, text), with the class names if found.
pub async fn yolo_files(client: Option<&GcsClient>, root: &str, yaml: Option<&str>, cache: &Path, progress: &OpProgress) -> Result<(Vec<(String, String)>, Option<super::yolo::DataYaml>)> {
    let mut names = None;
    if let Some(y) = yaml.filter(|y| !y.is_empty()) {
        let text = String::from_utf8_lossy(&read_bytes(client, y).await?).to_string();
        names = Some(names_from(&text, y));
    }
    if root.starts_with("gs://") {
        let client = need(client)?;
        let (bucket, mut prefix) = split_uri(root)?;
        if !prefix.is_empty() && !prefix.ends_with('/') {
            // A data.yaml (or one label file): its folder.
            prefix = prefix.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
        }
        let mut found: Vec<(String, String, u64)> = Vec::new();
        let mut token = None;
        loop {
            if progress.cancel.load(Ordering::Relaxed) {
                bail!("stopped");
            }
            let (page, next) = client.list_raw(&bucket, &prefix, token.as_deref(), "name,size,generation", false).await?;
            for item in page {
                let name = item.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
                let generation = item.get("generation").and_then(Value::as_str).unwrap_or_default().to_string();
                let size = item.get("size").and_then(Value::as_str).and_then(|s| s.parse().ok()).unwrap_or(0);
                if names.is_none() && (name.ends_with("/data.yaml") || name.ends_with("/dataset.yaml") || name.ends_with("/classes.txt")) {
                    let text = String::from_utf8_lossy(&read_bytes(Some(client), &format!("gs://{bucket}/{name}")).await?).to_string();
                    names = Some(names_from(&text, &name));
                }
                if name.ends_with(".txt") && !is_names_file(&name) {
                    found.push((name, generation, size));
                }
            }
            match next {
                Some(t) => token = Some(t),
                None => break,
            }
        }
        // data.yaml usually sits one folder up from labels/.
        if names.is_none() {
            let parent = prefix.trim_end_matches('/').rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
            for candidate in ["data.yaml", "dataset.yaml", "classes.txt"] {
                if let Ok(bytes) = read_bytes(Some(client), &format!("gs://{bucket}/{parent}{candidate}")).await {
                    names = Some(names_from(&String::from_utf8_lossy(&bytes), candidate));
                    break;
                }
            }
        }
        progress.total.store(found.len() as u64, Ordering::Relaxed);
        std::fs::create_dir_all(cache).ok();
        let files: Vec<Result<(String, String)>> = stream::iter(found)
            .map(|(name, generation, size)| {
                let bucket = bucket.clone();
                async move {
                    let cached = cache.join(format!("{}.txt", fnv(&format!("{bucket}/{name}#{generation}"))));
                    let text = if let Ok(t) = std::fs::read_to_string(&cached) {
                        t
                    } else if size == 0 {
                        String::new()
                    } else {
                        let bytes = client.download(&bucket, &name, Some(&generation).filter(|g| !g.is_empty()).map(|g| g.as_str())).await.map_err(|e| anyhow::anyhow!("{name}: {e}"))?.bytes().await?;
                        let t = String::from_utf8_lossy(&bytes).to_string();
                        let _ = std::fs::write(&cached, &t);
                        t
                    };
                    progress.done.fetch_add(1, Ordering::Relaxed);
                    Ok((name, text))
                }
            })
            .buffer_unordered(32)
            .collect()
            .await;
        let mut out = Vec::with_capacity(files.len());
        for f in files {
            out.push(f?);
        }
        out.sort();
        return Ok((out, names));
    }
    // A folder on this computer (or a data.yaml in it).
    let mut dir = PathBuf::from(root);
    if dir.is_file() {
        dir = dir.parent().map(Path::to_path_buf).unwrap_or_default();
    }
    if !dir.is_dir() {
        bail!("{root} isn't a folder");
    }
    let base = dir.parent().map(Path::to_path_buf).unwrap_or_else(|| dir.clone());
    let names_found = names.clone();
    let (files, names_local) = tokio::task::spawn_blocking(move || -> Result<LabelFiles> {
        let mut names = names_found;
        for candidate in [dir.join("data.yaml"), dir.join("dataset.yaml"), base.join("data.yaml"), base.join("dataset.yaml"), dir.join("classes.txt"), base.join("classes.txt")] {
            if names.is_some() {
                break;
            }
            if let Ok(text) = std::fs::read_to_string(&candidate) {
                names = Some(names_from(&text, &candidate.to_string_lossy()));
            }
        }
        let mut out = Vec::new();
        for entry in walkdir::WalkDir::new(&dir).into_iter().filter_map(|e| e.ok()) {
            let p = entry.path();
            if !entry.file_type().is_file() || p.extension().is_none_or(|e| e != "txt") || is_names_file(&p.to_string_lossy()) {
                continue;
            }
            let rel = p.strip_prefix(&base).unwrap_or(p).to_string_lossy().replace('\\', "/");
            out.push((rel, std::fs::read_to_string(p).unwrap_or_default()));
        }
        out.sort();
        Ok((out, names))
    })
    .await??;
    progress.done.fetch_add(files.len() as u64, Ordering::Relaxed);
    Ok((files, names_local))
}

/// Read one label set.
pub async fn load_set(client: Option<&GcsClient>, spec: &SetSpec, sets: &[LabelSet], cache: &Path, review: &mut Review, progress: &OpProgress) -> Result<LabelSet> {
    let format = match spec.format {
        Some(f) => f,
        None => sniff_source(client, &spec.path).await?.format,
    };
    let mut set = match format {
        Format::Coco | Format::Kwcoco => {
            let bytes = read_bytes(client, &spec.path).await?;
            let set = tokio::task::block_in_place(|| super::coco::read(&bytes, &spec.name, spec.role, &spec.path, review))?;
            progress.done.fetch_add(1, Ordering::Relaxed);
            set
        }
        Format::CocoResults => {
            let paired = spec.pair_with.and_then(|i| sets.get(i)).or_else(|| sets.iter().find(|s| matches!(s.format, Format::Coco | Format::Kwcoco))).context("COCO results need a COCO or kwcoco set with the images: add that first")?;
            let bytes = read_bytes(client, &spec.path).await?;
            super::coco::read_results(&bytes, &spec.name, &spec.path, paired, review)?
        }
        Format::Yolo => {
            let (files, names) = yolo_files(client, &spec.path, spec.yolo_yaml.as_deref(), &cache.join("labels"), progress).await?;
            if files.is_empty() {
                bail!("No YOLO label files (.txt) under {}", spec.path);
            }
            super::yolo::read(files, names.as_ref(), spec.yolo_task, &spec.name, spec.role, &spec.path, &spec.path, review)?
        }
        Format::Oasis => bail!("{} is an image catalog: choose it as the images instead", spec.path),
        Format::Sites => bail!("{} is a site table: add it under Sites instead", spec.path),
        Format::Unknown => bail!("JetStream can't tell what {} is", spec.path),
    };
    set.label_space = spec.label_space;
    Ok(set)
}

/// Open a review from its spec. `listed`: a catalog listing already made (no listing again).
pub async fn open(client: Option<&GcsClient>, spec: &ReviewSpec, listed: Option<&Listing>, cache: &Path, progress: &OpProgress) -> Result<(Review, Option<SiteLink>)> {
    let (objects, groups, mut warnings) = load_images(client, &spec.images, listed, progress).await?;
    let mut review = Review::default();
    progress.stage.store(2, Ordering::Relaxed);
    progress.done.store(0, Ordering::Relaxed);
    let mut sets: Vec<LabelSet> = Vec::new();
    for s in &spec.sets {
        if progress.cancel.load(Ordering::Relaxed) {
            bail!("stopped");
        }
        let set = load_set(client, s, &sets, cache, &mut review, progress).await.with_context(|| format!("Couldn't read “{}”", s.name))?;
        warnings.extend(set.warnings.iter().map(|w| format!("{}: {w}", set.name)));
        sets.push(set);
    }
    progress.stage.store(3, Ordering::Relaxed);
    let (images, report) = tokio::task::block_in_place(|| super::join::join(objects, &groups, &mut sets, &spec.join));
    review.images = images;
    review.sets = sets;
    review.join = report;
    review.warnings = warnings;
    review.reindex();
    let mut link = None;
    if let Some(sites) = spec.sites.as_ref().filter(|s| !s.path.is_empty()) {
        match read_sites(client, sites).await {
            Ok((list, w)) => {
                review.sites = list;
                review.warnings.extend(w);
                let (chosen, n) = super::sites::link(&mut review, &sites.link);
                if n == 0 && !review.sites.is_empty() {
                    review.warnings.push("No image could be linked to a site: choose how sites appear in your file names under Sources.".into());
                }
                link = Some(chosen);
            }
            Err(e) => review.warnings.push(format!("Sites: {e:#}")),
        }
    }
    Ok((review, link))
}

pub async fn read_sites(client: Option<&GcsClient>, spec: &SitesSpec) -> Result<(Vec<super::Site>, Vec<String>)> {
    let bytes = read_bytes(client, &spec.path).await?;
    let table = super::sites::read_table(&bytes, &spec.path)?;
    super::sites::sites_from(&table, spec)
}

// ----- suggestions -----

#[derive(Debug, Clone, Serialize)]
pub struct Suggestion {
    pub path: String,
    pub format: Format,
    pub detail: String,
    pub role: Role,
    pub size: u64,
}

const LABEL_FOLDERS: &[&str] = &["labels", "label", "annotations", "annotation", "anns", "predictions", "preds", "results", "detections", "runs", "gt", "ground_truth", "meta", "metadata", "sites"];

pub fn guess_role(path: &str) -> Role {
    let p = path.to_ascii_lowercase();
    if ["pred", "result", "detect", "infer", "output", "model", "runs/"].iter().any(|k| p.contains(k)) {
        Role::Predictions
    } else {
        Role::GroundTruth
    }
}

/// Label files, catalogs and site tables in or next to gs://bucket/prefix/.
pub async fn discover(client: &GcsClient, bucket: &str, prefix: &str) -> Result<Vec<Suggestion>> {
    let prefix = if prefix.is_empty() || prefix.ends_with('/') { prefix.to_string() } else { format!("{prefix}/") };
    let parent = prefix.trim_end_matches('/').rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
    let mut levels = vec![prefix.clone()];
    if parent != prefix {
        levels.push(parent);
    }
    let mut seen_levels = std::collections::HashSet::new();
    let mut out: Vec<Suggestion> = Vec::new();
    let mut i = 0;
    let mut sniffed = 0;
    while i < levels.len() && i < 12 {
        let level = levels[i].clone();
        i += 1;
        if !seen_levels.insert(level.clone()) {
            continue;
        }
        let (items, prefixes, _) = client.list_level(bucket, &level, None, "name,size").await?;
        for p in prefixes {
            let name = p.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
            if name == "labels" {
                out.push(Suggestion { path: format!("gs://{bucket}/{p}"), format: Format::Yolo, detail: "Folder of YOLO label files".into(), role: guess_role(&p), size: 0 });
            } else if LABEL_FOLDERS.contains(&name.as_str()) || name.starts_with("pred") {
                levels.push(p);
            }
        }
        for item in items {
            let name = item.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            let size = item.get("size").and_then(Value::as_str).and_then(|s| s.parse().ok()).unwrap_or(0);
            let lower = name.to_ascii_lowercase();
            let interesting = [".json", ".yaml", ".yml", ".csv", ".tsv", ".geojson"].iter().any(|e| lower.ends_with(e));
            if !interesting || sniffed >= 40 {
                continue;
            }
            sniffed += 1;
            let uri = format!("gs://{bucket}/{name}");
            let head = client.download_range(bucket, &name, None, 0, HEAD - 1).await.unwrap_or_default();
            let s = sniff(&name, &head);
            if s.format != Format::Unknown {
                out.push(Suggestion { path: uri, format: s.format, detail: s.detail, role: if s.format == Format::CocoResults { Role::Predictions } else { guess_role(&name) }, size });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oasis_shapes() {
        let (u, g) = parse_oasis(br#"{"instances": ["gs://b/a/1.jpg", "gs://b/a/2.jpg"], "instances_grouped": {"S1": ["gs://b/a/1.jpg"]}}"#).unwrap();
        assert_eq!((u.len(), g["S1"].len()), (2, 1));
        let (u, g) = parse_oasis(br#"{"instances": {"S1": ["gs://b/a/1.jpg"], "S2": ["gs://b/a/2.jpg"]}}"#).unwrap();
        assert_eq!((u.len(), g.len()), (2, 2));
        let (u, _) = parse_oasis(br#"{"catalog": {"flat_instances": ["gs://b/x.jpg"], "grouped_instances": {}}}"#).unwrap();
        assert_eq!(u, vec!["gs://b/x.jpg"]);
        assert!(parse_oasis(b"{}").is_err());
    }

    #[test]
    fn spec_round_trip() {
        let spec: ReviewSpec = serde_json::from_value(serde_json::json!({
            "name": "x",
            "images": { "kind": "prefix", "gcs_prefix": "gs://b/p/" },
            "sets": [{ "name": "gt", "path": "/tmp/a.json" }, { "name": "v4", "role": "predictions", "path": "gs://b/labels/", "format": "yolo" }],
            "sites": { "path": "s.csv", "link": { "mode": "folder", "index": 1 } }
        }))
        .unwrap();
        assert_eq!(spec.sets[1].role, Role::Predictions);
        assert_eq!(spec.sites.as_ref().unwrap().link, SiteLink::Folder { index: 1 });
        assert!(spec.join.ignore_case);
        let back: ReviewSpec = serde_json::from_str(&serde_json::to_string(&spec).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::to_value(&spec).unwrap());
        assert_eq!(spec.sources(), "gs://b/p/ · 2 label sets · sites");
        let mut other = back.clone();
        other.name = "renamed".into();
        assert_eq!(other.fingerprint(), spec.fingerprint(), "the name isn't part of the dataset");
        other.sets.pop();
        assert_ne!(other.fingerprint(), spec.fingerprint());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn local_yolo_folder() {
        let dir = tempfile::tempdir().unwrap();
        let labels = dir.path().join("ds").join("labels").join("train");
        std::fs::create_dir_all(&labels).unwrap();
        std::fs::write(labels.join("a.txt"), "0 0.5 0.5 0.2 0.2\n1 0.1 0.1 0.1 0.1 0.9\n").unwrap();
        std::fs::write(labels.join("classes.txt"), "fish\ncoral\n").unwrap();
        std::fs::write(dir.path().join("ds").join("data.yaml"), "names:\n  0: fish\n  1: coral\n").unwrap();
        let root = dir.path().join("ds").join("labels").to_string_lossy().to_string();
        let (files, names) = yolo_files(None, &root, None, dir.path(), &OpProgress::default()).await.unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].0, "labels/train/a.txt");
        assert_eq!(names.unwrap().names, vec![(0, "fish".to_string()), (1, "coral".to_string())]);
    }
}
