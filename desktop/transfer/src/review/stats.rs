//! The Overview tab's numbers: counts, class mix per label set, boxes per image, box sizes and
//! shapes, where boxes sit in the frame, scores, groups, storage and review progress.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use super::join::JoinReport;
use super::{Format, ImageKind, LabelSpace, Review, Role, Status, Units};

#[derive(Debug, Clone, Serialize)]
pub struct Bin {
    pub label: String,
    pub count: usize,
}

fn bins(labels: &[&str], counts: Vec<usize>) -> Vec<Bin> {
    labels.iter().zip(counts).map(|(l, c)| Bin { label: l.to_string(), count: c }).collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct SetStats {
    pub name: String,
    pub role: Role,
    pub format: Format,
    pub units: Units,
    pub label_space: LabelSpace,
    pub source: String,
    pub records: usize,
    pub anns: usize,
    pub deleted: usize,
    pub edited: usize,
    pub outlines: usize,
    pub tracks: usize,
    pub images_with_anns: usize,
    /// Records with no annotations (explicit negatives).
    pub negatives: usize,
    pub per_image: Vec<Bin>,
    /// COCO area bands (needs pixel sizes): small < 32², medium < 96², large; unknown.
    pub size_bands: Vec<Bin>,
    /// Box side relative to the image (sqrt of area share), 10 bins 0–1.
    pub relative: Vec<Bin>,
    pub aspect: Vec<Bin>,
    /// 10 × 10 counts of box centers (rows top to bottom).
    pub heatmap: Vec<Vec<usize>>,
    pub scores: Vec<Bin>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CategoryRow {
    pub index: u32,
    pub name: String,
    pub supercategory: Option<String>,
    /// Live annotations in each set.
    pub counts: Vec<usize>,
    /// Images with this class in each set.
    pub images: Vec<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GroupRow {
    pub key: String,
    pub images: usize,
    pub anns: Vec<usize>,
    pub reviewed: usize,
    pub site: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct States {
    pub unreviewed: usize,
    pub reviewed: usize,
    pub flagged: usize,
    pub excluded: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub images: usize,
    pub stills: usize,
    pub videos: usize,
    pub frames: usize,
    pub missing: usize,
    pub bytes: u64,
    pub storage_classes: Vec<Bin>,
    pub cold: usize,
    pub sizes_known: usize,
    pub image_sizes: Vec<Bin>,
    pub located: usize,
    pub sites: usize,
    pub sites_linked: usize,
    pub states: States,
    pub sets: Vec<SetStats>,
    pub categories: Vec<CategoryRow>,
    pub groups: Vec<GroupRow>,
    pub group_count: usize,
    pub timeline: Vec<Bin>,
    pub join: JoinReport,
    pub warnings: Vec<String>,
    pub tags: Vec<Bin>,
}

const PER_IMAGE: &[&str] = &["0", "1", "2–5", "6–10", "11–20", "21–50", "51–100", "100+"];
const BANDS: &[&str] = &["Small (< 32 px)", "Medium (< 96 px)", "Large", "Unknown"];
const ASPECT: &[&str] = &["< 1:4", "1:4–1:2", "1:2–1:1", "1:1–2:1", "2:1–4:1", "> 4:1"];
const TENTHS: &[&str] = &["0–0.1", "0.1–0.2", "0.2–0.3", "0.3–0.4", "0.4–0.5", "0.5–0.6", "0.6–0.7", "0.7–0.8", "0.8–0.9", "0.9–1"];

fn per_image_bin(n: usize) -> usize {
    match n {
        0 => 0,
        1 => 1,
        2..=5 => 2,
        6..=10 => 3,
        11..=20 => 4,
        21..=50 => 5,
        51..=100 => 6,
        _ => 7,
    }
}

fn tenth(v: f32) -> usize {
    ((v.clamp(0.0, 0.9999)) * 10.0) as usize
}

pub fn set_stats(review: &Review, si: usize) -> SetStats {
    let set = &review.sets[si];
    let mut per_image = vec![0; PER_IMAGE.len()];
    let mut bands = vec![0; 4];
    let mut relative = vec![0; 10];
    let mut aspect = vec![0; ASPECT.len()];
    let mut heat = vec![vec![0usize; 10]; 10];
    let mut scores = vec![0; 10];
    let (mut anns, mut deleted, mut edited, mut outlines) = (0, 0, 0, 0);
    let mut tracks = std::collections::HashSet::new();
    for a in &set.anns {
        if a.deleted {
            deleted += 1;
            continue;
        }
        anns += 1;
        edited += a.edited as usize;
        outlines += a.poly.is_some() as usize;
        if let Some(t) = a.track() {
            tracks.insert(t.to_string());
        }
        if let Some(s) = a.score() {
            scores[tenth(s)] += 1;
        }
        let Some(b) = a.bounds() else { continue };
        let img = &review.images[set.image_of(a) as usize];
        let size = img.size();
        if b[3] > 0.0 && b[2] > 0.0 {
            // Aspect in pixels when the image size is known (normalized boxes need it).
            let r = match (set.units, size) {
                (Units::Normalized, Some((w, h))) => (b[2] * w as f32) / (b[3] * h as f32),
                (Units::Normalized, None) => b[2] / b[3],
                _ => b[2] / b[3],
            };
            let i = match r {
                r if r < 0.25 => 0,
                r if r < 0.5 => 1,
                r if r < 1.0 => 2,
                r if r < 2.0 => 3,
                r if r < 4.0 => 4,
                _ => 5,
            };
            aspect[i] += 1;
        }
        let norm = match (set.units, size) {
            (Units::Normalized, _) => Some(b),
            (Units::Pixels, Some((w, h))) => Some([b[0] / w as f32, b[1] / h as f32, b[2] / w as f32, b[3] / h as f32]),
            _ => None,
        };
        if let Some(n) = norm {
            relative[tenth((n[2].max(0.0) * n[3].max(0.0)).sqrt())] += 1;
            let (cx, cy) = (n[0] + n[2] / 2.0, n[1] + n[3] / 2.0);
            heat[tenth(cy)][tenth(cx)] += 1;
        }
        match set.pixel_box(a, size) {
            Some(p) => {
                let area = p[2] * p[3];
                bands[if area < 32.0 * 32.0 { 0 } else if area < 96.0 * 96.0 { 1 } else { 2 }] += 1;
            }
            None => bands[3] += 1,
        }
    }
    let mut images_with_anns = 0;
    let mut negatives = 0;
    let mut has_record = vec![false; review.images.len()];
    for r in &set.records {
        if let Some(h) = has_record.get_mut(r.image as usize) {
            *h = true;
        }
    }
    for (i, recorded) in has_record.iter().enumerate() {
        if !recorded {
            continue;
        }
        let n = set.on_image(i as u32).count();
        per_image[per_image_bin(n)] += 1;
        if n > 0 {
            images_with_anns += 1;
        } else {
            negatives += 1;
        }
    }
    SetStats {
        name: set.name.clone(),
        role: set.role,
        format: set.format,
        units: set.units,
        label_space: set.label_space,
        source: set.source.clone(),
        records: set.records.iter().filter(|r| !r.added).count(),
        anns,
        deleted,
        edited,
        outlines,
        tracks: tracks.len(),
        images_with_anns,
        negatives,
        per_image: bins(PER_IMAGE, per_image),
        size_bands: bins(BANDS, bands),
        relative: bins(TENTHS, relative),
        aspect: bins(ASPECT, aspect),
        heatmap: heat,
        scores: if set.role == Role::Predictions || scores.iter().any(|c| *c > 0) { bins(TENTHS, scores) } else { Vec::new() },
        warnings: set.warnings.clone(),
    }
}

pub fn categories(review: &Review) -> Vec<CategoryRow> {
    let n = review.categories.len();
    let mut counts = vec![vec![0usize; review.sets.len()]; n];
    let mut images = vec![vec![0usize; review.sets.len()]; n];
    for (si, set) in review.sets.iter().enumerate() {
        let mut seen: HashMap<(u32, u32), ()> = HashMap::new();
        for a in set.live() {
            counts[a.category as usize][si] += 1;
            if seen.insert((a.category, set.image_of(a)), ()).is_none() {
                images[a.category as usize][si] += 1;
            }
        }
    }
    review
        .categories
        .iter()
        .enumerate()
        .map(|(i, c)| CategoryRow { index: i as u32, name: c.name.clone(), supercategory: c.supercategory.clone(), counts: counts[i].clone(), images: images[i].clone() })
        .collect()
}

pub fn overview(review: &Review) -> Overview {
    let mut storage: BTreeMap<String, usize> = BTreeMap::new();
    let mut sizes: HashMap<(u32, u32), usize> = HashMap::new();
    let mut months: BTreeMap<String, usize> = BTreeMap::new();
    let mut tags: HashMap<String, usize> = HashMap::new();
    let (mut stills, mut videos, mut frames, mut missing, mut bytes, mut cold, mut sizes_known, mut located) = (0, 0, 0, 0, 0u64, 0, 0, 0);
    let mut states = States::default();
    for (i, img) in review.images.iter().enumerate() {
        match img.kind {
            ImageKind::Still => stills += 1,
            ImageKind::Video => videos += 1,
            ImageKind::Frame => frames += 1,
        }
        let state = review.states.get(i).cloned().unwrap_or_default();
        match state.status {
            Status::Unreviewed => states.unreviewed += 1,
            Status::Reviewed => states.reviewed += 1,
            Status::Flagged => states.flagged += 1,
            Status::Excluded => states.excluded += 1,
        }
        for t in state.tags {
            *tags.entry(t).or_default() += 1;
        }
        if img.location().is_some() {
            located += 1;
        }
        if img.kind == ImageKind::Frame {
            continue;
        }
        match &img.object {
            None => missing += 1,
            Some(o) => {
                bytes += o.size;
                let class = o.storage_class.clone().unwrap_or_else(|| "Unknown".into());
                if crate::thumbs::is_cold(Some(&class)) {
                    cold += 1;
                }
                *storage.entry(class).or_default() += 1;
                if let Some(secs) = o.modified {
                    let date = crate::catalog::iso_utc(secs);
                    *months.entry(date[..7].to_string()).or_default() += 1;
                } else if let Some(up) = o.uploaded.as_ref().filter(|u| u.len() >= 7) {
                    *months.entry(up[..7].to_string()).or_default() += 1;
                }
            }
        }
        if let Some(s) = img.size() {
            sizes_known += 1;
            *sizes.entry(s).or_default() += 1;
        }
    }
    let mut image_sizes: Vec<Bin> = sizes.into_iter().map(|((w, h), c)| Bin { label: format!("{w}×{h}"), count: c }).collect();
    image_sizes.sort_by(|a, b| b.count.cmp(&a.count).then(a.label.cmp(&b.label)));
    image_sizes.truncate(12);
    let mut tag_bins: Vec<Bin> = tags.into_iter().map(|(label, count)| Bin { label, count }).collect();
    tag_bins.sort_by(|a, b| b.count.cmp(&a.count).then(a.label.cmp(&b.label)));
    let (groups, group_count) = groups(review);
    Overview {
        images: review.images.len(),
        stills,
        videos,
        frames,
        missing,
        bytes,
        storage_classes: storage.into_iter().map(|(label, count)| Bin { label, count }).collect(),
        cold,
        sizes_known,
        image_sizes,
        located,
        sites: review.sites.len(),
        sites_linked: review.images.iter().filter(|i| i.site.is_some()).count(),
        states,
        sets: (0..review.sets.len()).map(|i| set_stats(review, i)).collect(),
        categories: categories(review),
        groups,
        group_count,
        timeline: months.into_iter().map(|(label, count)| Bin { label, count }).collect(),
        join: review.join.clone(),
        warnings: review.warnings.clone(),
        tags: tag_bins,
    }
}

/// Groups (catalog group or folder) with their images and annotations, largest first (top 300).
pub fn groups(review: &Review) -> (Vec<GroupRow>, usize) {
    let mut by: HashMap<&str, GroupRow> = HashMap::new();
    for (i, img) in review.images.iter().enumerate() {
        if img.kind == ImageKind::Frame {
            continue;
        }
        let key = img.group.as_deref().unwrap_or("(none)");
        let row = by.entry(key).or_insert_with(|| GroupRow { key: key.to_string(), images: 0, anns: vec![0; review.sets.len()], reviewed: 0, site: None });
        row.images += 1;
        if review.states.get(i).is_some_and(|s| s.status != Status::Unreviewed) {
            row.reviewed += 1;
        }
        if row.site.is_none() {
            row.site = img.site.and_then(|s| review.sites.get(s as usize)).map(|s| s.name.clone());
        }
    }
    for (si, set) in review.sets.iter().enumerate() {
        for a in set.live() {
            let img = &review.images[set.image_of(a) as usize];
            let img = img.parent.map(|p| &review.images[p as usize]).unwrap_or(img);
            if let Some(row) = by.get_mut(img.group.as_deref().unwrap_or("(none)")) {
                row.anns[si] += 1;
            }
        }
    }
    let count = by.len();
    let mut rows: Vec<GroupRow> = by.into_values().collect();
    rows.sort_by(|a, b| b.images.cmp(&a.images).then(a.key.cmp(&b.key)));
    rows.truncate(300);
    (rows, count)
}

#[derive(Debug, Clone, Serialize)]
pub struct MapSite {
    pub index: u32,
    pub key: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub images: usize,
    pub reviewed: usize,
    /// Ground-truth labels on its images (all sets when there's no ground truth).
    pub labels: usize,
    /// Its most common classes (name, count), up to 3.
    pub top: Vec<(String, usize)>,
    pub props: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MapData {
    pub sites: Vec<MapSite>,
    /// Images with their own position: (lat, lon, image row); a sample when there are many.
    pub points: Vec<(f64, f64, u32)>,
    pub points_total: usize,
    /// Images with neither a site nor a position.
    pub unplaced: usize,
}

/// Most image points sent to the map.
const MAP_POINTS: usize = 20_000;

/// Sites with their image and label counts, and images placed by their own coordinates.
pub fn map(review: &Review) -> MapData {
    let gt: Vec<usize> = {
        let g: Vec<usize> = review.gt_sets().map(|(i, _)| i).collect();
        if g.is_empty() {
            (0..review.sets.len()).collect()
        } else {
            g
        }
    };
    let n = review.sites.len();
    let mut images = vec![0usize; n];
    let mut reviewed = vec![0usize; n];
    let mut labels = vec![0usize; n];
    let mut classes: Vec<HashMap<u32, usize>> = vec![HashMap::new(); n];
    let mut points = Vec::new();
    let mut unplaced = 0;
    for (i, img) in review.images.iter().enumerate() {
        let shown = img.kind != ImageKind::Frame;
        let site = img.site.or_else(|| img.parent.and_then(|p| review.images[p as usize].site)).map(|s| s as usize).filter(|s| *s < n);
        if let Some(s) = site {
            if shown {
                images[s] += 1;
                if review.states.get(i).is_some_and(|st| st.status != Status::Unreviewed) {
                    reviewed[s] += 1;
                }
            }
            for &si in &gt {
                for a in review.sets[si].on_image(i as u32) {
                    labels[s] += 1;
                    *classes[s].entry(a.category).or_default() += 1;
                }
            }
        }
        if !shown {
            continue;
        }
        match img.location() {
            Some((lat, lon)) => points.push((lat, lon, i as u32)),
            None if site.is_none() => unplaced += 1,
            None => {}
        }
    }
    let points_total = points.len();
    if points.len() > MAP_POINTS {
        let step = points.len() as f64 / MAP_POINTS as f64;
        points = (0..MAP_POINTS).map(|k| points[(k as f64 * step) as usize]).collect();
    }
    let sites = review
        .sites
        .iter()
        .enumerate()
        .map(|(s, site)| {
            let mut top: Vec<(String, usize)> = classes[s].iter().map(|(c, k)| (review.categories[*c as usize].name.clone(), *k)).collect();
            top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            top.truncate(3);
            MapSite { index: s as u32, key: site.key.clone(), name: site.name.clone(), lat: site.lat, lon: site.lon, images: images[s], reviewed: reviewed[s], labels: labels[s], top, props: site.props.clone() }
        })
        .collect();
    MapData { sites, points, points_total, unplaced }
}
