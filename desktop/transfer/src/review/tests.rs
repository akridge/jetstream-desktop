//! End to end: label files read, joined to a bucket listing, checked, browsed, corrected and
//! written back.

use std::collections::HashMap;

use serde_json::{json, Value};

use super::coco::{self, WriteOptions};
use super::fixtures::obj;
use super::issues::{self, IssueKind};
use super::query::{self, LabelsFilter, Query, Sort};
use super::*;

const KWCOCO: &str = r#"{
  "info": {"description": "reef survey"},
  "videos": [{"id": 1, "name": "clip.mp4", "fps": 10}],
  "categories": [{"id": 1, "name": "fish", "supercategory": "animal"}, {"id": 2, "name": "coral"}],
  "images": [
    {"id": 1, "file_name": "survey/a.jpg", "width": 100, "height": 50, "lat": 21.3, "lon": -157.8, "site": "S1", "camera": "gopro"},
    {"id": 2, "file_name": "survey/b.jpg", "width": 100, "height": 50},
    {"id": 3, "file_name": "clip_000005.jpg", "video_id": 1, "frame_index": 5, "width": 64, "height": 48},
    {"id": 4, "file_name": "gone.jpg", "width": 10, "height": 10}
  ],
  "annotations": [
    {"id": 10, "image_id": 1, "category_id": 1, "bbox": [10, 10, 20, 10], "segmentation": [[10, 10, 30, 10, 30, 20]], "area": 100, "custom": "keep"},
    {"id": 11, "image_id": 1, "category_id": 2, "bbox": [0, 0, 5, 5], "segmentation": {"counts": "abc", "size": [50, 100]}},
    {"id": 12, "image_id": 2, "category_id": 1, "bbox": [90, 40, 20, 20]},
    {"id": 13, "image_id": 3, "category_id": 1, "bbox": [1, 1, 2, 2], "track_id": 7},
    {"id": 14, "image_id": 9, "category_id": 1, "bbox": [1, 1, 2, 2]},
    {"id": 15, "image_id": 2, "category_id": 3, "bbox": [1, 1, 0, 2]}
  ]
}"#;

const RESULTS: &str = r#"[
  {"image_id": 1, "category_id": 1, "bbox": [10, 10, 20, 10], "score": 0.9},
  {"image_id": 2, "category_id": 2, "bbox": [50, 20, 10, 10], "score": 0.4}
]"#;

fn open() -> Review {
    let mut review = Review::default();
    let gt = coco::read(KWCOCO.as_bytes(), "gt", Role::GroundTruth, "gs://b/labels/survey.kwcoco.json", &mut review).unwrap();
    let preds = coco::read_results(RESULTS.as_bytes(), "model", "results.json", Some(&gt), &mut review).unwrap();
    let mut sets = vec![gt, preds];
    let objects = vec![obj("survey/a.jpg"), obj("survey/b.jpg"), obj("survey/c.jpg"), obj("videos/clip.mp4")];
    let (images, report) = join::join(objects, &HashMap::new(), &mut sets, &JoinOptions::default());
    review.images = images;
    review.sets = sets;
    review.join = report;
    review.reindex();
    review
}

fn key_of(review: &Review, key: &str) -> u32 {
    review.image_index(key).unwrap_or_else(|| panic!("no {key} in {:?}", review.images.iter().map(|i| &i.key).collect::<Vec<_>>()))
}

#[test]
fn kwcoco_reads_and_joins() {
    let review = open();
    let gt = &review.sets[0];
    assert_eq!(gt.format, Format::Kwcoco);
    assert_eq!(gt.videos, vec![(Id::Int(1), "clip.mp4".to_string(), Some(10.0))]);
    assert!(gt.warnings.iter().any(|w| w.contains("1 annotations point at images")), "{:?}", gt.warnings);
    assert!(gt.warnings.iter().any(|w| w.contains("Category ids not in the file")), "{:?}", gt.warnings);
    assert_eq!(gt.anns.len(), 5);
    let a = key_of(&review, "survey/a.jpg");
    let img = &review.images[a as usize];
    assert_eq!((img.width, img.height, img.location(), img.site_field.as_deref()), (Some(100), Some(50), Some((21.3, -157.8)), Some("S1")));
    // The outline is read; the mask is kept as given.
    let fish = gt.ann(10).unwrap();
    assert_eq!(fish.poly.as_ref().unwrap()[0].len(), 6);
    let mask = gt.ann(11).unwrap();
    assert!(mask.poly.is_none() && mask.more.as_ref().unwrap().seg_raw.is_some());
    assert_eq!(gt.ann(13).unwrap().track(), Some("7"));
    // A labelled frame of the video in the bucket.
    let frame = &review.images[gt.records[2].image as usize];
    assert_eq!((frame.kind, frame.frame, frame.key.as_str()), (ImageKind::Frame, Some(5), "videos/clip.mp4#5"));
    // A record whose image isn't there.
    let gone = &review.images[gt.records[3].image as usize];
    assert!(gone.missing());
    // Predictions share the ground truth's records.
    assert_eq!(review.sets[1].on_image(a).count(), 1);
    assert_eq!(review.sets[1].ann(1).unwrap().score(), Some(0.9));
}

#[test]
fn checks_browse_and_numbers() {
    let review = open();
    let found = issues::compute(&review, 4.0);
    let kinds: Vec<IssueKind> = found.rows.iter().map(|r| r.kind).collect();
    for k in [IssueKind::Missing, IssueKind::UnknownCategory, IssueKind::Degenerate, IssueKind::OutOfBounds, IssueKind::Unlabeled, IssueKind::TinyBox, IssueKind::RareClass] {
        assert!(kinds.contains(&k), "{k:?} not in {kinds:?}");
    }
    let b = key_of(&review, "survey/b.jpg");
    let on_b: Vec<IssueKind> = issues::for_image(&review, &found, b).into_iter().map(|i| i.kind).collect();
    assert!(on_b.contains(&IssueKind::OutOfBounds) && on_b.contains(&IssueKind::Degenerate), "{on_b:?}");

    // Browse: frames are hidden in the grid (their video stands for them).
    let all = query::select(&review, Some(&found), &Query::default());
    let keys: Vec<&str> = all.iter().map(|&i| review.images[i as usize].key.as_str()).collect();
    assert!(keys.contains(&"videos/clip.mp4") && !keys.iter().any(|k| k.contains('#')), "{keys:?}");
    let q = Query { labels: LabelsFilter::Unlabeled, ..Default::default() };
    let unlabeled: Vec<&str> = query::select(&review, Some(&found), &q).iter().map(|&i| review.images[i as usize].key.as_str()).collect();
    assert_eq!(unlabeled, vec!["survey/c.jpg"]);
    let q = Query { issue: Some(IssueKind::OutOfBounds), ..Default::default() };
    assert_eq!(query::select(&review, Some(&found), &q), vec![b]);
    let coral = review.categories.iter().position(|c| c.name == "coral").unwrap() as u32;
    let q = Query { categories: vec![coral], sets: vec![0], ..Default::default() };
    assert_eq!(query::select(&review, Some(&found), &q), vec![key_of(&review, "survey/a.jpg")]);
    let q = Query { search: "B.JPG".into(), sort: Sort::LabelsDesc, ..Default::default() };
    let page = query::page(&review, Some(&found), &q, 0, 50);
    assert_eq!(page.total, 1);
    let item = &page.items[0];
    assert_eq!((item.sets[0].total, item.sets[1].total), (2, 1));
    assert!(item.entry.is_some());
    let frames = query::frames_of(&review, Some(&found), key_of(&review, "videos/clip.mp4"), &Query::default());
    assert_eq!(frames.len(), 1);

    let o = stats::overview(&review);
    // a, b, c and the record whose image is gone.
    assert_eq!((o.stills, o.videos, o.frames, o.missing), (4, 1, 1, 1));
    let cats = stats::categories(&review);
    let fish = cats.iter().find(|c| c.name == "fish").unwrap();
    assert_eq!(fish.counts[0], 3);
    let s = stats::set_stats(&review, 0);
    assert!(s.per_image.iter().map(|b| b.count).sum::<usize>() > 0);
}

#[test]
fn written_back_with_everything_kept() {
    let mut review = open();
    // Move the masked coral's box: its mask stays.
    edits::apply(&mut review, &edits::Op::SetGeometry { set: 0, id: 11, bbox: Some([1.0, 1.0, 5.0, 5.0]), poly: None }).unwrap();
    // Redraw the fish outline: area follows it.
    edits::apply(&mut review, &edits::Op::SetGeometry { set: 0, id: 10, bbox: None, poly: Some(vec![vec![0.0, 0.0, 10.0, 0.0, 10.0, 10.0, 0.0, 10.0]]) }).unwrap();
    let out = coco::write(&review, 0, Format::Kwcoco, &WriteOptions::default()).unwrap();
    assert_eq!(out["info"], json!({"description": "reef survey"}));
    assert_eq!(out["videos"][0]["name"], "clip.mp4");
    let anns = out["annotations"].as_array().unwrap();
    let by_id = |id: i64| anns.iter().find(|a| a["id"] == json!(id)).unwrap();
    assert_eq!(by_id(10)["custom"], "keep");
    assert_eq!(by_id(10)["area"], json!(100.0));
    assert_eq!(by_id(10)["segmentation"]["exterior"].as_array().unwrap().len(), 4);
    assert_eq!(by_id(10)["bbox"], json!([0.0, 0.0, 10.0, 10.0]));
    assert_eq!(by_id(11)["segmentation"], json!({"counts": "abc", "size": [50, 100]}));
    assert_eq!(by_id(13)["track_id"], json!(7));
    let images = out["images"].as_array().unwrap();
    let a = images.iter().find(|i| i["id"] == json!(1)).unwrap();
    assert_eq!((a["camera"].clone(), a["site"].clone()), (json!("gopro"), json!("S1")));
    let frame = images.iter().find(|i| i["id"] == json!(3)).unwrap();
    assert_eq!((frame["video_id"].clone(), frame["frame_index"].clone()), (json!(1), json!(5)));
    assert!(out["categories"].as_array().unwrap().iter().any(|c| c["supercategory"] == "animal"));

    // Read back: the same labels.
    let mut again = Review::default();
    let back = coco::read(out.to_string().as_bytes(), "v1", Role::GroundTruth, "v1.kwcoco.json", &mut again).unwrap();
    assert_eq!(back.anns.len(), review.sets[0].live().count());

    // Plain COCO writes polygons as flat lists; results are a bare list with scores.
    let plain = coco::write(&review, 0, Format::Coco, &WriteOptions::default()).unwrap();
    let plain_fish = plain["annotations"].as_array().unwrap().iter().find(|a| a["id"] == json!(10)).unwrap().clone();
    assert_eq!(plain_fish["segmentation"], json!([[0.0, 0.0, 10.0, 0.0, 10.0, 10.0, 0.0, 10.0]]));
    assert_eq!(plain_fish["iscrowd"], json!(0));
    let results = coco::write(&review, 1, Format::CocoResults, &WriteOptions { drop_excluded: true, min_score: Some(0.5) }).unwrap();
    assert_eq!(results.as_array().unwrap().len(), 1);
    assert_eq!(results[0]["score"], json!(0.9));
}

#[test]
fn yolo_reads_writes_and_converts() {
    let yaml = yolo::parse_data_yaml("path: ../ds\ntrain: images/train\nnames:\n  0: fish\n  1: 'coral: hard'\n");
    assert_eq!(yaml.names, vec![(0, "fish".to_string()), (1, "coral: hard".to_string())]);
    let inline = yolo::parse_data_yaml("nc: 2\nnames: ['a', b]\n");
    assert_eq!(inline.names, vec![(0, "a".to_string()), (1, "b".to_string())]);

    let files = vec![
        ("labels/train/a.txt".to_string(), "0 0.5 0.5 0.2 0.4\n1 0.1 0.1 0.05 0.05\n".to_string()),
        ("labels/train/b.txt".to_string(), String::new()),
        ("labels/train/c.txt".to_string(), "0 0.1 0.1 0.3 0.1 0.3 0.3\n".to_string()),
    ];
    let mut review = Review::default();
    let set = yolo::read(files, Some(&yaml), None, "yolo", Role::GroundTruth, "/data/ds/labels", "/data/ds/labels", &mut review).unwrap();
    assert_eq!(set.units, Units::Normalized);
    assert_eq!(set.yolo.as_ref().unwrap().task, Some(YoloTask::Segment), "a 7-value line means outlines");
    let mut sets = vec![set];
    let objects = vec![obj("ds/images/train/a.jpg"), obj("ds/images/train/b.jpg"), obj("ds/images/train/c.jpg")];
    let (images, _) = join::join(objects, &HashMap::new(), &mut sets, &JoinOptions::default());
    review.images = images;
    review.sets = sets;
    review.reindex();
    let a = key_of(&review, "ds/images/train/a.jpg");
    let b = key_of(&review, "ds/images/train/b.jpg");
    assert_eq!(review.sets[0].on_image(a).count(), 2);
    // An empty label file: listed, no objects (a negative), not unlabeled.
    assert!(review.sets[0].rec_by_image.contains_key(&b));
    assert_eq!(review.sets[0].on_image(b).count(), 0);

    // To COCO: pixel boxes need the image size.
    review.images[a as usize].probe = Some(Probe { width: 200, height: 100, orientation: 1, lat: None, lon: None });
    let out = coco::write(&review, 0, Format::Coco, &WriteOptions::default()).unwrap();
    let first = &out["annotations"][0];
    assert_eq!(first["bbox"], json!([80.0, 30.0, 40.0, 40.0]));
    let a_rec = out["images"].as_array().unwrap().iter().find(|i| i["file_name"] == "ds/images/train/a.jpg").unwrap();
    assert_eq!((a_rec["width"].clone(), a_rec["height"].clone()), (json!(200), json!(100)));

    // And back to YOLO text, unchanged.
    let w = yolo::write(&review, 0, YoloTask::Detect, &WriteOptions::default()).unwrap();
    let text: HashMap<&str, &str> = w.files.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    assert_eq!(text["labels/train/a.txt"], "0 0.5 0.5 0.2 0.4\n1 0.1 0.1 0.05 0.05\n");
    assert_eq!(text["labels/train/b.txt"], "");
    assert!(w.yaml.contains("1: 'coral: hard'"), "{}", w.yaml);
}

#[test]
fn sites_link_by_record_field() {
    let mut review = open();
    let table = sites::read_table(b"site,latitude,longitude,depth\nS1,21.3,-157.8,12\nS2,20.1,-156.0,30\n", "sites.csv").unwrap();
    let spec = sites::SitesSpec { path: "sites.csv".into(), ..Default::default() };
    let (list, warnings) = sites::sites_from(&table, &spec).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    review.sites = list;
    let (chosen, n) = sites::link(&mut review, &sites::SiteLink::Auto);
    assert_eq!((chosen, n), (sites::SiteLink::Field, 1));
    let a = key_of(&review, "survey/a.jpg");
    assert_eq!(review.sites[review.images[a as usize].site.unwrap() as usize].props, vec![("depth".to_string(), "12".to_string())]);
    let _: Value = serde_json::to_value(stats::overview(&review)).unwrap();
    let m = stats::map(&review);
    let s1 = m.sites.iter().find(|s| s.key == "S1").unwrap();
    assert_eq!((s1.images, s1.labels), (1, 2));
    assert_eq!(s1.top[0].1, 1);
    assert_eq!(m.points, vec![(21.3, -157.8, a)]);
    assert_eq!(m.unplaced, 4); // b, c, the video and the missing record
}

#[test]
fn predictions_that_name_their_images() {
    let cat = |review: &Review, set: &LabelSet, i: usize| review.categories[set.anns[i].category as usize].name.clone();
    // A flat list naming each image, no COCO file with it.
    let mut review = Review::default();
    let flat = br#"[
      {"file_name": "gs://b/survey/a.jpg", "bbox": [10, 10, 20, 10], "score": 0.9, "label": "fish"},
      {"file_name": "survey/b.jpg", "box": [50, 20, 60, 30], "confidence": 0.4, "class_name": "coral"},
      {"image": "c.jpg", "xmin": 1, "ymin": 2, "xmax": 11, "ymax": 12, "conf": 0.2, "class": "fish"}
    ]"#;
    let preds = coco::read_results(flat, "model", "preds.json", None, &mut review).unwrap();
    assert_eq!((preds.records.len(), preds.anns.len(), preds.units), (3, 3, Units::Pixels));
    assert_eq!(preds.anns[1].bbox, Some([50.0, 20.0, 10.0, 10.0]));
    assert_eq!(preds.anns[2].bbox, Some([1.0, 2.0, 10.0, 10.0]));
    assert_eq!((cat(&review, &preds, 0), cat(&review, &preds, 1), cat(&review, &preds, 2)), ("fish".into(), "coral".into(), "fish".into()));
    assert_eq!(preds.anns[0].score(), Some(0.9));
    let mut sets = vec![preds];
    let (images, report) = join::join(vec![obj("survey/a.jpg"), obj("survey/b.jpg"), obj("survey/c.jpg")], &HashMap::new(), &mut sets, &JoinOptions::default());
    assert_eq!(report.sets[0].missing, 0, "{:?}", report.sets[0]);
    assert_eq!(images[sets[0].records[2].image as usize].key, "survey/c.jpg");

    // Written back as they came: by image name and class name, an edited box as bbox.
    let mut review = Review::default();
    let preds = coco::read_results(flat, "model", "preds.json", None, &mut review).unwrap();
    let mut sets = vec![preds];
    let (images, report) = join::join(vec![obj("survey/a.jpg"), obj("survey/b.jpg"), obj("survey/c.jpg")], &HashMap::new(), &mut sets, &JoinOptions::default());
    review.images = images;
    review.sets = sets;
    review.join = report;
    review.reindex();
    let out = coco::write(&review, 0, Format::CocoResults, &WriteOptions::default()).unwrap();
    let rows = out.as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["file_name"], json!("gs://b/survey/a.jpg"));
    assert_eq!(rows[0]["category_name"], json!("fish"));
    assert!(rows[0].get("image_id").is_none() && rows[0].get("label").is_none(), "{}", rows[0]);
    assert_eq!(rows[2]["image"], json!("c.jpg"));
    assert_eq!(rows[2]["bbox"], json!([1.0, 2.0, 10.0, 10.0]));
    assert!(rows[2].get("xmin").is_none(), "{}", rows[2]);
    let again = coco::read_results(serde_json::to_vec(&out).unwrap().as_slice(), "again", "again.json", None, &mut review).unwrap();
    assert_eq!((again.records.len(), again.anns.len()), (3, 3));

    // Grouped per image, boxes as fractions, classes by number.
    let mut review = Review::default();
    let grouped = br#"{"predictions": [{"path": "a.jpg", "detections": [{"bbox": [0.1, 0.2, 0.3, 0.4], "score": 0.5, "class_id": 2}]}]}"#;
    let preds = coco::read_results(grouped, "model", "preds.json", None, &mut review).unwrap();
    assert_eq!((preds.anns.len(), preds.units), (1, Units::Normalized));
    assert_eq!(cat(&review, &preds, 0), "class 2");

    // One image per key, torchvision's parallel lists, JSON lines.
    let mut review = Review::default();
    let keyed = br#"{"a.jpg": [{"x": 1, "y": 2, "width": 3, "height": 4, "label": "fish"}], "b.jpg": {"boxes": [[0, 0, 5, 5], [1, 1, 2, 2]], "scores": [0.9, 0.1], "labels": [1, 1]}}"#;
    let preds = coco::read_results(keyed, "model", "preds.json", None, &mut review).unwrap();
    assert_eq!((preds.records.len(), preds.anns.len()), (2, 3));
    assert_eq!(preds.anns[0].bbox, Some([1.0, 2.0, 3.0, 4.0]));
    assert_eq!(preds.anns[2].score(), Some(0.1));
    let lines = b"{\"file_name\": \"a.jpg\", \"bbox\": [1, 2, 3, 4], \"score\": 0.4, \"category\": \"fish\"}\n{\"file_name\": \"b.jpg\", \"bbox\": [1, 2, 3, 4], \"score\": 0.3, \"category\": \"fish\"}\n";
    let preds = coco::read_results(lines, "model", "preds.jsonl", None, &mut review).unwrap();
    assert_eq!(preds.anns.len(), 2);

    // COCO results whose ids aren't the COCO file's: matched by name instead, with a warning.
    let mut review = Review::default();
    let gt = coco::read(KWCOCO.as_bytes(), "gt", Role::GroundTruth, "gt.json", &mut review).unwrap();
    let off = br#"[{"image_id": 501, "file_name": "survey/a.jpg", "category_id": 1, "bbox": [1, 1, 2, 2], "score": 0.7}]"#;
    let preds = coco::read_results(off, "model", "preds.json", Some(&gt), &mut review).unwrap();
    assert_eq!(preds.records[0].file_name, "survey/a.jpg");
    assert_eq!(cat(&review, &preds, 0), "fish");
    assert!(preds.warnings.iter().any(|w| w.contains("by file name")), "{:?}", preds.warnings);
    // Only numbers and nothing to look them up in: matched by number.
    let numbered = br#"[{"image_id": 139, "category_id": 1, "bbox": [1, 1, 2, 2], "score": 0.7}]"#;
    let preds = coco::read_results(numbered, "model", "preds.json", None, &mut review).unwrap();
    assert!(preds.warnings.iter().any(|w| w.contains("by number")), "{:?}", preds.warnings);
    let mut sets = vec![preds];
    let (images, _) = join::join(vec![obj("val2017/000000000139.jpg")], &HashMap::new(), &mut sets, &JoinOptions::default());
    assert_eq!(images[sets[0].records[0].image as usize].key, "val2017/000000000139.jpg");
    // Nothing that looks like boxes.
    let err = coco::read_results(br#"[{"name": "x"}]"#, "model", "p.json", None, &mut review).unwrap_err();
    assert!(err.to_string().contains("No predictions"), "{err}");
}

#[test]
fn viame_csv_reads_joins_and_writes_back() {
    let dets = "# 1: Detection or Track-id,2: Video or Image Identifier,3: Unique Frame Identifier,4-7: Img-bbox(TL_x,TL_y,BR_x,BR_y),8: Detection or Length Confidence,9: Target Length (0 or -1 if invalid),10-11+: Repeated Species,Confidence Pairs or Attributes\n\
0,img_0001.png,0,120,44,210,130,0.92,-1,scallop,0.92,starfish,0.05\n\
1,img_0001.png,0,10,10,20,30,0.40,12.5,starfish,0.4,(poly) 10 10 20 10 20 30 10 30,(atr) occluded true\n\
2,img_0002.png,1,5,5,15,15,0.7,-1,scallop,0.7\n";
    let tracks = "# metadata,fps: 5\n7,00:00:00.000000,0,1,2,11,12,1,-1,fish,1\n7,00:00:00.200000,1,2,3,12,13,1,-1,fish,1\n9,00:00:00.200000,1,50,50,60,60,1,-1,crab,1\n";
    let mut review = Review::default();
    let model = viame::read(dets, "model", Role::Predictions, "gs://b/runs/detections.csv", &mut review).unwrap();
    let gt = viame::read(tracks, "gt", Role::GroundTruth, "gs://b/labels/clip_tracks.csv", &mut review).unwrap();
    let mut sets = vec![gt, model];
    let objects = vec![obj("survey/img_0001.png"), obj("survey/img_0002.png"), obj("survey/img_0003.png"), obj("videos/clip.mp4")];
    let (images, report) = join::join(objects, &HashMap::new(), &mut sets, &JoinOptions::default());
    assert_eq!((report.sets[0].missing, report.sets[0].frames), (0, 2), "{:?}", report.sets[0]);
    assert_eq!(report.sets[1].missing, 0, "{:?}", report.sets[1]);
    review.images = images;
    review.sets = sets;
    review.join = report;
    review.reindex();
    let frame1 = key_of(&review, "videos/clip.mp4#1");
    assert_eq!(review.sets[0].live().filter(|a| review.sets[0].records[a.rec as usize].image == frame1).count(), 2);
    assert_eq!(review.images[frame1 as usize].fps, Some(5.0));
    let img1 = key_of(&review, "survey/img_0001.png");
    assert_eq!(review.sets[1].records[review.sets[1].anns[0].rec as usize].image, img1);

    // A box drawn on a frame the file didn't list is written with that frame's time.
    let frame3 = review.images.len() as u32;
    let mut row = review.images[frame1 as usize].clone();
    row.key = "videos/clip.mp4#3".into();
    row.frame = Some(3);
    review.images.push(row.clone());
    let set = &mut review.sets[0];
    let rec = set.record_for(frame3, &row);
    let fish = set.anns[0].category;
    let mut ann = Ann::new(set.next_ann_id(), rec, fish);
    ann.bbox = Some([4.0, 4.0, 10.0, 10.0]);
    set.anns.push(ann);
    review.reindex();

    let (text, images, labels, no_size) = viame::write(&review, 0, &WriteOptions::default()).unwrap();
    assert_eq!((images, labels, no_size), (3, 4, 0), "{text}");
    assert!(text.starts_with(viame::HEADER) && text.contains("fps: 5"), "{text}");
    assert!(text.contains("7,00:00:00.200000,1,2,3,12,13,"), "{text}");
    assert!(text.contains(",00:00:00.600000,3,4,4,14,14,"), "{text}");
    let mut again = Review::default();
    let back = viame::read(&text, "gt", Role::GroundTruth, "gs://b/labels/clip_tracks.v1.csv", &mut again).unwrap();
    assert_eq!((back.records.len(), back.anns.len()), (3, 4));
    assert_eq!(back.anns.iter().filter(|a| a.track() == Some("7")).count(), 2);

    let (text, _, labels, _) = viame::write(&review, 1, &WriteOptions { drop_excluded: true, min_score: Some(0.5) }).unwrap();
    assert_eq!(labels, 2, "{text}");
    let (text, _, _, _) = viame::write(&review, 1, &WriteOptions::default()).unwrap();
    let back = viame::read(&text, "model", Role::Predictions, "detections.v1.csv", &mut again).unwrap();
    assert_eq!(back.anns.len(), 3);
    let starfish = back.anns.iter().find(|a| (a.score - 0.4).abs() < 1e-6).unwrap();
    assert_eq!(starfish.bbox, Some([10.0, 10.0, 10.0, 20.0]));
    assert_eq!(starfish.poly.as_ref().unwrap()[0].len(), 8);
    let extra = extra_map(starfish.more.as_ref().unwrap().extra.as_deref());
    assert_eq!((extra["length"].clone(), extra["attributes"].clone()), (json!(12.5), json!(["(atr) occluded true"])));
    let first = back.anns.iter().find(|a| (a.score - 0.92).abs() < 1e-6).unwrap();
    assert_eq!(extra_map(first.more.as_ref().unwrap().extra.as_deref())["classes"], json!([["scallop", 0.92], ["starfish", 0.05]]));
    assert_eq!(export::version_name(&review.sets[0], Format::ViameCsv, 2), "clip_tracks.v2.csv");
}
