//! Problems in a dataset: images that can't be found or matched, labels outside the picture,
//! labelled twice, the wrong way up, conflicting copies, and classes out of balance.
//! Each kind is one row with a count; `per_image` marks which images have which (a bit each),
//! so Browse can filter to them.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::{ImageKind, Review, Role, Units};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    Missing,
    NotFound,
    Ambiguous,
    DuplicateRecord,
    UnknownCategory,
    Degenerate,
    OutOfBounds,
    OutOfRange,
    SizeMismatch,
    Rotated,
    DuplicateBox,
    TinyBox,
    ConflictingCopies,
    Unlabeled,
    Cold,
    RareClass,
    ClassMismatch,
}

pub const ALL: &[IssueKind] = &[
    IssueKind::Missing,
    IssueKind::NotFound,
    IssueKind::Ambiguous,
    IssueKind::DuplicateRecord,
    IssueKind::UnknownCategory,
    IssueKind::Degenerate,
    IssueKind::OutOfBounds,
    IssueKind::OutOfRange,
    IssueKind::SizeMismatch,
    IssueKind::Rotated,
    IssueKind::DuplicateBox,
    IssueKind::TinyBox,
    IssueKind::ConflictingCopies,
    IssueKind::Unlabeled,
    IssueKind::Cold,
    IssueKind::RareClass,
    IssueKind::ClassMismatch,
];

impl IssueKind {
    pub fn bit(self) -> u32 {
        1 << (ALL.iter().position(|k| *k == self).unwrap_or(0) as u32)
    }

    fn info(self) -> (&'static str, &'static str, &'static str) {
        match self {
            IssueKind::Missing => ("error", "Label records with no image", "The label file names an image that isn't in the image source."),
            IssueKind::NotFound => ("error", "Catalog entries not in the bucket", "The catalog lists files that the bucket doesn't have (moved or deleted)."),
            IssueKind::Ambiguous => ("error", "Records matching several images", "More than one image has the same name and folders; the record wasn't matched to any. See the candidates in the image's details."),
            IssueKind::DuplicateRecord => ("warning", "Images listed twice in one label set", "Two records of the same label set point at the same image."),
            IssueKind::UnknownCategory => ("error", "Labels with an unknown class", "Annotations use a category id the file's categories don't define."),
            IssueKind::Degenerate => ("error", "Empty boxes or outlines", "Boxes with no width or height, or outlines with fewer than three points."),
            IssueKind::OutOfBounds => ("warning", "Boxes outside the picture", "Boxes that reach past the image's edges."),
            IssueKind::OutOfRange => ("error", "YOLO values outside 0–1", "YOLO coordinates must be between 0 and 1 of the image."),
            IssueKind::SizeMismatch => ("warning", "Image size differs from the labels", "The size in the label file isn't the image's real size, so the boxes may be in the wrong place."),
            IssueKind::Rotated => ("info", "Labels drawn on unrotated photos", "The labels' size matches the stored pixels of a photo the camera turned (EXIF orientation); the overlay rotates them to match."),
            IssueKind::DuplicateBox => ("warning", "Objects labelled twice", "Two boxes of the same class cover nearly the same area (IoU over 0.95)."),
            IssueKind::TinyBox => ("info", "Tiny boxes", "Boxes smaller than the minimum size; often noise."),
            IssueKind::ConflictingCopies => ("warning", "Identical files with different labels", "Files with the same content (checksum) are labelled differently."),
            IssueKind::Unlabeled => ("info", "Images without labels", "Images in storage that no ground-truth label set mentions (different from images labelled as having no objects)."),
            IssueKind::Cold => ("info", "Images in cold storage", "Nearline, Coldline and Archive images cost money to preview."),
            IssueKind::RareClass => ("info", "Rare classes", "Classes with fewer than 5 ground-truth examples."),
            IssueKind::ClassMismatch => ("warning", "Classes only in labels or only in predictions", "A class appears in the ground truth but is never predicted, or the other way round."),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct IssueRow {
    pub kind: IssueKind,
    pub severity: &'static str,
    pub title: &'static str,
    pub text: &'static str,
    /// Things found (records, boxes, files).
    pub count: usize,
    /// Images affected.
    pub images: usize,
    /// For class issues: the classes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Issues {
    pub rows: Vec<IssueRow>,
    #[serde(skip)]
    pub per_image: Vec<u32>,
    pub tiny_px: f32,
}

/// One problem on one image, for the viewer.
#[derive(Debug, Clone, Serialize)]
pub struct ImageIssue {
    pub kind: IssueKind,
    pub set: Option<usize>,
    pub ann: Option<i64>,
    pub text: String,
}

pub fn iou(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    let inter = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
    let union = a[2] * a[3] + b[2] * b[3] - inter;
    if union <= 0.0 {
        0.0
    } else {
        inter / union
    }
}

/// Problems with one annotation (set units; `size` in pixels when known).
fn ann_problems(set: &super::LabelSet, a: &super::Ann, size: Option<(u32, u32)>, tiny: f32, out: &mut Vec<(IssueKind, String)>) {
    if let Some(rings) = &a.poly {
        if rings.iter().any(|r| r.len() < 6) {
            out.push((IssueKind::Degenerate, "Outline with fewer than three points".into()));
        }
    }
    let Some(b) = a.bounds() else {
        if a.more.as_ref().and_then(|m| m.seg_raw.as_ref()).is_none() && a.more.as_ref().and_then(|m| m.keypoints.as_ref()).is_none() {
            out.push((IssueKind::Degenerate, "No box or outline".into()));
        }
        return;
    };
    if !(b[2] > 0.0 && b[3] > 0.0) {
        out.push((IssueKind::Degenerate, format!("Box {:.1} × {:.1}", b[2], b[3])));
        return;
    }
    match set.units {
        Units::Normalized => {
            let e = 0.001;
            if b[0] < -e || b[1] < -e || b[0] + b[2] > 1.0 + e || b[1] + b[3] > 1.0 + e {
                out.push((IssueKind::OutOfRange, "Coordinates outside 0–1".into()));
            }
        }
        Units::Pixels => {
            if let Some((w, h)) = size {
                let (w, h) = (w as f32, h as f32);
                if b[0] < -1.0 || b[1] < -1.0 || b[0] + b[2] > w + 1.0 || b[1] + b[3] > h + 1.0 {
                    out.push((IssueKind::OutOfBounds, format!("Box reaches past the {w}×{h} image")));
                }
            }
        }
    }
    if let Some(p) = set.pixel_box(a, size) {
        if p[2] < tiny || p[3] < tiny {
            out.push((IssueKind::TinyBox, format!("{:.0} × {:.0} px", p[2], p[3])));
        }
    }
}

/// Every check over the whole review.
pub fn compute(review: &Review, tiny_px: f32) -> Issues {
    let n = review.images.len();
    let mut per_image = vec![0u32; n];
    let mut counts: HashMap<IssueKind, usize> = HashMap::new();
    let mut classes: HashMap<IssueKind, Vec<String>> = HashMap::new();
    let mut mark = |per_image: &mut Vec<u32>, image: u32, kind: IssueKind, count: usize| {
        if let Some(m) = per_image.get_mut(image as usize) {
            *m |= kind.bit();
        }
        *counts.entry(kind).or_default() += count;
    };
    let has_source = review.images.iter().any(|i| i.object.as_ref().is_some_and(|o| o.verified));
    let gt_sets: Vec<usize> = review.gt_sets().map(|(i, _)| i).collect();
    let label_sets: Vec<usize> = if gt_sets.is_empty() { (0..review.sets.len()).collect() } else { gt_sets.clone() };
    let mut labeled = vec![false; n];
    for &si in &label_sets {
        for r in &review.sets[si].records {
            if let Some(l) = labeled.get_mut(r.image as usize) {
                *l = true;
            }
        }
    }
    for (i, img) in review.images.iter().enumerate() {
        let i = i as u32;
        match &img.object {
            None if img.ambiguous => mark(&mut per_image, i, IssueKind::Ambiguous, 1),
            None => mark(&mut per_image, i, IssueKind::Missing, 1),
            Some(o) if has_source && !o.verified && img.kind != ImageKind::Frame => mark(&mut per_image, i, IssueKind::NotFound, 1),
            Some(o) => {
                if crate::thumbs::is_cold(o.storage_class.as_deref()) {
                    mark(&mut per_image, i, IssueKind::Cold, 1);
                }
                if img.kind == ImageKind::Still && o.verified && !labeled[i as usize] && !review.sets.is_empty() {
                    mark(&mut per_image, i, IssueKind::Unlabeled, 1);
                }
            }
        }
        // Size from the labels vs the image's header.
        if let (Some(w), Some(h), Some(p)) = (img.width, img.height, img.probe) {
            let (uw, uh) = p.upright();
            if (w, h) == (uw, uh) {
            } else if (w, h) == (p.width, p.height) {
                mark(&mut per_image, i, IssueKind::Rotated, 1);
            } else {
                mark(&mut per_image, i, IssueKind::SizeMismatch, 1);
            }
        }
    }
    for (si, set) in review.sets.iter().enumerate() {
        // Records per image.
        let mut recs: HashMap<u32, usize> = HashMap::new();
        for r in &set.records {
            if (r.image as usize) < n {
                *recs.entry(r.image).or_default() += 1;
            }
        }
        if set.format != super::Format::Yolo {
            for (image, c) in recs {
                if c > 1 {
                    mark(&mut per_image, image, IssueKind::DuplicateRecord, c - 1);
                }
            }
        }
        let mut problems = Vec::new();
        for a in set.live() {
            let image = set.image_of(a);
            if review.categories[a.category as usize].name.starts_with("unknown ") {
                mark(&mut per_image, image, IssueKind::UnknownCategory, 1);
            }
            problems.clear();
            ann_problems(set, a, review.images.get(image as usize).and_then(|i| i.size()), tiny_px, &mut problems);
            for (kind, _) in &problems {
                mark(&mut per_image, image, *kind, 1);
            }
        }
        // Objects labelled twice (same class, IoU > 0.95), per image.
        for (image, positions) in set.by_image.iter().enumerate() {
            if positions.len() < 2 || positions.len() > 3000 {
                continue;
            }
            let boxes: Vec<(u32, [f32; 4])> = positions.iter().map(|&p| &set.anns[p as usize]).filter(|a| !a.deleted).filter_map(|a| Some((a.category, a.bounds()?))).collect();
            let mut dups = 0;
            for x in 0..boxes.len() {
                for y in x + 1..boxes.len() {
                    if boxes[x].0 == boxes[y].0 && iou(&boxes[x].1, &boxes[y].1) > 0.95 {
                        dups += 1;
                    }
                }
            }
            if dups > 0 {
                mark(&mut per_image, image as u32, IssueKind::DuplicateBox, dups);
            }
        }
        let _ = si;
    }
    // Identical files (same checksum) with different ground-truth labels.
    let mut by_hash: HashMap<&str, Vec<u32>> = HashMap::new();
    for (i, img) in review.images.iter().enumerate() {
        if img.kind != ImageKind::Still {
            continue;
        }
        if let Some(h) = img.object.as_ref().and_then(|o| o.md5.as_deref().or(o.crc32c.as_deref())) {
            by_hash.entry(h).or_default().push(i as u32);
        }
    }
    let signature = |image: u32| -> Vec<(usize, u32, usize)> {
        let mut sig: HashMap<(usize, u32), usize> = HashMap::new();
        for &si in &label_sets {
            for a in review.sets[si].on_image(image) {
                *sig.entry((si, a.category)).or_default() += 1;
            }
        }
        let mut v: Vec<(usize, u32, usize)> = sig.into_iter().map(|((s, c), n)| (s, c, n)).collect();
        v.sort();
        v
    };
    for group in by_hash.values().filter(|g| g.len() > 1 && g.len() < 1000) {
        let first = signature(group[0]);
        if group.iter().skip(1).any(|&i| signature(i) != first) {
            for &i in group {
                mark(&mut per_image, i, IssueKind::ConflictingCopies, 1);
            }
        }
    }
    // Classes: rare in ground truth, or only on one side.
    if !gt_sets.is_empty() {
        let mut gt_count: HashMap<u32, usize> = HashMap::new();
        let mut gt_images: HashMap<u32, HashSet<u32>> = HashMap::new();
        for &si in &gt_sets {
            for a in review.sets[si].live() {
                *gt_count.entry(a.category).or_default() += 1;
                gt_images.entry(a.category).or_default().insert(review.sets[si].image_of(a));
            }
        }
        let rare: Vec<u32> = gt_count.iter().filter(|(_, c)| **c < 5).map(|(k, _)| *k).collect();
        for c in &rare {
            for &i in gt_images.get(c).into_iter().flatten() {
                mark(&mut per_image, i, IssueKind::RareClass, 0);
            }
            mark(&mut per_image, u32::MAX, IssueKind::RareClass, 1);
        }
        let mut names: Vec<String> = rare.iter().map(|c| review.categories[*c as usize].name.clone()).collect();
        names.sort();
        classes.insert(IssueKind::RareClass, names);
        let pred_sets: Vec<usize> = review.sets.iter().enumerate().filter(|(_, s)| s.role == Role::Predictions).map(|(i, _)| i).collect();
        if !pred_sets.is_empty() {
            let mut pred: HashMap<u32, HashSet<u32>> = HashMap::new();
            for &si in &pred_sets {
                for a in review.sets[si].live() {
                    pred.entry(a.category).or_default().insert(review.sets[si].image_of(a));
                }
            }
            let mut names = Vec::new();
            for c in gt_count.keys().filter(|c| !pred.contains_key(c)) {
                names.push(format!("{} (never predicted)", review.categories[*c as usize].name));
                for &i in gt_images.get(c).into_iter().flatten() {
                    mark(&mut per_image, i, IssueKind::ClassMismatch, 0);
                }
            }
            for (c, imgs) in pred.iter().filter(|(c, _)| !gt_count.contains_key(c)) {
                names.push(format!("{} (not in ground truth)", review.categories[*c as usize].name));
                for &i in imgs {
                    mark(&mut per_image, i, IssueKind::ClassMismatch, 0);
                }
            }
            mark(&mut per_image, u32::MAX, IssueKind::ClassMismatch, names.len());
            names.sort();
            classes.insert(IssueKind::ClassMismatch, names);
        }
    }
    let rows = ALL
        .iter()
        .filter_map(|&kind| {
            let images = per_image.iter().filter(|m| **m & kind.bit() != 0).count();
            let count = counts.get(&kind).copied().unwrap_or(0);
            if images == 0 && count == 0 {
                return None;
            }
            let (severity, title, text) = kind.info();
            Some(IssueRow { kind, severity, title, text, count: count.max(images.min(1)), images, classes: classes.remove(&kind).unwrap_or_default() })
        })
        .collect();
    Issues { rows, per_image, tiny_px }
}

/// The problems on one image (with the annotation they concern), for the viewer.
pub fn for_image(review: &Review, issues: &Issues, image: u32) -> Vec<ImageIssue> {
    let mut out = Vec::new();
    let img = &review.images[image as usize];
    let mask = issues.per_image.get(image as usize).copied().unwrap_or(0);
    for &kind in ALL {
        if mask & kind.bit() == 0 {
            continue;
        }
        let text = match kind {
            IssueKind::Ambiguous => {
                let candidates: Vec<&str> = review.join.ambiguous.iter().filter(|a| a.record.replace('\\', "/").ends_with(img.name.as_str())).flat_map(|a| a.candidates.iter().map(String::as_str)).take(6).collect();
                format!("Matches several images: {}", candidates.join(", "))
            }
            IssueKind::SizeMismatch | IssueKind::Rotated => {
                let p = img.probe.unwrap_or_default();
                format!("Labels say {}×{}; the image is {}×{} (orientation {})", img.width.unwrap_or(0), img.height.unwrap_or(0), p.width, p.height, p.orientation)
            }
            IssueKind::Unlabeled | IssueKind::Missing | IssueKind::NotFound | IssueKind::Cold | IssueKind::ConflictingCopies | IssueKind::RareClass | IssueKind::ClassMismatch | IssueKind::DuplicateRecord => kind.info().1.to_string(),
            _ => continue,
        };
        out.push(ImageIssue { kind, set: None, ann: None, text });
    }
    let size = img.size();
    for (si, set) in review.sets.iter().enumerate() {
        let anns: Vec<&super::Ann> = set.on_image(image).collect();
        let mut problems = Vec::new();
        for a in &anns {
            problems.clear();
            ann_problems(set, a, size, issues.tiny_px, &mut problems);
            if review.categories[a.category as usize].name.starts_with("unknown ") {
                problems.push((IssueKind::UnknownCategory, review.categories[a.category as usize].name.clone()));
            }
            for (kind, text) in problems.drain(..) {
                out.push(ImageIssue { kind, set: Some(si), ann: Some(a.id), text });
            }
        }
        for x in 0..anns.len() {
            for y in x + 1..anns.len() {
                if anns[x].category == anns[y].category {
                    if let (Some(a), Some(b)) = (anns[x].bounds(), anns[y].bounds()) {
                        if iou(&a, &b) > 0.95 {
                            out.push(ImageIssue { kind: IssueKind::DuplicateBox, set: Some(si), ann: Some(anns[y].id), text: format!("Same as annotation {}", anns[x].id) });
                        }
                    }
                }
            }
        }
    }
    out
}
