//! Browse: filter and sort the whole review, then send one page of images with their labels.

use serde::{Deserialize, Serialize};

use super::issues::{IssueKind, Issues};
use super::{ImageKind, ImageState, Review, Role, Status};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LabelsFilter {
    #[default]
    Any,
    /// At least one ground-truth label.
    Labeled,
    /// Listed in the ground truth with no objects.
    Negative,
    /// Not in any ground-truth set.
    Unlabeled,
    /// Has predictions above the score.
    Predicted,
    /// Ground truth and predictions disagree (with an evaluation: any FP or FN).
    Disagree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    Path,
    Name,
    LabelsDesc,
    LabelsAsc,
    ScoreAsc,
    ErrorsDesc,
    FpDesc,
    FnDesc,
    SizeDesc,
    Newest,
    Random,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Query {
    #[serde(default)]
    pub search: String,
    /// Images with any of these classes (in the shown sets).
    #[serde(default)]
    pub categories: Vec<u32>,
    /// Label sets shown (empty: all).
    #[serde(default)]
    pub sets: Vec<usize>,
    #[serde(default)]
    pub min_score: Option<f32>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub site: Option<u32>,
    #[serde(default)]
    pub status: Option<Status>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub labels: LabelsFilter,
    #[serde(default)]
    pub issue: Option<IssueKind>,
    #[serde(default)]
    pub kind: Option<ImageKind>,
    /// Only these images (a map selection, a confusion cell).
    #[serde(default)]
    pub images: Option<Vec<u32>>,
    /// A confusion-matrix cell (row, column) of the current evaluation.
    #[serde(default)]
    pub cell: Option<(usize, usize)>,
    #[serde(default)]
    pub sort: Sort,
    /// Most annotations sent per image and set (the viewer asks with a high cap).
    #[serde(default)]
    pub max_anns: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnnOut {
    pub id: i64,
    pub category: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bbox: Option<[f32; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poly: Option<Vec<Vec<f32>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keypoints: Option<Vec<f32>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub edited: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mask: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SetAnns {
    pub set: usize,
    pub total: usize,
    pub anns: Vec<AnnOut>,
    /// The image has a record in this set.
    pub listed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub index: u32,
    pub key: String,
    pub name: String,
    pub kind: ImageKind,
    pub bucket: Option<String>,
    pub entry: Option<crate::browse::Entry>,
    pub missing: bool,
    pub verified: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub probe: Option<super::Probe>,
    pub frame: Option<u32>,
    pub parent: Option<u32>,
    pub fps: Option<f64>,
    pub video: Option<u32>,
    pub group: Option<String>,
    pub site: Option<String>,
    pub location: Option<(f64, f64)>,
    pub state: ImageState,
    pub issues: Vec<IssueKind>,
    pub sets: Vec<SetAnns>,
    /// Labeled frames of a video row.
    pub frames: usize,
    /// (tp, fp, fn) from the current evaluation.
    pub eval: Option<(u32, u32, u32)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Page {
    pub total: usize,
    pub offset: usize,
    pub items: Vec<Item>,
}

pub fn entry_for(obj: &super::Obj) -> crate::browse::Entry {
    crate::browse::Entry {
        name: super::basename(&obj.path).to_string(),
        path: obj.path.clone(),
        is_folder: false,
        size: Some(obj.size),
        updated: obj.uploaded.clone(),
        storage_class: obj.storage_class.clone(),
        content_type: obj.content_type.clone(),
        generation: obj.generation.clone(),
        modified: obj.modified,
        created: None,
    }
}

fn shown_sets(review: &Review, q: &Query) -> Vec<usize> {
    if q.sets.is_empty() {
        (0..review.sets.len()).collect()
    } else {
        q.sets.iter().copied().filter(|s| *s < review.sets.len()).collect()
    }
}

fn keep_score(review: &Review, si: usize, a: &super::Ann, min: Option<f32>) -> bool {
    review.sets[si].role == Role::GroundTruth || match (min, a.score()) {
        (Some(m), Some(s)) => s >= m,
        _ => true,
    }
}

/// Labeled frames under each video row.
pub fn frame_counts(review: &Review) -> Vec<usize> {
    let mut counts = vec![0; review.images.len()];
    for img in &review.images {
        if let Some(p) = img.parent {
            counts[p as usize] += 1;
        }
    }
    counts
}

/// Image rows matching the query, sorted.
pub fn select(review: &Review, issues: Option<&Issues>, q: &Query) -> Vec<u32> {
    let sets = shown_sets(review, q);
    let gt: Vec<usize> = review.gt_sets().map(|(i, _)| i).collect();
    let preds: Vec<usize> = review.sets.iter().enumerate().filter(|(_, s)| s.role == Role::Predictions).map(|(i, _)| i).collect();
    let search = q.search.trim().to_lowercase();
    let only: Option<std::collections::HashSet<u32>> = match (&q.images, q.cell.and_then(|c| review.eval.as_ref()?.cell_images.get(&c))) {
        (Some(list), _) => Some(list.iter().copied().collect()),
        (None, Some(list)) => Some(list.iter().copied().collect()),
        _ => None,
    };
    let mut listed_gt = vec![false; review.images.len()];
    for &si in &gt {
        for r in &review.sets[si].records {
            if let Some(l) = listed_gt.get_mut(r.image as usize) {
                *l = true;
            }
        }
    }
    // A video row stands for its labelled frames.
    let mut frames_of: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for (i, img) in review.images.iter().enumerate() {
        if let Some(p) = img.parent {
            frames_of.entry(p).or_default().push(i as u32);
            if listed_gt[i] {
                listed_gt[p as usize] = true;
            }
        }
    }
    let rows = |i: u32| std::iter::once(i).chain(frames_of.get(&i).into_iter().flatten().copied());
    let count = |i: u32, list: &[usize]| -> usize { rows(i).map(|r| list.iter().map(|&si| review.sets[si].on_image(r).filter(|a| keep_score(review, si, a, q.min_score)).count()).sum::<usize>()).sum() };
    let mut out: Vec<u32> = (0..review.images.len() as u32)
        .filter(|&i| {
            let img = &review.images[i as usize];
            // Frames show inside their video unless asked for.
            match q.kind {
                Some(k) if img.kind != k => return false,
                None if img.kind == ImageKind::Frame && only.is_none() && q.issue.is_none() => return false,
                _ => {}
            }
            if only.as_ref().is_some_and(|o| !o.contains(&i)) {
                return false;
            }
            let state = &review.states[i as usize];
            if q.status.is_some_and(|s| s != state.status) {
                return false;
            }
            if let Some(t) = &q.tag {
                if !state.tags.iter().any(|x| x == t) {
                    return false;
                }
            }
            if let Some(g) = &q.group {
                if img.group.as_deref().unwrap_or("(none)") != g {
                    return false;
                }
            }
            if q.site.is_some() && img.site != q.site {
                return false;
            }
            if let Some(kind) = q.issue {
                if issues.and_then(|x| x.per_image.get(i as usize)).is_none_or(|m| m & kind.bit() == 0) {
                    return false;
                }
            }
            if !search.is_empty() && !img.key.to_lowercase().contains(&search) && !state.note.as_deref().is_some_and(|n| n.to_lowercase().contains(&search)) && !state.tags.iter().any(|t| t.to_lowercase().contains(&search)) {
                return false;
            }
            if !q.categories.is_empty() && !rows(i).any(|r| sets.iter().any(|&si| review.sets[si].on_image(r).any(|a| q.categories.contains(&a.category) && keep_score(review, si, a, q.min_score)))) {
                return false;
            }
            match q.labels {
                LabelsFilter::Any => true,
                LabelsFilter::Labeled => count(i, &gt) > 0,
                LabelsFilter::Negative => listed_gt[i as usize] && count(i, &gt) == 0,
                LabelsFilter::Unlabeled => !listed_gt[i as usize],
                LabelsFilter::Predicted => count(i, &preds) > 0,
                LabelsFilter::Disagree => match review.eval.as_ref().and_then(|e| e.per_image.get(i as usize)) {
                    Some(e) => e.1 + e.2 > 0,
                    None => count(i, &gt) != count(i, &preds),
                },
            }
        })
        .collect();
    let key = |i: &u32| &review.images[*i as usize];
    match q.sort {
        Sort::Path => out.sort_by(|a, b| key(a).key.cmp(&key(b).key)),
        Sort::Name => out.sort_by_key(|a| key(a).name.to_lowercase()),
        Sort::LabelsDesc => out.sort_by_key(|i| std::cmp::Reverse(count(*i, &sets))),
        Sort::LabelsAsc => out.sort_by_key(|i| count(*i, &sets)),
        Sort::ScoreAsc => {
            let low = |i: u32| -> f32 { preds.iter().flat_map(|&si| review.sets[si].on_image(i).filter_map(|a| a.score())).fold(f32::INFINITY, f32::min) };
            out.sort_by(|a, b| low(*a).partial_cmp(&low(*b)).unwrap_or(std::cmp::Ordering::Equal));
        }
        Sort::ErrorsDesc | Sort::FpDesc | Sort::FnDesc => {
            let e = |i: u32| review.eval.as_ref().and_then(|e| e.per_image.get(i as usize)).copied().unwrap_or_default();
            out.sort_by_key(|i| {
                let (_, fp, fn_) = e(*i);
                std::cmp::Reverse(match q.sort {
                    Sort::FpDesc => fp,
                    Sort::FnDesc => fn_,
                    _ => fp + fn_,
                })
            });
        }
        Sort::SizeDesc => out.sort_by_key(|i| std::cmp::Reverse(key(i).object.as_ref().map_or(0, |o| o.size))),
        Sort::Newest => out.sort_by_key(|i| std::cmp::Reverse(key(i).object.as_ref().and_then(|o| o.modified).unwrap_or(0))),
        Sort::Random => out.sort_by_key(|i| (*i as u64).wrapping_mul(0x9E3779B97F4A7C15).rotate_left(17)),
    }
    out
}

/// One image row as the app shows it, with up to `max_anns` annotations per shown set.
pub fn item(review: &Review, issues: Option<&Issues>, i: u32, q: &Query, frames: Option<&[usize]>) -> Item {
    let img = &review.images[i as usize];
    let max = q.max_anns.unwrap_or(400);
    let sets = shown_sets(review, q)
        .into_iter()
        .map(|si| {
            let set = &review.sets[si];
            let all: Vec<&super::Ann> = set.on_image(i).filter(|a| keep_score(review, si, a, q.min_score)).collect();
            SetAnns {
                set: si,
                total: all.len(),
                listed: set.rec_by_image.contains_key(&i),
                anns: all
                    .iter()
                    .take(max)
                    .map(|a| AnnOut {
                        id: a.id,
                        category: a.category,
                        bbox: a.bbox,
                        poly: a.poly.as_ref().map(|p| p.as_ref().clone()),
                        score: a.score(),
                        track: a.track().map(str::to_string),
                        keypoints: a.more.as_ref().and_then(|m| m.keypoints.clone()),
                        edited: a.edited,
                        mask: a.poly.is_none() && a.more.as_ref().is_some_and(|m| m.seg_raw.is_some()),
                    })
                    .collect(),
            }
        })
        .collect();
    let mask = issues.and_then(|x| x.per_image.get(i as usize)).copied().unwrap_or(0);
    Item {
        index: i,
        key: img.key.clone(),
        name: img.name.clone(),
        kind: img.kind,
        bucket: img.object.as_ref().map(|o| o.bucket.clone()),
        entry: img.object.as_ref().map(entry_for),
        missing: img.object.is_none(),
        verified: img.object.as_ref().is_some_and(|o| o.verified),
        width: img.width,
        height: img.height,
        probe: img.probe,
        frame: img.frame,
        parent: img.parent,
        fps: img.fps.or_else(|| img.parent.and_then(|p| review.images[p as usize].fps)),
        video: img.video,
        group: img.group.clone(),
        site: img.site.and_then(|s| review.sites.get(s as usize)).map(|s| s.name.clone()),
        location: img.location().or_else(|| img.site.and_then(|s| review.sites.get(s as usize)).map(|s| (s.lat, s.lon))),
        state: review.states[i as usize].clone(),
        issues: super::issues::ALL.iter().copied().filter(|k| mask & k.bit() != 0).collect(),
        sets,
        frames: frames.and_then(|f| f.get(i as usize)).copied().unwrap_or(0),
        eval: review.eval.as_ref().and_then(|e| e.per_image.get(i as usize)).copied(),
    }
}

pub fn page(review: &Review, issues: Option<&Issues>, q: &Query, offset: usize, limit: usize) -> Page {
    let rows = select(review, issues, q);
    let frames = frame_counts(review);
    Page { total: rows.len(), offset, items: rows.iter().skip(offset).take(limit.min(500)).map(|&i| item(review, issues, i, q, Some(&frames))).collect() }
}

/// The labeled frames of a video row, in frame order.
pub fn frames_of(review: &Review, issues: Option<&Issues>, video: u32, q: &Query) -> Vec<Item> {
    let mut rows: Vec<u32> = (0..review.images.len() as u32).filter(|&i| review.images[i as usize].parent == Some(video)).collect();
    rows.sort_by_key(|&i| review.images[i as usize].frame.unwrap_or(0));
    rows.into_iter().map(|i| item(review, issues, i, q, None)).collect()
}

/// Frames of a frame-sequence video (images sharing a kwcoco video id), in frame order.
pub fn sequence_of(review: &Review, image: u32) -> Vec<(u32, u32)> {
    let Some(v) = review.images[image as usize].video else { return Vec::new() };
    let mut rows: Vec<(u32, u32)> = review.images.iter().enumerate().filter(|(_, img)| img.video == Some(v) && img.kind == ImageKind::Still).map(|(i, img)| (img.frame.unwrap_or(i as u32), i as u32)).collect();
    rows.sort();
    rows
}
