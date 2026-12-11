//! What a file is, from its name and first bytes (64 KB is plenty).

use serde::Serialize;

use super::Format;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Sniffed {
    pub format: Format,
    /// A few words for the Sources sheet ("COCO, 3 categories seen").
    pub detail: String,
    /// A model's output (scores below 1) rather than labels people drew.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub predictions: bool,
}

fn has(text: &str, key: &str) -> bool {
    text.contains(&format!("\"{key}\""))
}

/// Names files in a bucket (a list of files).
fn has_gs(text: &str) -> bool {
    text.contains("gs://") || text.contains("storage.googleapis.com/") || text.contains("storage.cloud.google.com/")
}

const IMAGE_LIST: &str = "List of files (gs:// paths)";
const PREDICTIONS: &str = "A model's predictions (boxes for named images)";

/// Boxes, the way models write them.
fn has_boxes(text: &str) -> bool {
    ["bbox", "box", "boxes", "xyxy", "bbox_xyxy", "xmin", "x1"].iter().any(|k| has(text, k))
}

/// Something that ties a box to an image or says how sure the model is.
fn names_images(text: &str) -> bool {
    ["file_name", "filename", "image", "image_name", "image_path", "img_path", "path", "uri", "url", "score", "confidence", "conf", "detections", "predictions"].iter().any(|k| has(text, k))
}

pub fn sniff(name: &str, head: &[u8]) -> Sniffed {
    let lower = name.to_ascii_lowercase();
    let text = String::from_utf8_lossy(head);
    let text = text.trim_start_matches('\u{feff}');
    let first = text.trim_start().chars().next();
    let out = |format: Format, detail: &str| Sniffed { format, detail: detail.to_string(), predictions: format == Format::CocoResults };
    if lower.ends_with(".yaml") || lower.ends_with(".yml") {
        return if text.contains("names") { out(Format::Yolo, "YOLO dataset file (data.yaml)") } else { out(Format::Unknown, "YAML without class names") };
    }
    if lower.ends_with('/') {
        return out(Format::Yolo, "Folder of YOLO label files");
    }
    if lower.ends_with(".txt") {
        let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        let numbers = !line.is_empty() && line.split_whitespace().all(|t| t.parse::<f64>().is_ok());
        return if !numbers && has_gs(text) { out(Format::Oasis, IMAGE_LIST) } else { out(Format::Yolo, "YOLO label file") };
    }
    if lower.ends_with(".zip") || lower.ends_with(".gz") {
        return out(Format::Unknown, "Compressed files aren't read yet: unzip it first");
    }
    if lower.ends_with(".csv") && super::viame::looks_like(text) {
        let predictions = super::viame::has_scores(text);
        let detail = if predictions { "VIAME CSV: a model's boxes and tracks" } else { "VIAME CSV: boxes and tracks" };
        return Sniffed { predictions, ..out(Format::ViameCsv, detail) };
    }
    if lower.ends_with(".csv") || lower.ends_with(".tsv") {
        let header = text.lines().next().unwrap_or("").to_ascii_lowercase();
        let lat = ["lat", "latitude", "decimallatitude"].iter().any(|k| header.split([',', '\t', ';']).any(|h| h.trim().trim_matches('"') == *k));
        return if lat {
            out(Format::Sites, "Site table with latitude and longitude")
        } else if has_gs(text) {
            out(Format::Oasis, IMAGE_LIST)
        } else {
            out(Format::Unknown, "Table without a latitude column or gs:// paths")
        };
    }
    match first {
        Some('[') => {
            if has(text, "image_id") {
                out(Format::CocoResults, "COCO results (a model's predictions)")
            } else if has_boxes(text) && names_images(text) {
                out(Format::CocoResults, PREDICTIONS)
            } else if has_gs(text) {
                out(Format::Oasis, IMAGE_LIST)
            } else if text.to_ascii_lowercase().contains("\"lat") {
                out(Format::Sites, "Site list")
            } else {
                out(Format::Unknown, "A JSON list that isn't predictions or sites")
            }
        }
        Some('{') => {
            if has(text, "FeatureCollection") || text.contains("\"type\": \"FeatureCollection\"") || text.contains("\"type\":\"FeatureCollection\"") {
                out(Format::Sites, "GeoJSON sites")
            } else if has(text, "images") && (has(text, "file_name") || has(text, "annotations") || has(text, "categories")) || (has(text, "annotations") && has(text, "categories")) {
                if lower.contains(".kwcoco") || has(text, "videos") || has(text, "video_id") || has(text, "tracks") || has(text, "keypoint_categories") {
                    out(Format::Kwcoco, "kwcoco labels")
                } else {
                    out(Format::Coco, "COCO labels")
                }
            } else if has_boxes(text) && names_images(text) {
                out(Format::CocoResults, PREDICTIONS)
            } else if has(text, "instances") || has(text, "instances_grouped") || has(text, "flat_instances") {
                out(Format::Oasis, "List of files (OASIS catalog)")
            } else if has(text, "sites") {
                out(Format::Sites, "Site list")
            } else if has_gs(text) {
                out(Format::Oasis, IMAGE_LIST)
            } else {
                out(Format::Unknown, "JSON that isn't labels, a catalog or sites")
            }
        }
        _ => {
            // Plain YOLO lines: numbers only.
            let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            if !line.is_empty() && line.split_whitespace().all(|t| t.parse::<f64>().is_ok()) {
                out(Format::Yolo, "YOLO label file")
            } else if has_gs(text) {
                out(Format::Oasis, IMAGE_LIST)
            } else {
                out(Format::Unknown, "Not a label file JetStream reads")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_formats_apart() {
        assert_eq!(sniff("a.json", br#"{"info":{}, "images":[{"id":1,"file_name":"a.jpg"}]"#).format, Format::Coco);
        assert_eq!(sniff("a.kwcoco.json", br#"{"images":[{"id":1,"file_name":"a.jpg"}]"#).format, Format::Kwcoco);
        assert_eq!(sniff("v.json", br#"{"videos":[{"id":1}],"images":[{"id":1,"file_name":"a.jpg","video_id":1}]"#).format, Format::Kwcoco);
        assert_eq!(sniff("preds.json", br#"[{"image_id": 1, "category_id": 2, "bbox": [1,2,3,4], "score": 0.9}]"#).format, Format::CocoResults);
        assert_eq!(sniff("cat.json", b"{\n  \"instances\": [\"gs://b/a.jpg\"]").format, Format::Oasis);
        assert_eq!(sniff("sites.csv", b"site,lat,lon\nA,19.5,-155.9").format, Format::Sites);
        assert_eq!(sniff("s.geojson", br#"{"type": "FeatureCollection", "features": []}"#).format, Format::Sites);
        assert_eq!(sniff("data.yaml", b"names:\n  0: fish").format, Format::Yolo);
        assert_eq!(sniff("x.txt", b"0 0.5 0.5 0.1 0.1").format, Format::Yolo);
        assert_eq!(sniff("readme.md", b"# hello").format, Format::Unknown);
        // VIAME / DIVE CSV, with its header or without.
        let viame = sniff("clip_tracks.csv", b"# 1: Detection or Track-id,2: Video or Image Identifier,3: Unique Frame Identifier\n0,00:00:00.000000,0,1,2,30,40,1,-1,fish,1\n");
        assert_eq!((viame.format, viame.predictions), (Format::ViameCsv, false));
        let viame = sniff("dets.csv", b"0,gs://b/a.png,0,1,2,30,40,0.81,-1,fish,0.81\n1,gs://b/b.png,1,1,2,30,40,0.4,-1,crab,0.4\n");
        assert_eq!((viame.format, viame.predictions), (Format::ViameCsv, true));
        assert_eq!(sniff("list.csv", b"id,path\n1,gs://b/a.jpg\n").format, Format::Oasis);
        // Lists of files, in any shape.
        assert_eq!(sniff("list.json", b"[\"gs://b/a.jpg\", \"gs://b/b.jpg\"]").format, Format::Oasis);
        assert_eq!(sniff("list.json", br#"{"images": ["gs://b/a.jpg"]}"#).format, Format::Oasis);
        assert_eq!(sniff("list.json", br#"[{"uri": "gs://b/a.jpg", "lat": 19.5, "lon": -155.9}]"#).format, Format::Oasis);
        assert_eq!(sniff("list.txt", b"gs://b/a.jpg\ngs://b/b.jpg\n").format, Format::Oasis);
        assert_eq!(sniff("list.csv", b"path,site\ngs://b/a.jpg,A\n").format, Format::Oasis);
        assert_eq!(sniff("list.jsonl", b"{\"path\": \"gs://b/a.jpg\"}\n").format, Format::Oasis);
        assert_eq!(sniff("coco.json", br#"{"images":[{"id":1,"file_name":"gs://b/a.jpg"}],"annotations":[]}"#).format, Format::Coco);
        // Predictions that name their images, however they're laid out.
        assert_eq!(sniff("p.json", br#"[{"file_name": "gs://b/a.jpg", "bbox": [1,2,3,4], "score": 0.9, "label": "fish"}]"#).format, Format::CocoResults);
        assert_eq!(sniff("p.json", br#"[{"image": "a.jpg", "detections": [{"box": [1,2,3,4], "class": "fish"}]}]"#).format, Format::CocoResults);
        assert_eq!(sniff("p.json", br#"{"a.jpg": [{"xmin": 1, "ymin": 2, "xmax": 3, "ymax": 4, "confidence": 0.5}]}"#).format, Format::CocoResults);
        assert_eq!(sniff("p.json", br#"{"predictions": [{"path": "a.jpg", "boxes": [[1,2,3,4]], "scores": [0.5]}]}"#).format, Format::CocoResults);
        assert_eq!(sniff("p.jsonl", b"{\"file_name\": \"a.jpg\", \"bbox\": [1,2,3,4], \"score\": 0.4}\n").format, Format::CocoResults);
    }
}
