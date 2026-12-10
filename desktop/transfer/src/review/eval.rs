//! Scoring a prediction set against ground truth, the way COCO does for boxes:
//!
//! - **Matching:** per image and class, predictions in score order each take the unmatched
//!   ground-truth box with the highest IoU at or above the threshold (at most 100 per image).
//! - **AP:** precision made non-increasing, sampled at 101 recall points, averaged; mAP is the
//!   mean over classes with ground truth, at IoU 0.5 and over 0.5:0.95.
//! - **At the score threshold:** TP/FP/FN per class and per image (so Browse can sort by
//!   errors), and a confusion matrix from class-agnostic matching with a background row and
//!   column for missed and spurious boxes.

use std::collections::HashMap;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use super::issues::iou;
use super::{Review, Units};

fn half() -> f32 {
    0.5
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct EvalParams {
    pub gt: usize,
    pub pred: usize,
    #[serde(default = "half")]
    pub iou: f32,
    #[serde(default)]
    pub score: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClassEval {
    pub category: u32,
    pub name: String,
    pub gt: usize,
    pub preds: usize,
    pub tp: usize,
    pub fp: usize,
    #[serde(rename = "fn")]
    pub fn_: usize,
    pub precision: f64,
    pub recall: f64,
    /// AP at IoU 0.5 and averaged over 0.5:0.95 (-1: no ground truth).
    pub ap50: f64,
    pub ap: f64,
    /// Precision at recall 0, 0.05, ..., 1 (IoU 0.5).
    pub pr: Vec<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Confusion {
    /// Row and column labels; the last is "background".
    pub labels: Vec<String>,
    pub categories: Vec<Option<u32>>,
    /// rows: ground truth, columns: predicted.
    pub cells: Vec<Vec<usize>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EvalResult {
    pub params: EvalParams,
    pub classes: Vec<ClassEval>,
    pub map50: f64,
    pub map: f64,
    pub tp: usize,
    pub fp: usize,
    #[serde(rename = "fn")]
    pub fn_: usize,
    pub precision: f64,
    pub recall: f64,
    pub f1: f64,
    pub confusion: Confusion,
    /// Images skipped because the two sets use different units and the size isn't known.
    pub no_size: usize,
    /// (tp, fp, fn) per image at the score threshold.
    #[serde(skip)]
    pub per_image: Vec<(u32, u32, u32)>,
    /// Images per confusion cell (row, column), up to 5,000 each.
    #[serde(skip)]
    pub cell_images: HashMap<(usize, usize), Vec<u32>>,
}

const MAX_DETS: usize = 100;
const CELL_IMAGES: usize = 5000;

struct Obj {
    cat: u32,
    bbox: [f32; 4],
    score: f32,
}

/// Greedy COCO matching of `dets` (sorted by score, descending) to `gts`: for each det, the
/// matched gt index or None.
fn match_dets(gts: &[&Obj], dets: &[&Obj], thr: f32) -> Vec<Option<usize>> {
    let mut taken = vec![false; gts.len()];
    dets.iter()
        .map(|d| {
            let mut best = thr.min(1.0 - 1e-10);
            let mut m = None;
            for (g, gt) in gts.iter().enumerate() {
                if taken[g] {
                    continue;
                }
                let v = iou(&d.bbox, &gt.bbox);
                if v < best {
                    continue;
                }
                best = v;
                m = Some(g);
            }
            if let Some(g) = m {
                taken[g] = true;
            }
            m
        })
        .collect()
}

/// AP from detections (score, is_tp) across images and the ground-truth count.
fn average_precision(mut dets: Vec<(f32, bool)>, npos: usize, pr_out: Option<&mut Vec<f64>>) -> f64 {
    if npos == 0 {
        return -1.0;
    }
    dets.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let (mut tp, mut fp) = (0f64, 0f64);
    let mut rc = Vec::with_capacity(dets.len());
    let mut pr = Vec::with_capacity(dets.len());
    for (_, hit) in &dets {
        if *hit {
            tp += 1.0;
        } else {
            fp += 1.0;
        }
        rc.push(tp / npos as f64);
        pr.push(tp / (tp + fp + f64::EPSILON));
    }
    for i in (1..pr.len()).rev() {
        if pr[i] > pr[i - 1] {
            pr[i - 1] = pr[i];
        }
    }
    let sample = |thr: f64| -> f64 {
        // First index with recall >= thr (numpy searchsorted, side left).
        let i = rc.partition_point(|r| *r < thr);
        pr.get(i).copied().unwrap_or(0.0)
    };
    let q: Vec<f64> = (0..=100).map(|i| sample(i as f64 / 100.0)).collect();
    if let Some(out) = pr_out {
        *out = (0..=20).map(|i| sample(i as f64 / 20.0)).collect();
    }
    q.iter().sum::<f64>() / q.len() as f64
}

pub fn evaluate(review: &Review, params: EvalParams) -> Result<EvalResult> {
    let (Some(gt), Some(pr)) = (review.sets.get(params.gt), review.sets.get(params.pred)) else { bail!("Choose a ground-truth set and a prediction set") };
    if params.gt == params.pred {
        bail!("Choose two different label sets");
    }
    let n = review.images.len();
    let mixed = gt.units != pr.units;
    let mut no_size = 0;
    // Objects per image, in pixels when the units differ (else in the sets' shared units).
    let mut gts: Vec<Vec<Obj>> = (0..n).map(|_| Vec::new()).collect();
    let mut dts: Vec<Vec<Obj>> = (0..n).map(|_| Vec::new()).collect();
    for (i, img) in review.images.iter().enumerate() {
        let size = img.size();
        if mixed && size.is_none() && (gt.on_image(i as u32).next().is_some() || pr.on_image(i as u32).next().is_some()) {
            no_size += 1;
            continue;
        }
        let conv = |set: &super::LabelSet, a: &super::Ann| -> Option<[f32; 4]> { if mixed || set.units == Units::Pixels { set.pixel_box(a, size) } else { a.bounds() } };
        for a in gt.on_image(i as u32) {
            if let Some(b) = conv(gt, a) {
                gts[i].push(Obj { cat: a.category, bbox: b, score: 1.0 });
            }
        }
        for a in pr.on_image(i as u32) {
            if let Some(b) = conv(pr, a) {
                dts[i].push(Obj { cat: a.category, bbox: b, score: a.score().unwrap_or(1.0) });
            }
        }
        dts[i].sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    }
    let mut cats: Vec<u32> = gts.iter().chain(dts.iter()).flatten().map(|o| o.cat).collect();
    cats.sort();
    cats.dedup();
    let thresholds: Vec<f32> = (0..10).map(|i| 0.5 + 0.05 * i as f32).collect();
    let mut classes = Vec::new();
    let mut per_image = vec![(0u32, 0u32, 0u32); n];
    for &c in &cats {
        let mut npos = 0;
        let mut ap_dets: Vec<Vec<(f32, bool)>> = vec![Vec::new(); thresholds.len()];
        let (mut tp, mut fp, mut fn_, mut npred) = (0, 0, 0, 0);
        for i in 0..n {
            let g: Vec<&Obj> = gts[i].iter().filter(|o| o.cat == c).collect();
            let d: Vec<&Obj> = dts[i].iter().filter(|o| o.cat == c).take(MAX_DETS).collect();
            if g.is_empty() && d.is_empty() {
                continue;
            }
            npos += g.len();
            for (t, &thr) in thresholds.iter().enumerate() {
                let m = match_dets(&g, &d, thr);
                ap_dets[t].extend(d.iter().zip(&m).map(|(det, hit)| (det.score, hit.is_some())));
            }
            // At the chosen IoU and score.
            let ds: Vec<&Obj> = d.iter().copied().filter(|o| o.score >= params.score).collect();
            npred += ds.len();
            let m = match_dets(&g, &ds, params.iou);
            let hits = m.iter().filter(|h| h.is_some()).count();
            tp += hits;
            fp += ds.len() - hits;
            fn_ += g.len() - hits;
            let e = &mut per_image[i];
            e.0 += hits as u32;
            e.1 += (ds.len() - hits) as u32;
            e.2 += (g.len() - hits) as u32;
        }
        let mut pr_curve = Vec::new();
        let ap50 = average_precision(std::mem::take(&mut ap_dets[0]), npos, Some(&mut pr_curve));
        let aps: Vec<f64> = std::iter::once(ap50).chain(ap_dets.into_iter().skip(1).map(|d| average_precision(d, npos, None))).collect();
        let ap = if npos == 0 { -1.0 } else { aps.iter().sum::<f64>() / aps.len() as f64 };
        classes.push(ClassEval {
            category: c,
            name: review.categories[c as usize].name.clone(),
            gt: npos,
            preds: npred,
            tp,
            fp,
            fn_,
            precision: if tp + fp > 0 { tp as f64 / (tp + fp) as f64 } else { 0.0 },
            recall: if npos > 0 { tp as f64 / npos as f64 } else { 0.0 },
            ap50,
            ap,
            pr: pr_curve,
        });
    }
    let scored: Vec<&ClassEval> = classes.iter().filter(|c| c.ap50 >= 0.0).collect();
    let mean = |f: fn(&ClassEval) -> f64| if scored.is_empty() { 0.0 } else { scored.iter().map(|c| f(c)).sum::<f64>() / scored.len() as f64 };
    let (map50, map) = (mean(|c| c.ap50), mean(|c| c.ap));
    let (tp, fp, fn_) = classes.iter().fold((0, 0, 0), |acc, c| (acc.0 + c.tp, acc.1 + c.fp, acc.2 + c.fn_));
    let precision = if tp + fp > 0 { tp as f64 / (tp + fp) as f64 } else { 0.0 };
    let recall = if tp + fn_ > 0 { tp as f64 / (tp + fn_) as f64 } else { 0.0 };
    let f1 = if precision + recall > 0.0 { 2.0 * precision * recall / (precision + recall) } else { 0.0 };

    // Confusion matrix: class-agnostic matching at the IoU and score threshold.
    let bg = cats.len();
    let pos: HashMap<u32, usize> = cats.iter().enumerate().map(|(i, c)| (*c, i)).collect();
    let mut cells = vec![vec![0usize; bg + 1]; bg + 1];
    let mut cell_images: HashMap<(usize, usize), Vec<u32>> = HashMap::new();
    let mut note = |r: usize, c: usize, image: u32, cells: &mut Vec<Vec<usize>>| {
        cells[r][c] += 1;
        let list = cell_images.entry((r, c)).or_default();
        if list.last() != Some(&image) && list.len() < CELL_IMAGES {
            list.push(image);
        }
    };
    for i in 0..n {
        let g: Vec<&Obj> = gts[i].iter().collect();
        let d: Vec<&Obj> = dts[i].iter().filter(|o| o.score >= params.score).collect();
        if g.is_empty() && d.is_empty() {
            continue;
        }
        let m = match_dets(&g, &d, params.iou);
        let mut matched = vec![false; g.len()];
        for (det, hit) in d.iter().zip(&m) {
            match hit {
                Some(gi) => {
                    matched[*gi] = true;
                    note(pos[&g[*gi].cat], pos[&det.cat], i as u32, &mut cells);
                }
                None => note(bg, pos[&det.cat], i as u32, &mut cells),
            }
        }
        for (gi, gt) in g.iter().enumerate() {
            if !matched[gi] {
                note(pos[&gt.cat], bg, i as u32, &mut cells);
            }
        }
    }
    let mut labels: Vec<String> = cats.iter().map(|c| review.categories[*c as usize].name.clone()).collect();
    labels.push("background".into());
    let mut categories: Vec<Option<u32>> = cats.iter().map(|c| Some(*c)).collect();
    categories.push(None);
    Ok(EvalResult { params, classes, map50, map, tp, fp, fn_, precision, recall, f1, confusion: Confusion { labels, categories, cells }, no_size, per_image, cell_images })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::fixtures;

    #[test]
    fn perfect_and_partial() {
        let mut review = fixtures::review_with_preds();
        let r = evaluate(&review, EvalParams { gt: 0, pred: 1, iou: 0.5, score: 0.0 }).unwrap();
        // fish: 2 GT, preds: one exact (0.9), one off (0.8, IoU < 0.5), one duplicate-ish FP (0.3).
        let fish = r.classes.iter().find(|c| c.name == "fish").unwrap();
        assert_eq!((fish.gt, fish.tp, fish.fp, fish.fn_), (2, 1, 2, 1));
        // AP50 for fish: first det TP -> precision 1 at recall 0.5, then nothing more found.
        assert!((fish.ap50 - 0.50495).abs() < 1e-3, "{}", fish.ap50);
        let coral = r.classes.iter().find(|c| c.name == "coral").unwrap();
        assert_eq!((coral.tp, coral.fp, coral.fn_), (1, 0, 0));
        assert!((coral.ap50 - 1.0).abs() < 1e-9);
        // Confusion: fish row has 1 fish hit and 1 missed (background column).
        let f = r.confusion.labels.iter().position(|l| l == "fish").unwrap();
        let bgi = r.confusion.labels.len() - 1;
        assert_eq!(r.confusion.cells[f][f], 1);
        assert_eq!(r.confusion.cells[f][bgi], 1);
        assert_eq!(r.confusion.cells[bgi][f], 2);
        // A score threshold drops the low-scoring false positive.
        let r2 = evaluate(&review, EvalParams { gt: 0, pred: 1, iou: 0.5, score: 0.5 }).unwrap();
        assert_eq!(r2.fp, 1);
        assert_eq!(r2.per_image.iter().map(|e| e.1).sum::<u32>(), 1);
        review.sets[1].anns.clear();
        review.reindex();
        assert_eq!(evaluate(&review, EvalParams { gt: 0, pred: 1, iou: 0.5, score: 0.0 }).unwrap().tp, 0);
    }

    #[test]
    fn ap_matches_coco_shape() {
        // 3 gt; dets: TP(0.9), FP(0.8), TP(0.7) -> pr after monotone: [1, 0.667, 0.667], rc [1/3, 1/3, 2/3].
        let ap = average_precision(vec![(0.9, true), (0.8, false), (0.7, true)], 3, None);
        // Recall thresholds 0..=0.33 -> 1.0 (34 points), 0.34..=0.66 -> 0.667 (33 points), rest 0.
        let expect = (34.0 * 1.0 + 33.0 * (2.0 / 3.0)) / 101.0;
        assert!((ap - expect).abs() < 1e-6, "{ap} vs {expect}");
        assert_eq!(average_precision(vec![], 0, None), -1.0);
    }
}
