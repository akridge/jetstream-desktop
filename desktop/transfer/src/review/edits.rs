//! Corrections as operations. Applying one returns its inverse, so undo is applying the
//! inverse and redo is applying the operation again. Operations name images by key and
//! annotations by (set, id), so the log replays onto a review opened again from its sources.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use super::{Ann, ImageState, Review, Status, Units};

/// An annotation as it was (for undoing changes to it).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    pub id: i64,
    pub category: u32,
    pub bbox: Option<[f32; 4]>,
    pub poly: Option<Vec<Vec<f32>>>,
    pub seg_raw: Option<String>,
    pub deleted: bool,
    pub edited: bool,
}

impl Snapshot {
    fn of(a: &Ann) -> Self {
        Self {
            id: a.id,
            category: a.category,
            bbox: a.bbox,
            poly: a.poly.as_ref().map(|p| p.as_ref().clone()),
            seg_raw: a.more.as_ref().and_then(|m| m.seg_raw.as_deref()).map(str::to_string),
            deleted: a.deleted,
            edited: a.edited,
        }
    }

    fn restore(&self, a: &mut Ann) {
        a.category = self.category;
        a.bbox = self.bbox;
        a.poly = self.poly.clone().map(Box::new);
        let seg = self.seg_raw.clone().map(String::into_boxed_str);
        if seg.is_some() || a.more.is_some() {
            a.more_mut().seg_raw = seg;
        }
        a.deleted = self.deleted;
        a.edited = self.edited;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// A new annotation (`id` is filled in when applied, so replays reuse it).
    AddAnn {
        set: usize,
        image: String,
        #[serde(default)]
        id: Option<i64>,
        category: u32,
        #[serde(default)]
        bbox: Option<[f32; 4]>,
        #[serde(default)]
        poly: Option<Vec<Vec<f32>>>,
        #[serde(default)]
        score: Option<f32>,
    },
    DeleteAnns { set: usize, ids: Vec<i64> },
    /// New box and/or outline (an outline replaces a mask it came from).
    SetGeometry {
        set: usize,
        id: i64,
        #[serde(default)]
        bbox: Option<[f32; 4]>,
        #[serde(default)]
        poly: Option<Vec<Vec<f32>>>,
    },
    SetCategory { set: usize, ids: Vec<i64>, category: u32 },
    /// Put annotations back as they were.
    Restore { set: usize, snapshots: Vec<Snapshot> },
    /// Copy a prediction into another set (ground truth), without its score.
    AcceptPred {
        from: usize,
        id: i64,
        to: usize,
        #[serde(default)]
        new_id: Option<i64>,
    },
    AddCategory { name: String },
    RenameCategory { category: u32, name: String },
    /// Every annotation of `from` becomes `into`, in every set.
    MergeCategory { from: u32, into: u32 },
    SetState {
        images: Vec<String>,
        #[serde(default)]
        status: Option<Status>,
        #[serde(default)]
        add_tags: Vec<String>,
        #[serde(default)]
        remove_tags: Vec<String>,
        /// Some(None) clears the note (`"note": null`); leaving it out keeps it.
        #[serde(default, deserialize_with = "some_or_null", skip_serializing_if = "Option::is_none")]
        note: Option<Option<String>>,
    },
    SetStates { states: Vec<(String, ImageState)> },
    Batch { ops: Vec<Op> },
    Noop,
}

/// A present field (even null) is `Some`; a missing one is `None` via `default`.
fn some_or_null<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

impl Op {
    /// A few words for the edit log.
    pub fn describe(&self, review: &Review) -> String {
        let cat = |c: &u32| review.categories.get(*c as usize).map(|c| c.name.clone()).unwrap_or_default();
        let set = |s: &usize| review.sets.get(*s).map(|s| s.name.clone()).unwrap_or_default();
        match self {
            Op::AddAnn { set: s, image, category, poly, .. } => format!("Added a {} {} to {} ({})", cat(category), if poly.is_some() { "outline" } else { "box" }, super::basename(image), set(s)),
            Op::DeleteAnns { set: s, ids } => format!("Deleted {} {} ({})", ids.len(), if ids.len() == 1 { "label" } else { "labels" }, set(s)),
            Op::SetGeometry { set: s, id, poly, .. } => format!("Changed the {} of label {id} ({})", if poly.is_some() { "outline" } else { "box" }, set(s)),
            Op::SetCategory { set: s, ids, category } => format!("Set {} {} to {} ({})", ids.len(), if ids.len() == 1 { "label" } else { "labels" }, cat(category), set(s)),
            Op::Restore { set: s, snapshots } => format!("Restored {} {} ({})", snapshots.len(), if snapshots.len() == 1 { "label" } else { "labels" }, set(s)),
            Op::AcceptPred { from, to, .. } => format!("Accepted a prediction from {} into {}", set(from), set(to)),
            Op::AddCategory { name } => format!("Added the class {name}"),
            Op::RenameCategory { category, name } => format!("Renamed {} to {name}", cat(category)),
            Op::MergeCategory { from, into } => format!("Merged {} into {}", cat(from), cat(into)),
            Op::SetState { images, status, add_tags, remove_tags, note } => {
                let what = match (status, add_tags.is_empty(), remove_tags.is_empty(), note) {
                    (Some(s), ..) => format!("Marked {:?}", s).to_lowercase().replace("marked ", "Marked "),
                    (None, false, _, _) => format!("Tagged {}", add_tags.join(", ")),
                    (None, true, false, _) => format!("Untagged {}", remove_tags.join(", ")),
                    (None, true, true, Some(_)) => "Changed the note".into(),
                    _ => "Changed".into(),
                };
                format!("{what}: {} {}", images.len(), if images.len() == 1 { "image" } else { "images" })
            }
            Op::SetStates { states } => format!("Restored the state of {} images", states.len()),
            Op::Batch { ops } => ops.first().map(|o| o.describe(review)).unwrap_or_default() + if ops.len() > 1 { " (and more)" } else { "" },
            Op::Noop => String::new(),
        }
    }
}

fn set_mut(review: &mut Review, set: usize) -> Result<&mut super::LabelSet> {
    review.sets.get_mut(set).context("No such label set")
}

fn check_category(review: &Review, c: u32) -> Result<()> {
    if (c as usize) < review.categories.len() {
        Ok(())
    } else {
        bail!("No such class")
    }
}

/// Apply an operation; returns its inverse.
pub fn apply(review: &mut Review, op: &Op) -> Result<Op> {
    review.eval = None;
    Ok(match op {
        Op::AddAnn { set, image, id, category, bbox, poly, score } => {
            check_category(review, *category)?;
            let index = review.image_index(image).with_context(|| format!("No image {image}"))?;
            let img = review.images[index as usize].clone();
            let s = set_mut(review, *set)?;
            let id = id.unwrap_or_else(|| s.next_ann_id());
            if let Some(existing) = s.ann_mut(id) {
                // Redo of an add: bring it back.
                existing.deleted = false;
                existing.category = *category;
                existing.bbox = *bbox;
                existing.poly = poly.clone().map(Box::new);
                existing.edited = true;
            } else {
                let rec = s.record_for(index, &img);
                let mut ann = Ann::new(id, rec, *category);
                ann.bbox = *bbox;
                ann.poly = poly.clone().map(Box::new);
                if let Some(sc) = score {
                    ann.score = *sc;
                }
                ann.edited = true;
                let pos = s.anns.len() as u32;
                s.anns.push(ann);
                s.by_id.insert(id, pos);
                if let Some(list) = s.by_image.get_mut(index as usize) {
                    list.push(pos);
                }
            }
            Op::DeleteAnns { set: *set, ids: vec![id] }
        }
        Op::DeleteAnns { set, ids } => {
            let s = set_mut(review, *set)?;
            let mut snaps = Vec::new();
            for id in ids {
                let a = s.ann_mut(*id).with_context(|| format!("No label {id}"))?;
                snaps.push(Snapshot::of(a));
                a.deleted = true;
            }
            Op::Restore { set: *set, snapshots: snaps }
        }
        Op::SetGeometry { set, id, bbox, poly } => {
            let s = set_mut(review, *set)?;
            let a = s.ann_mut(*id).with_context(|| format!("No label {id}"))?;
            let snap = Snapshot::of(a);
            if poly.is_some() {
                a.poly = poly.clone().map(Box::new);
                if let Some(m) = a.more.as_mut() {
                    m.seg_raw = None;
                }
                // The box follows the outline unless one was given.
                a.bbox = bbox.or_else(|| a.bbox.and(Ann { bbox: None, ..a.clone() }.bounds()));
            } else if bbox.is_some() {
                a.bbox = *bbox;
            }
            a.edited = true;
            Op::Restore { set: *set, snapshots: vec![snap] }
        }
        Op::SetCategory { set, ids, category } => {
            check_category(review, *category)?;
            let s = set_mut(review, *set)?;
            let mut snaps = Vec::new();
            for id in ids {
                let a = s.ann_mut(*id).with_context(|| format!("No label {id}"))?;
                snaps.push(Snapshot::of(a));
                a.category = *category;
                a.edited = true;
            }
            Op::Restore { set: *set, snapshots: snaps }
        }
        Op::Restore { set, snapshots } => {
            let s = set_mut(review, *set)?;
            let mut before = Vec::new();
            for snap in snapshots {
                let a = s.ann_mut(snap.id).with_context(|| format!("No label {}", snap.id))?;
                before.push(Snapshot::of(a));
                snap.restore(a);
            }
            Op::Restore { set: *set, snapshots: before }
        }
        Op::AcceptPred { from, id, to, new_id } => {
            let src = review.sets.get(*from).context("No such label set")?;
            let dst = review.sets.get(*to).context("No such label set")?;
            let a = src.ann(*id).context("No such prediction")?.clone();
            let image = src.image_of(&a);
            let img = &review.images[image as usize];
            let size = img.size();
            let convert = |v: f32, axis: usize| -> Option<f32> {
                match (src.units, dst.units) {
                    (x, y) if x == y => Some(v),
                    (Units::Normalized, Units::Pixels) => size.map(|(w, h)| v * (if axis == 0 { w } else { h }) as f32),
                    (Units::Pixels, Units::Normalized) => size.map(|(w, h)| v / (if axis == 0 { w } else { h }) as f32),
                    _ => None,
                }
            };
            let bbox = match a.bbox {
                Some(b) => Some([convert(b[0], 0), convert(b[1], 1), convert(b[2], 0), convert(b[3], 1)].into_iter().collect::<Option<Vec<f32>>>().map(|v| [v[0], v[1], v[2], v[3]]).context("The image's size isn't known yet, so the prediction can't be copied: open it in the viewer first")?),
                None => None,
            };
            let poly = match &a.poly {
                Some(rings) => Some(
                    rings
                        .iter()
                        .map(|r| r.chunks_exact(2).flat_map(|p| [convert(p[0], 0), convert(p[1], 1)]).collect::<Option<Vec<f32>>>())
                        .collect::<Option<Vec<Vec<f32>>>>()
                        .context("The image's size isn't known yet")?,
                ),
                None => None,
            };
            let new_id = new_id.unwrap_or_else(|| dst.next_ann_id());
            let key = img.key.clone();
            apply(review, &Op::AddAnn { set: *to, image: key, id: Some(new_id), category: a.category, bbox, poly, score: None })?
        }
        Op::AddCategory { name } => {
            // Adding a class that exists is a no-op (a redo after undo, which leaves it in place).
            if name.trim().is_empty() {
                bail!("A class needs a name");
            }
            review.category(name, None);
            Op::Noop
        }
        Op::RenameCategory { category, name } => {
            check_category(review, *category)?;
            let name = name.trim();
            if name.is_empty() {
                bail!("A class needs a name");
            }
            if review.categories.iter().enumerate().any(|(i, c)| i as u32 != *category && c.name.eq_ignore_ascii_case(name)) {
                bail!("There's already a class named {name}: merge them instead");
            }
            let old = std::mem::replace(&mut review.categories[*category as usize].name, name.to_string());
            Op::RenameCategory { category: *category, name: old }
        }
        Op::MergeCategory { from, into } => {
            check_category(review, *from)?;
            check_category(review, *into)?;
            let mut inverse = Vec::new();
            for si in 0..review.sets.len() {
                let ids: Vec<i64> = review.sets[si].live().filter(|a| a.category == *from).map(|a| a.id).collect();
                if !ids.is_empty() {
                    inverse.push(apply(review, &Op::SetCategory { set: si, ids, category: *into })?);
                }
            }
            Op::Batch { ops: inverse }
        }
        Op::SetState { images, status, add_tags, remove_tags, note } => {
            let mut before = Vec::new();
            for key in images {
                let i = review.image_index(key).with_context(|| format!("No image {key}"))? as usize;
                let state = &mut review.states[i];
                before.push((key.clone(), state.clone()));
                if let Some(s) = status {
                    state.status = *s;
                }
                for t in add_tags {
                    let t = t.trim();
                    if !t.is_empty() && !state.tags.iter().any(|x| x == t) {
                        state.tags.push(t.to_string());
                    }
                }
                state.tags.retain(|t| !remove_tags.contains(t));
                if let Some(n) = note {
                    state.note = n.clone().filter(|n| !n.trim().is_empty());
                }
            }
            Op::SetStates { states: before }
        }
        Op::SetStates { states } => {
            let mut before = Vec::new();
            for (key, state) in states {
                let i = review.image_index(key).with_context(|| format!("No image {key}"))? as usize;
                before.push((key.clone(), std::mem::replace(&mut review.states[i], state.clone())));
            }
            Op::SetStates { states: before }
        }
        Op::Batch { ops } => {
            let mut inverse = Vec::new();
            for o in ops {
                inverse.push(apply(review, o)?);
            }
            inverse.reverse();
            Op::Batch { ops: inverse }
        }
        Op::Noop => Op::Noop,
    })
}

/// The operation as it should be logged: with ids picked when it was applied, so replaying it
/// gives the same annotations.
pub fn pinned(op: &Op, inverse: &Op) -> Op {
    match (op, inverse) {
        (Op::AddAnn { set, image, id: None, category, bbox, poly, score }, Op::DeleteAnns { ids, .. }) => Op::AddAnn { set: *set, image: image.clone(), id: ids.first().copied(), category: *category, bbox: *bbox, poly: poly.clone(), score: *score },
        (Op::AcceptPred { from, id, to, new_id: None }, Op::DeleteAnns { ids, .. }) => Op::AcceptPred { from: *from, id: *id, to: *to, new_id: ids.first().copied() },
        (Op::Batch { ops }, Op::Batch { ops: inv }) => {
            let mut inv = inv.clone();
            inv.reverse();
            Op::Batch { ops: ops.iter().zip(inv.iter()).map(|(o, i)| pinned(o, i)).collect() }
        }
        _ => op.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::fixtures;

    #[test]
    fn edits_undo_and_replay() {
        let mut review = fixtures::review_with_preds();
        let before: Vec<Ann> = review.sets[0].anns.clone();
        let key = review.images[0].key.clone();
        let fish = review.categories.iter().position(|c| c.name == "fish").unwrap() as u32;
        let coral = review.categories.iter().position(|c| c.name == "coral").unwrap() as u32;

        let add = Op::AddAnn { set: 0, image: key.clone(), id: None, category: fish, bbox: Some([1.0, 2.0, 3.0, 4.0]), poly: None, score: None };
        let inv_add = apply(&mut review, &add).unwrap();
        let pinned_add = pinned(&add, &inv_add);
        let Op::AddAnn { id: Some(new_id), .. } = pinned_add else { panic!() };
        assert_eq!(review.sets[0].on_image(0).count(), 3);

        let first = review.sets[0].anns[0].id;
        let inv_geom = apply(&mut review, &Op::SetGeometry { set: 0, id: first, bbox: Some([0.0, 0.0, 5.0, 5.0]), poly: None }).unwrap();
        let inv_cat = apply(&mut review, &Op::SetCategory { set: 0, ids: vec![first], category: coral }).unwrap();
        assert_eq!(review.sets[0].ann(first).unwrap().category, coral);
        let inv_del = apply(&mut review, &Op::DeleteAnns { set: 0, ids: vec![new_id] }).unwrap();
        assert_eq!(review.sets[0].on_image(0).count(), 2);

        // Undo everything, newest first.
        for inv in [inv_del, inv_cat, inv_geom, inv_add] {
            apply(&mut review, &inv).unwrap();
        }
        let live: Vec<&Ann> = review.sets[0].live().collect();
        assert_eq!(live.len(), before.len());
        assert_eq!(review.sets[0].ann(first).unwrap().bbox, before[0].bbox);
        assert_eq!(review.sets[0].ann(first).unwrap().category, before[0].category);

        // Redo the pinned add: same id.
        apply(&mut review, &pinned_add).unwrap();
        assert!(!review.sets[0].ann(new_id).unwrap().deleted);
    }

    #[test]
    fn accept_merge_rename_state() {
        let mut review = fixtures::review_with_preds();
        let pred = review.sets[1].anns[0].id;
        let inv = apply(&mut review, &Op::AcceptPred { from: 1, id: pred, to: 0, new_id: None }).unwrap();
        let Op::DeleteAnns { ids, .. } = &inv else { panic!() };
        let copied = review.sets[0].ann(ids[0]).unwrap();
        assert_eq!(copied.bbox, review.sets[1].ann(pred).unwrap().bbox);
        assert!(copied.score().is_none());

        let fish = review.categories.iter().position(|c| c.name == "fish").unwrap() as u32;
        let coral = review.categories.iter().position(|c| c.name == "coral").unwrap() as u32;
        let inv_merge = apply(&mut review, &Op::MergeCategory { from: coral, into: fish }).unwrap();
        assert!(review.sets.iter().all(|s| s.live().all(|a| a.category != coral)));
        apply(&mut review, &inv_merge).unwrap();
        assert!(review.sets[0].live().any(|a| a.category == coral));

        assert!(apply(&mut review, &Op::RenameCategory { category: fish, name: "Coral".into() }).is_err());
        let inv_rename = apply(&mut review, &Op::RenameCategory { category: fish, name: "Reef fish".into() }).unwrap();
        assert_eq!(review.categories[fish as usize].name, "Reef fish");
        apply(&mut review, &inv_rename).unwrap();
        assert_eq!(review.categories[fish as usize].name, "fish");

        let key = review.images[1].key.clone();
        let inv_state = apply(&mut review, &Op::SetState { images: vec![key.clone()], status: Some(Status::Flagged), add_tags: vec!["blurry".into()], remove_tags: vec![], note: Some(Some("check".into())) }).unwrap();
        assert_eq!(review.states[1].status, Status::Flagged);
        assert_eq!(review.states[1].tags, vec!["blurry"]);
        apply(&mut review, &inv_state).unwrap();
        assert_eq!(review.states[1], ImageState::default());

        let json = serde_json::to_string(&Op::SetState { images: vec![key], status: None, add_tags: vec![], remove_tags: vec![], note: Some(None) }).unwrap();
        let back: Op = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, Op::SetState { note: Some(None), .. }));
    }

    #[test]
    fn outline_replaces_mask() {
        let mut review = fixtures::review_with_preds();
        let id = review.sets[0].anns[0].id;
        review.sets[0].ann_mut(id).unwrap().more_mut().seg_raw = Some("{\"counts\":\"x\",\"size\":[100,100]}".into());
        let inv = apply(&mut review, &Op::SetGeometry { set: 0, id, bbox: None, poly: Some(vec![vec![0.0, 0.0, 10.0, 0.0, 10.0, 10.0]]) }).unwrap();
        let a = review.sets[0].ann(id).unwrap();
        assert!(a.more.as_ref().unwrap().seg_raw.is_none());
        assert_eq!(a.bbox, Some([0.0, 0.0, 10.0, 10.0]));
        apply(&mut review, &inv).unwrap();
        assert!(review.sets[0].ann(id).unwrap().more.as_ref().unwrap().seg_raw.is_some());
    }
}
