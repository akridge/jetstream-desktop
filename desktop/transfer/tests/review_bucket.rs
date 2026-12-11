//! Dataset review against a bucket in fake-gcs-server: image lists in the shapes people keep
//! them in, label files that name images in different ways, and YOLO dataset folders.
//!
//! Set FAKE_GCS_SERVER to the emulator binary to run them (see tests/emulator.rs); without it
//! these tests are skipped.

use std::io::Cursor;
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use jetstream_transfer::auth::TokenProvider;
use jetstream_transfer::fileops::OpProgress;
use jetstream_transfer::gcs::GcsClient;
use jetstream_transfer::review::load::{self, ImageSource, ReviewSpec, SetSpec};
use jetstream_transfer::review::{Format, Review, Role};

struct Emulator {
    child: Child,
    base: String,
}

impl Drop for Emulator {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start_emulator() -> Option<Emulator> {
    let binary = std::env::var("FAKE_GCS_SERVER").ok()?;
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let child = Command::new(binary)
        .args(["-scheme", "http", "-host", "127.0.0.1", "-port", &port.to_string()])
        .args(["-public-host", &format!("127.0.0.1:{port}"), "-backend", "memory", "-log-level", "error"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start fake-gcs-server");
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(Instant::now() < deadline, "fake-gcs-server did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    Some(Emulator { child, base: format!("http://127.0.0.1:{port}") })
}

fn jpeg(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 7) as u8, (y * 5) as u8, 90]));
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img).write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
    out.into_inner()
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, _| image::Rgb([x as u8, 30, 60]));
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

struct Bucket {
    _emulator: Emulator,
    client: GcsClient,
    cache: tempfile::TempDir,
}

impl Bucket {
    async fn new() -> Option<Self> {
        let emulator = start_emulator()?;
        let http = GcsClient::http_client();
        let client = GcsClient::with_base(http.clone(), &emulator.base, Arc::new(TokenProvider::none(http.clone())));
        http.post(format!("{}/storage/v1/b", emulator.base)).json(&serde_json::json!({ "name": "bucket" })).send().await.unwrap().error_for_status().unwrap();
        let files: Vec<(&str, Vec<u8>)> = vec![
            ("survey/site1/img_001.jpg", jpeg(64, 48)),
            ("survey/site1/img_002.jpg", jpeg(64, 48)),
            ("survey/site2/img_003.png", png(32, 32)),
            ("survey/site2/notes.txt", b"not an image".to_vec()),
            ("survey/annotations/coco_rel.json", coco(&["site1/img_001.jpg", "site2/img_003.png"]).into_bytes()),
            ("lists/plain.json", br#"["gs://bucket/survey/site1/img_001.jpg", "gs://bucket/survey/site1/img_002.jpg", "gs://bucket/survey/site2/img_003.png", "gs://bucket/survey/site2/gone.jpg"]"#.to_vec()),
            ("lists/objects.json", br#"{"images": [{"uri": "gs://bucket/survey/site1/img_001.jpg", "site": "S1", "mask": "gs://bucket/masks/1.json"}, {"uri": "gs://bucket/survey/site2/img_003.png", "site": "S2"}]}"#.to_vec()),
            ("lists/list.txt", b"gs://bucket/survey/site1/img_001.jpg\r\ngs://bucket/survey/site1/img_002.jpg\r\n\r\n".to_vec()),
            ("lists/links.json", br#"["https://storage.googleapis.com/bucket/survey/site1/img_001.jpg", "https://storage.cloud.google.com/bucket/survey/site2/img_003.png?authuser=0"]"#.to_vec()),
            ("labels/coco_gs.json", coco(&["gs://bucket/survey/site1/img_001.jpg", "gs://bucket/survey/site2/img_003.png"]).into_bytes()),
            ("labels/coco_win.json", coco(&["C:\\data\\survey\\site1\\img_001.jpg", "D:\\export\\site2\\IMG_003.PNG"]).into_bytes()),
            ("preds/model.json", br#"[{"file_name": "gs://bucket/survey/site1/img_001.jpg", "bbox": [4, 4, 10, 10], "score": 0.9, "label": "fish"}, {"file_name": "gs://bucket/survey/site2/img_003.png", "bbox": [1, 1, 5, 5], "score": 0.3, "label": "coral"}]"#.to_vec()),
            ("preds/by_image.json", br#"{"img_001.jpg": [{"xmin": 4, "ymin": 4, "xmax": 14, "ymax": 14, "confidence": 0.8, "class": "fish"}], "img_002.jpg": [{"xmin": 1, "ymin": 1, "xmax": 3, "ymax": 3, "confidence": 0.2, "class": "fish"}]}"#.to_vec()),
            ("yolo/data.yaml", b"path: .\ntrain: images/train\nval: images/val\nnames:\n  0: fish\n  1: coral\n".to_vec()),
            ("yolo/train.txt", b"./images/train/a.jpg\n".to_vec()),
            ("yolo/images/train/a.jpg", jpeg(40, 20)),
            ("yolo/images/val/b.jpg", jpeg(40, 20)),
            ("yolo/labels/train/a.txt", b"0 0.5 0.5 0.2 0.2\n1 0.25 0.25 0.1 0.1\n".to_vec()),
            ("yolo/labels/val/b.txt", b"1 0.5 0.5 0.5 0.5\n".to_vec()),
        ];
        for (name, data) in files {
            let url = format!("{}/upload/storage/v1/b/bucket/o?uploadType=media&name={}", emulator.base, jetstream_transfer::gcs::encode(name));
            http.post(url).body(data).send().await.unwrap().error_for_status().unwrap();
        }
        Some(Self { _emulator: emulator, client, cache: tempfile::tempdir().unwrap() })
    }

    async fn open(&self, images: ImageSource, sets: Vec<SetSpec>) -> Review {
        let spec = ReviewSpec { name: "t".into(), images, sets, sites: None, join: Default::default() };
        let (review, _) = load::open(Some(&self.client), &spec, None, self.cache.path(), &OpProgress::default()).await.unwrap();
        review
    }
}

fn coco(names: &[&str]) -> String {
    let images: Vec<_> = names.iter().enumerate().map(|(i, n)| serde_json::json!({ "id": i + 1, "file_name": n, "width": 64, "height": 48 })).collect();
    let anns: Vec<_> = (0..names.len()).map(|i| serde_json::json!({ "id": i + 1, "image_id": i + 1, "category_id": 1, "bbox": [4, 4, 10, 10], "area": 100 })).collect();
    serde_json::json!({ "images": images, "annotations": anns, "categories": [{ "id": 1, "name": "fish" }] }).to_string()
}

fn set(path: &str) -> SetSpec {
    SetSpec { name: "labels".into(), role: Role::GroundTruth, path: path.into(), format: None, yolo_task: None, yolo_yaml: None, pair_with: None, label_space: Default::default() }
}

fn predictions(path: &str) -> SetSpec {
    SetSpec { name: "model".into(), role: Role::Predictions, ..set(path) }
}

fn catalog(path: &str) -> ImageSource {
    ImageSource::Catalog { path: path.into() }
}

/// Image names that have a picture in the bucket (found in storage, with a size).
fn found(review: &Review) -> Vec<String> {
    let mut out: Vec<String> = review.images.iter().filter(|i| i.object.as_ref().is_some_and(|o| o.verified && o.size > 0)).map(|i| i.key.clone()).collect();
    out.sort();
    out
}

fn matched(review: &Review) -> usize {
    review.join.sets.iter().map(|s| s.exact + s.suffix + s.basename + s.stem).sum()
}

#[tokio::test(flavor = "multi_thread")]
async fn image_lists_of_every_shape() {
    let Some(b) = Bucket::new().await else { return };

    // A plain JSON list, with one image that isn't there.
    let r = b.open(catalog("gs://bucket/lists/plain.json"), vec![set("gs://bucket/labels/coco_gs.json")]).await;
    assert_eq!(r.images.len(), 4);
    assert_eq!(found(&r), vec!["survey/site1/img_001.jpg", "survey/site1/img_002.jpg", "survey/site2/img_003.png"]);
    assert_eq!(r.join.sets[0].exact, 2, "gs:// file names match exactly: {:?}", r.join);
    assert!(r.warnings.iter().any(|w| w.contains("1 listed images weren't found")), "{:?}", r.warnings);

    // Objects with a uri and a site: grouped by site; other gs:// paths in it (masks) left out.
    let r = b.open(catalog("gs://bucket/lists/objects.json"), vec![]).await;
    assert_eq!(found(&r), vec!["survey/site1/img_001.jpg", "survey/site2/img_003.png"]);
    let groups: Vec<_> = r.images.iter().map(|i| i.group.clone().unwrap_or_default()).collect();
    assert_eq!(groups, vec!["S1", "S2"]);

    // One path per line (Windows line ends), and storage links.
    let r = b.open(catalog("gs://bucket/lists/list.txt"), vec![]).await;
    assert_eq!(found(&r), vec!["survey/site1/img_001.jpg", "survey/site1/img_002.jpg"]);
    let r = b.open(catalog("gs://bucket/lists/links.json"), vec![]).await;
    assert_eq!(found(&r), vec!["survey/site1/img_001.jpg", "survey/site2/img_003.png"]);

    // A list typed in where the folder goes.
    let r = b.open(ImageSource::Prefix { gcs_prefix: "gs://bucket/lists/plain.json/".into() }, vec![]).await;
    assert_eq!(found(&r).len(), 3);

    // Added as a label file, the list is recognised as images.
    let sniffed = load::sniff_source(Some(&b.client), "gs://bucket/lists/plain.json").await.unwrap();
    assert_eq!(sniffed.format, Format::Oasis);
    let sniffed = load::sniff_source(Some(&b.client), "gs://bucket/lists/list.txt").await.unwrap();
    assert_eq!(sniffed.format, Format::Oasis);
}

#[tokio::test(flavor = "multi_thread")]
async fn labels_naming_images_differently() {
    let Some(b) = Bucket::new().await else { return };
    let folder = || ImageSource::Prefix { gcs_prefix: "gs://bucket/survey/".into() };

    // Windows paths from another computer: matched by the end of the path, then the file name.
    let r = b.open(folder(), vec![set("gs://bucket/labels/coco_win.json")]).await;
    assert_eq!(r.images.iter().filter(|i| i.object.is_some()).count(), 3);
    assert_eq!(matched(&r), 2, "{:?}", r.join);
    assert_eq!(r.join.sets[0].missing, 0);

    // Paths relative to the images folder.
    let r = b.open(folder(), vec![set("gs://bucket/survey/annotations/coco_rel.json")]).await;
    assert_eq!(r.join.sets[0].suffix, 2, "{:?}", r.join);

    // No image folder chosen: the images are looked for above annotations/.
    let r = b.open(ImageSource::None, vec![set("gs://bucket/survey/annotations/coco_rel.json")]).await;
    assert_eq!(matched(&r), 2, "{:?} {:?}", r.join, r.warnings);
    assert!(r.warnings.iter().any(|w| w.contains("gs://bucket/survey/")), "{:?}", r.warnings);
}

#[tokio::test(flavor = "multi_thread")]
async fn yolo_datasets() {
    let Some(b) = Bucket::new().await else { return };
    let images = || ImageSource::Prefix { gcs_prefix: "gs://bucket/yolo/images/".into() };

    // The labels folder: class names from data.yaml one folder up.
    let r = b.open(images(), vec![set("gs://bucket/yolo/labels/")]).await;
    assert_eq!(r.sets[0].records.len(), 2);
    assert_eq!(r.join.sets[0].stem, 2, "{:?}", r.join);
    let names: Vec<_> = r.categories.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["fish", "coral"]);

    // data.yaml as the labels' place: its label files only (not train.txt, a list of images).
    let r = b.open(images(), vec![set("gs://bucket/yolo/data.yaml")]).await;
    assert_eq!(r.sets[0].records.len(), 2, "{:?}", r.sets[0].records.iter().map(|x| &x.file_name).collect::<Vec<_>>());
    assert!(r.sets[0].warnings.is_empty(), "{:?}", r.sets[0].warnings);
    assert_eq!(r.join.sets[0].stem, 2);

    // No image folder chosen: the dataset folder above labels/ is listed.
    let r = b.open(ImageSource::None, vec![set("gs://bucket/yolo/labels/")]).await;
    assert_eq!(r.join.sets[0].stem, 2, "{:?} {:?}", r.join, r.warnings);
    assert!(r.images.iter().all(|i| i.object.as_ref().is_some_and(|o| o.size > 0)));

    // Finding label files next to the images: the labels folder, with data.yaml for its names.
    let found = load::discover(&b.client, "bucket", "yolo/images/").await.unwrap();
    let yolo: Vec<_> = found.iter().filter(|s| s.format == Format::Yolo).collect();
    assert_eq!(yolo.len(), 1, "{found:?}");
    assert_eq!(yolo[0].path, "gs://bucket/yolo/labels/");
    assert_eq!(yolo[0].yaml.as_deref(), Some("gs://bucket/yolo/data.yaml"));

    // The viewer reads an image's size from its header when the labels don't give it.
    let img = r.images.iter().find(|i| i.key.ends_with("a.jpg")).unwrap();
    let probe = jetstream_transfer::review::probe::probe(&b.client, img.object.as_ref().unwrap()).await.unwrap();
    assert_eq!((probe.width, probe.height), (40, 20));
}

#[tokio::test(flavor = "multi_thread")]
async fn predictions_without_a_coco_file() {
    let Some(b) = Bucket::new().await else { return };
    // Recognised as predictions though they have no image_id.
    for path in ["gs://bucket/preds/model.json", "gs://bucket/preds/by_image.json"] {
        let sniffed = load::sniff_source(Some(&b.client), path).await.unwrap();
        assert_eq!(sniffed.format, Format::CocoResults, "{path}");
    }
    // With a list of images: matched by name, two ways of writing them.
    let r = b.open(catalog("gs://bucket/lists/plain.json"), vec![predictions("gs://bucket/preds/model.json"), predictions("gs://bucket/preds/by_image.json")]).await;
    assert_eq!(r.join.sets.iter().map(|s| s.missing).collect::<Vec<_>>(), vec![0, 0], "{:?}", r.join);
    assert_eq!(matched(&r), 4);
    assert_eq!(r.sets[1].anns[0].bbox, Some([4.0, 4.0, 10.0, 10.0]));
    // Predictions alone, no images chosen: their gs:// names are the images.
    let r = b.open(ImageSource::None, vec![predictions("gs://bucket/preds/model.json")]).await;
    assert_eq!(r.images.iter().filter(|i| i.object.is_some()).count(), 2, "{:?} {:?}", r.join, r.warnings);
    // A label file whose names aren't in storage says which names it has and what's there.
    let r = b.open(ImageSource::Prefix { gcs_prefix: "gs://bucket/yolo/images/".into() }, vec![predictions("gs://bucket/preds/by_image.json")]).await;
    assert_eq!(r.join.sets[0].missing, 2);
    assert_eq!(r.join.unmatched.len(), 2);
    assert!(!r.join.examples.is_empty());
}
