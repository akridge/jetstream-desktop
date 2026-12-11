//! Dataset review: images in Cloud Storage joined with their labels (COCO, kwcoco, COCO
//! results, YOLO) by file name, for the app's Dataset review view.
//!
//! - **Model:** one table of images (each storage object, plus records whose image is
//!   missing), a shared category table (by name), and one `LabelSet` per label file. Each set
//!   keeps its own image records and annotations in its own units (pixels or YOLO's 0–1), and
//!   everything it doesn't model (info, licenses, extra fields) so exports keep it.
//! - **Originals are never changed:** corrections are edits (see `edits`) kept in the review's
//!   SQLite file (`store`) and replayed when the review is opened again; `export` writes new
//!   versions.
//! - **Heavy work stays here:** the app asks for pages (`query`), numbers (`stats`), problems
//!   (`issues`) and model scores (`eval`); nothing sends the whole dataset to the webview.

pub mod coco;
pub mod edits;
pub mod eval;
pub mod export;
pub mod issues;
pub mod join;
pub mod load;
pub mod probe;
pub mod query;
pub mod sites;
pub mod sniff;
pub mod stats;
pub mod store;
pub mod viame;
pub mod yolo;

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

pub use join::JoinOptions;

/// Ground truth or a model's predictions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    #[default]
    GroundTruth,
    Predictions,
}

/// What a file holds (see `sniff`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Coco,
    Kwcoco,
    CocoResults,
    Yolo,
    /// VIAME / DIVE CSV: boxes and tracks, one row per box.
    ViameCsv,
    Oasis,
    Sites,
    Unknown,
}

/// The units of a set's coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Units {
    #[default]
    Pixels,
    /// 0–1 of the image's width and height (YOLO).
    Normalized,
}

/// Which way up the labels were drawn: on the picture as it's shown (EXIF orientation applied)
/// or on the stored pixels. `Auto` decides per image from the record's size (see the app's
/// overlay).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LabelSpace {
    #[default]
    Auto,
    Upright,
    Raw,
}

/// A storage object (an image or a video).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Obj {
    pub bucket: String,
    pub path: String,
    pub size: u64,
    pub generation: Option<String>,
    pub storage_class: Option<String>,
    pub content_type: Option<String>,
    pub md5: Option<String>,
    pub crc32c: Option<String>,
    pub uploaded: Option<String>,
    pub modified: Option<i64>,
    /// Seen in a listing (false when only a label file names it).
    pub verified: bool,
}

impl Obj {
    pub fn from_row(bucket: &str, row: &crate::catalog::FileRow) -> Self {
        Self {
            bucket: bucket.to_string(),
            path: row.name.clone(),
            size: row.size,
            generation: row.generation.clone(),
            storage_class: row.storage_class.clone(),
            content_type: row.content_type.clone(),
            md5: row.md5.clone(),
            crc32c: row.crc32c.clone(),
            uploaded: row.uploaded.clone(),
            modified: row.modified.or(row.created),
            verified: true,
        }
    }

    pub fn uri(&self) -> String {
        format!("gs://{}/{}", self.bucket, self.path)
    }
}

/// What a row of the image table is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ImageKind {
    #[default]
    Still,
    /// A video file in the bucket.
    Video,
    /// A labeled frame of a video file (`parent` is the video's row).
    Frame,
}

/// What the image's header says (filled in by `probe`, or by the viewer).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct Probe {
    /// Stored pixel size (before EXIF orientation).
    pub width: u32,
    pub height: u32,
    /// EXIF orientation 1–8 (1: upright).
    pub orientation: u8,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

impl Probe {
    /// The size as shown (90° orientations swap width and height).
    pub fn upright(&self) -> (u32, u32) {
        if (5..=8).contains(&self.orientation) {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Image {
    /// The object path (`path#frame` for a frame), or the record's file name when missing.
    pub key: String,
    /// File name to show.
    pub name: String,
    pub kind: ImageKind,
    pub object: Option<Obj>,
    /// Width and height as the label files give them.
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub probe: Option<Probe>,
    /// The video row of a frame.
    pub parent: Option<u32>,
    pub frame: Option<u32>,
    /// Video id (shared across sets by name) and frames per second, for kwcoco videos.
    pub video: Option<u32>,
    pub fps: Option<f64>,
    /// Catalog group (or folder), and site.
    pub group: Option<String>,
    pub site: Option<u32>,
    /// A location from the label record (lat/lon fields) or EXIF.
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// A site key read from the label record (`site`, `site_id`, `station`).
    pub site_field: Option<String>,
    /// A record matched several objects equally well (see `join`).
    pub ambiguous: bool,
}

impl Image {
    pub fn missing(&self) -> bool {
        self.object.is_none()
    }

    /// Size in label pixels: the records' size, else the probe's upright size.
    pub fn size(&self) -> Option<(u32, u32)> {
        match (self.width, self.height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
            _ => self.probe.filter(|p| p.width > 0).map(|p| p.upright()),
        }
    }

    pub fn location(&self) -> Option<(f64, f64)> {
        match (self.lat, self.lon) {
            (Some(lat), Some(lon)) => Some((lat, lon)),
            _ => self.probe.and_then(|p| Some((p.lat?, p.lon?))),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Category {
    pub name: String,
    pub supercategory: Option<String>,
}

/// An id from a label file: COCO and kwcoco use integers; a few tools use strings.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Id {
    Int(i64),
    Text(String),
}

impl Id {
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Id::Int(n) => Some(*n),
            Id::Text(t) => t.parse().ok(),
        }
    }
}

impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Id::Int(n) => write!(f, "{n}"),
            Id::Text(t) => f.write_str(t),
        }
    }
}

/// One image record of a label set.
#[derive(Debug, Clone)]
pub struct Record {
    pub id: Id,
    /// The file name as the label file gives it (for YOLO: the label file's path).
    pub file_name: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub video_id: Option<Id>,
    pub frame_index: Option<u32>,
    /// Fields we don't model (JSON object text), kept for export.
    pub extra: Option<Box<str>>,
    /// The joined image row (`u32::MAX` until joined).
    pub image: u32,
    /// Added by an edit (exported only if it has annotations).
    pub added: bool,
}

/// One category of a set: its id in the file and the shared category it maps to.
#[derive(Debug, Clone)]
pub struct SetCategory {
    pub id: Id,
    pub shared: u32,
    pub extra: Option<Box<str>>,
}

/// Rarely used parts of an annotation (kept out of line to keep `Ann` small).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnnMore {
    pub track: Option<String>,
    /// Segmentation as given, when it isn't plain polygons (RLE) or until it's edited.
    pub seg_raw: Option<Box<str>>,
    /// COCO keypoints [x, y, visibility, ...].
    pub keypoints: Option<Vec<f32>>,
    pub area: Option<f64>,
    pub extra: Option<Box<str>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ann {
    pub id: i64,
    /// Index into the set's records.
    pub rec: u32,
    /// Shared category.
    pub category: u32,
    /// [x, y, w, h] from the top left, in the set's units.
    pub bbox: Option<[f32; 4]>,
    /// Outline rings, each [x0, y0, x1, y1, ...].
    pub poly: Option<Box<Vec<Vec<f32>>>>,
    /// Prediction score (NaN: none).
    pub score: f32,
    pub deleted: bool,
    /// Changed by an edit (exports recompute its area and write its outline).
    pub edited: bool,
    pub more: Option<Box<AnnMore>>,
}

impl Ann {
    pub fn new(id: i64, rec: u32, category: u32) -> Self {
        Self { id, rec, category, bbox: None, poly: None, score: f32::NAN, deleted: false, edited: false, more: None }
    }

    pub fn score(&self) -> Option<f32> {
        (!self.score.is_nan()).then_some(self.score)
    }

    pub fn more_mut(&mut self) -> &mut AnnMore {
        self.more.get_or_insert_with(Default::default)
    }

    pub fn track(&self) -> Option<&str> {
        self.more.as_ref().and_then(|m| m.track.as_deref())
    }

    /// The box, or the outline's bounds.
    pub fn bounds(&self) -> Option<[f32; 4]> {
        if let Some(b) = self.bbox {
            return Some(b);
        }
        let rings = self.poly.as_ref()?;
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for ring in rings.iter() {
            for p in ring.chunks_exact(2) {
                x0 = x0.min(p[0]);
                y0 = y0.min(p[1]);
                x1 = x1.max(p[0]);
                y1 = y1.max(p[1]);
            }
        }
        (x1 >= x0).then_some([x0, y0, x1 - x0, y1 - y0])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum YoloTask {
    Detect,
    Segment,
    Obb,
    Pose,
}

#[derive(Debug, Clone, Default)]
pub struct YoloInfo {
    pub task: Option<YoloTask>,
    /// Keypoints per object and values per keypoint (pose).
    pub kpt_shape: Option<(usize, usize)>,
    /// Where the label files are (local folder or gs:// prefix), for writing new versions.
    pub root: String,
}

#[derive(Debug, Clone)]
pub struct LabelSet {
    pub name: String,
    pub role: Role,
    pub format: Format,
    /// The file, folder or gs:// path it was read from.
    pub source: String,
    pub units: Units,
    pub label_space: LabelSpace,
    pub records: Vec<Record>,
    pub anns: Vec<Ann>,
    pub categories: Vec<SetCategory>,
    /// The file's other top-level keys (info, licenses, videos, tracks, ...), as JSON text.
    pub top_extra: Vec<(String, Box<str>)>,
    /// Videos from a kwcoco file: (id, name, fps).
    pub videos: Vec<(Id, String, Option<f64>)>,
    pub yolo: Option<YoloInfo>,
    pub warnings: Vec<String>,
    /// Annotations per image row (positions in `anns`), built by `index`.
    pub by_image: Vec<Vec<u32>>,
    /// Annotation id -> position.
    pub by_id: HashMap<i64, u32>,
    /// Category id in the file -> shared category.
    pub cat_by_id: HashMap<Id, u32>,
    /// Image row -> record (first one, if several).
    pub rec_by_image: HashMap<u32, u32>,
}

impl LabelSet {
    pub fn new(name: &str, role: Role, format: Format, source: &str) -> Self {
        Self {
            name: name.to_string(),
            role,
            format,
            source: source.to_string(),
            units: if format == Format::Yolo { Units::Normalized } else { Units::Pixels },
            label_space: LabelSpace::Auto,
            records: Vec::new(),
            anns: Vec::new(),
            categories: Vec::new(),
            top_extra: Vec::new(),
            videos: Vec::new(),
            yolo: None,
            warnings: Vec::new(),
            by_image: Vec::new(),
            by_id: HashMap::new(),
            cat_by_id: HashMap::new(),
            rec_by_image: HashMap::new(),
        }
    }

    /// Rebuild the indexes (after joining, or after edits that add annotations).
    pub fn index(&mut self, images: usize) {
        self.by_image = vec![Vec::new(); images];
        self.by_id.clear();
        self.rec_by_image.clear();
        for (i, rec) in self.records.iter().enumerate() {
            if (rec.image as usize) < images {
                self.rec_by_image.entry(rec.image).or_insert(i as u32);
            }
        }
        for (pos, ann) in self.anns.iter().enumerate() {
            self.by_id.insert(ann.id, pos as u32);
            let image = self.records[ann.rec as usize].image;
            if (image as usize) < images {
                self.by_image[image as usize].push(pos as u32);
            }
        }
    }

    pub fn image_of(&self, ann: &Ann) -> u32 {
        self.records[ann.rec as usize].image
    }

    /// Live annotations on an image row.
    pub fn on_image(&self, image: u32) -> impl Iterator<Item = &Ann> {
        self.by_image.get(image as usize).into_iter().flatten().map(|&p| &self.anns[p as usize]).filter(|a| !a.deleted)
    }

    pub fn ann(&self, id: i64) -> Option<&Ann> {
        self.by_id.get(&id).map(|&p| &self.anns[p as usize])
    }

    pub fn ann_mut(&mut self, id: i64) -> Option<&mut Ann> {
        self.by_id.get(&id).copied().map(|p| &mut self.anns[p as usize])
    }

    pub fn next_ann_id(&self) -> i64 {
        self.anns.iter().map(|a| a.id).max().unwrap_or(0) + 1
    }

    pub fn live(&self) -> impl Iterator<Item = &Ann> {
        self.anns.iter().filter(|a| !a.deleted)
    }

    /// The record for an image row, adding one when the set has none (an annotation added to an
    /// image the file didn't list).
    pub fn record_for(&mut self, image: u32, img: &Image) -> u32 {
        if let Some(&rec) = self.rec_by_image.get(&image) {
            return rec;
        }
        let next = match self.format {
            Format::Yolo => Id::Text(img.key.clone()),
            _ => Id::Int(self.records.iter().filter_map(|r| r.id.as_int()).max().unwrap_or(0) + 1),
        };
        let file_name = match self.format {
            Format::Yolo => yolo::label_path_for(&img.key),
            _ => img.object.as_ref().map(|o| o.path.clone()).unwrap_or_else(|| img.key.clone()),
        };
        self.records.push(Record {
            id: next,
            file_name,
            width: img.width,
            height: img.height,
            video_id: None,
            frame_index: img.frame,
            extra: None,
            image,
            added: true,
        });
        let rec = (self.records.len() - 1) as u32;
        self.rec_by_image.insert(image, rec);
        rec
    }

    /// Box in the image's pixels (normalized sets need the image size).
    pub fn pixel_box(&self, ann: &Ann, size: Option<(u32, u32)>) -> Option<[f32; 4]> {
        let b = ann.bounds()?;
        match self.units {
            Units::Pixels => Some(b),
            Units::Normalized => {
                let (w, h) = size?;
                Some([b[0] * w as f32, b[1] * h as f32, b[2] * w as f32, b[3] * h as f32])
            }
        }
    }
}

/// Review state of one image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Unreviewed,
    Reviewed,
    Flagged,
    Excluded,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ImageState {
    pub status: Status,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Site {
    pub key: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    /// Other columns (a few, for the site card).
    #[serde(default)]
    pub props: Vec<(String, String)>,
}

/// A loaded review.
#[derive(Debug, Default)]
pub struct Review {
    pub images: Vec<Image>,
    pub categories: Vec<Category>,
    pub sets: Vec<LabelSet>,
    pub sites: Vec<Site>,
    pub states: Vec<ImageState>,
    pub join: join::JoinReport,
    /// Problems reading the sources.
    pub warnings: Vec<String>,
    pub by_key: HashMap<String, u32>,
    /// Model scores, when asked for (cleared by edits).
    pub eval: Option<eval::EvalResult>,
}

impl Review {
    /// The shared category for a name (added when new).
    pub fn category(&mut self, name: &str, supercategory: Option<&str>) -> u32 {
        let wanted = name.trim();
        if let Some(i) = self.categories.iter().position(|c| c.name.eq_ignore_ascii_case(wanted)) {
            if self.categories[i].supercategory.is_none() {
                self.categories[i].supercategory = supercategory.map(str::to_string);
            }
            return i as u32;
        }
        self.categories.push(Category { name: wanted.to_string(), supercategory: supercategory.map(str::to_string) });
        (self.categories.len() - 1) as u32
    }

    /// Rebuild every index (after joining or loading edits).
    pub fn reindex(&mut self) {
        let n = self.images.len();
        self.by_key = self.images.iter().enumerate().map(|(i, img)| (img.key.clone(), i as u32)).collect();
        for set in &mut self.sets {
            set.index(n);
        }
        if self.states.len() != n {
            self.states.resize(n, ImageState::default());
        }
    }

    pub fn image_index(&self, key: &str) -> Option<u32> {
        self.by_key.get(key).copied()
    }

    pub fn gt_sets(&self) -> impl Iterator<Item = (usize, &LabelSet)> {
        self.sets.iter().enumerate().filter(|(_, s)| s.role == Role::GroundTruth)
    }
}

// ----- small helpers shared by the formats -----

pub(crate) fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub(crate) fn stem(name: &str) -> &str {
    let base = basename(name);
    match base.rfind('.') {
        Some(dot) if dot > 0 => &base[..dot],
        _ => base,
    }
}

pub(crate) fn extension(name: &str) -> String {
    let base = basename(name);
    match base.rfind('.') {
        Some(dot) if dot > 0 => base[dot + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

pub const VIDEO_EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "webm", "mkv", "avi", "mpg", "mpeg"];
pub const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "jpe", "png", "gif", "webp", "bmp", "tif", "tiff"];

pub fn is_video_name(name: &str) -> bool {
    VIDEO_EXTENSIONS.contains(&extension(name).as_str())
}

pub fn is_image_name(name: &str) -> bool {
    IMAGE_EXTENSIONS.contains(&extension(name).as_str())
}

/// JSON object text of a map, or None when it's empty.
pub(crate) fn extra_text(map: serde_json::Map<String, serde_json::Value>) -> Option<Box<str>> {
    (!map.is_empty()).then(|| serde_json::Value::Object(map).to_string().into_boxed_str())
}

pub(crate) fn extra_map(text: Option<&str>) -> serde_json::Map<String, serde_json::Value> {
    text.and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
        .and_then(|v| match v {
            serde_json::Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default()
}

/// Seconds since 1970 as RFC 3339 (UTC).
pub fn now_iso() -> String {
    crate::catalog::iso_utc(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0))
}

#[cfg(test)]
pub(crate) mod fixtures;

#[cfg(test)]
mod tests;
