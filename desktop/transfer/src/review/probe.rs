//! An image's stored size, EXIF orientation and GPS position, from the start of the file
//! (one range read; the whole file only for small images whose header is further in).

use std::io::Cursor;

use anyhow::{anyhow, Result};
use image::ImageReader;

use super::{Obj, Probe};
use crate::gcs::GcsClient;

/// Bytes read from the start (JPEG EXIF blocks can be up to 64 KB before the size marker).
const HEAD: u64 = 256 * 1024;
/// Files this small are read whole when the start isn't enough (TIFF keeps sizes anywhere).
const WHOLE_MAX: u64 = 24 * 1024 * 1024;

fn gps(exif: &exif::Exif, value: exif::Tag, reference: exif::Tag) -> Option<f64> {
    let field = exif.get_field(value, exif::In::PRIMARY)?;
    let exif::Value::Rational(parts) = &field.value else { return None };
    let deg = parts.first()?.to_f64() + parts.get(1).map_or(0.0, |m| m.to_f64() / 60.0) + parts.get(2).map_or(0.0, |s| s.to_f64() / 3600.0);
    let r = exif.get_field(reference, exif::In::PRIMARY).map(|f| f.display_value().to_string()).unwrap_or_default();
    let sign = if r.starts_with('S') || r.starts_with('W') { -1.0 } else { 1.0 };
    Some(deg * sign).filter(|v| v.is_finite())
}

/// Size, orientation and GPS from bytes at the start of an image (None if the size isn't there).
pub fn read(bytes: &[u8]) -> Option<Probe> {
    let (width, height) = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
    let mut probe = Probe { width, height, orientation: 1, lat: None, lon: None };
    if let Ok(exif) = exif::Reader::new().read_from_container(&mut Cursor::new(bytes)) {
        if let Some(o) = exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY).and_then(|f| f.value.get_uint(0)) {
            probe.orientation = (o as u8).clamp(1, 8);
        }
        probe.lat = gps(&exif, exif::Tag::GPSLatitude, exif::Tag::GPSLatitudeRef).filter(|v| v.abs() <= 90.0);
        probe.lon = gps(&exif, exif::Tag::GPSLongitude, exif::Tag::GPSLongitudeRef).filter(|v| v.abs() <= 180.0);
        if probe.lat.is_none() || probe.lon.is_none() {
            probe.lat = None;
            probe.lon = None;
        }
    }
    Some(probe)
}

/// Probe an object in a bucket.
pub async fn probe(client: &GcsClient, obj: &Obj) -> Result<Probe> {
    let generation = obj.generation.as_deref();
    let head = client.download_range(&obj.bucket, &obj.path, generation, 0, HEAD - 1).await.map_err(|e| anyhow!("{e}"))?;
    let data = head;
    if let Some(p) = tokio::task::spawn_blocking({
        let data = data.clone();
        move || read(&data)
    })
    .await?
    {
        return Ok(p);
    }
    if obj.size > HEAD && obj.size <= WHOLE_MAX {
        let whole = client.download(&obj.bucket, &obj.path, generation).await.map_err(|e| anyhow!("{e}"))?.bytes().await?.to_vec();
        if let Some(p) = tokio::task::spawn_blocking(move || read(&whole)).await? {
            return Ok(p);
        }
    }
    Err(anyhow!("couldn't read the image's size"))
}

/// Probe many objects, a few at a time; returns what could be read (keyed as given).
/// `progress.done` counts objects looked at, `failed` the ones that couldn't be read.
pub async fn probe_many(client: &GcsClient, objects: Vec<(String, Obj)>, progress: &crate::fileops::OpProgress) -> Vec<(String, Probe)> {
    use futures::stream::{self, StreamExt};
    use std::sync::atomic::Ordering;
    progress.total.store(objects.len() as u64, Ordering::Relaxed);
    let found: Vec<Option<(String, Probe)>> = stream::iter(objects)
        .map(|(key, obj)| async move {
            if progress.cancel.load(Ordering::Relaxed) {
                return None;
            }
            let result = probe(client, &obj).await;
            progress.done.fetch_add(1, Ordering::Relaxed);
            progress.bytes.fetch_add(HEAD.min(obj.size), Ordering::Relaxed);
            match result {
                Ok(p) => Some((key, p)),
                Err(_) => {
                    progress.failed.fetch_add(1, Ordering::Relaxed);
                    None
                }
            }
        })
        .buffer_unordered(8)
        .collect()
        .await;
    found.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_size_and_orientation() {
        let jpeg = crate::thumbs::test_images::jpeg(64, 32);
        let p = read(&jpeg).unwrap();
        assert_eq!((p.width, p.height, p.orientation), (64, 32, 1));
        let preview = crate::thumbs::test_images::jpeg(16, 8);
        let rotated = crate::thumbs::test_images::jpeg_with_exif(64, 32, &preview, 6);
        let p = read(&rotated).unwrap();
        assert_eq!((p.width, p.height, p.orientation), (64, 32, 6));
        assert_eq!(p.upright(), (32, 64));
        assert!(read(b"not an image").is_none());
    }
}
