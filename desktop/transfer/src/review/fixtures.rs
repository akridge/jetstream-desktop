//! Small reviews for the tests.

use super::*;

pub(crate) fn obj(path: &str) -> Obj {
    Obj { bucket: "b".into(), path: path.into(), size: 1000, verified: true, ..Default::default() }
}

fn ann(id: i64, rec: u32, category: u32, bbox: [f32; 4], score: Option<f32>) -> Ann {
    let mut a = Ann::new(id, rec, category);
    a.bbox = Some(bbox);
    if let Some(s) = score {
        a.score = s;
    }
    a
}

fn records(set: &mut LabelSet, names: &[&str]) {
    for (i, name) in names.iter().enumerate() {
        set.records.push(Record {
            id: Id::Int(i as i64 + 1),
            file_name: name.to_string(),
            width: Some(100),
            height: Some(100),
            video_id: None,
            frame_index: None,
            extra: None,
            image: i as u32,
            added: false,
        });
    }
}

/// Two 100×100 images (a.jpg, b.jpg) with ground truth (set 0) and predictions (set 1).
///
/// - Ground truth: a: fish [10,10,20,20], coral [50,50,30,30]; b: fish [0,0,10,10].
/// - Predictions: a: fish [10,10,20,20] 0.9, fish [60,60,10,10] 0.3, coral [50,50,30,30] 0.95;
///   b: fish [5,5,10,10] 0.8 (IoU 1/7 with the ground truth).
pub(crate) fn review_with_preds() -> Review {
    let mut review = Review::default();
    let names = ["a.jpg", "b.jpg"];
    for name in names {
        review.images.push(Image {
            key: name.into(),
            name: name.into(),
            object: Some(obj(name)),
            width: Some(100),
            height: Some(100),
            group: Some("site_1".into()),
            ..Default::default()
        });
    }
    let fish = review.category("fish", Some("animal"));
    let coral = review.category("coral", None);
    let cats = |set: &mut LabelSet| {
        for (id, shared) in [(1, fish), (2, coral)] {
            set.categories.push(SetCategory { id: Id::Int(id), shared, extra: None });
            set.cat_by_id.insert(Id::Int(id), shared);
        }
    };

    let mut gt = LabelSet::new("gt", Role::GroundTruth, Format::Coco, "gt.json");
    cats(&mut gt);
    records(&mut gt, &names);
    gt.anns = vec![ann(1, 0, fish, [10.0, 10.0, 20.0, 20.0], None), ann(2, 0, coral, [50.0, 50.0, 30.0, 30.0], None), ann(3, 1, fish, [0.0, 0.0, 10.0, 10.0], None)];

    let mut pred = LabelSet::new("model", Role::Predictions, Format::CocoResults, "results.json");
    cats(&mut pred);
    records(&mut pred, &names);
    pred.anns = vec![
        ann(1, 0, fish, [10.0, 10.0, 20.0, 20.0], Some(0.9)),
        ann(2, 0, fish, [60.0, 60.0, 10.0, 10.0], Some(0.3)),
        ann(3, 0, coral, [50.0, 50.0, 30.0, 30.0], Some(0.95)),
        ann(4, 1, fish, [5.0, 5.0, 10.0, 10.0], Some(0.8)),
    ];
    review.sets = vec![gt, pred];
    review.reindex();
    review
}
