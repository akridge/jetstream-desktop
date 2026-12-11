//! Dataset review commands: open a review (images joined with their labels), page through it,
//! correct it, score a model, and write corrected versions. The work is in
//! `jetstream_transfer::review`; this keeps open reviews in memory and their edit log on disk.
//!
//! Also the `jsmedia` URI scheme: full-size images and videos streamed from Cloud Storage with
//! HTTP ranges, for the viewer and the video player.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use jetstream_transfer::review::{self, edits, eval, export, issues, load, query, sites, stats, store};
use serde::Serialize;
use tauri::{AppHandle, Manager as _};

use crate::{catalog_listing, data_dir, track, Core};

/// Reviews kept open at once (each holds its whole dataset in memory).
const OPEN_KEPT: usize = 2;

struct OpenReview {
    review: review::Review,
    store: store::Store,
    spec: load::ReviewSpec,
    /// Problems, recomputed after edits when asked for.
    issues: Option<issues::Issues>,
    tiny_px: f32,
    listing: ListingInfo,
}

impl OpenReview {
    fn issues(&mut self) -> &issues::Issues {
        if self.issues.is_none() {
            self.issues = Some(issues::compute(&self.review, self.tiny_px));
        }
        self.issues.as_ref().unwrap()
    }

    fn labels(&self) -> usize {
        self.review.sets.iter().map(|s| s.live().count()).sum()
    }
}

/// Open reviews by id, most recently used last.
#[derive(Default)]
pub struct Reviews {
    open: Mutex<Vec<(String, Arc<Mutex<OpenReview>>)>>,
}

impl Reviews {
    fn get(&self, id: &str) -> Result<Arc<Mutex<OpenReview>>, String> {
        let mut open = self.open.lock().unwrap();
        let at = open.iter().position(|(k, _)| k == id).ok_or("This review isn't open; open it again from the list.")?;
        let entry = open.remove(at);
        let found = entry.1.clone();
        open.push(entry);
        Ok(found)
    }

    fn put(&self, id: String, review: OpenReview) {
        let mut open = self.open.lock().unwrap();
        open.retain(|(k, _)| k != &id);
        open.push((id, Arc::new(Mutex::new(review))));
        let excess = open.len().saturating_sub(OPEN_KEPT);
        open.drain(..excess);
    }

    fn close(&self, id: &str) {
        self.open.lock().unwrap().retain(|(k, _)| k != id);
    }
}

fn root() -> PathBuf {
    store::reviews_dir(&data_dir())
}

fn err<E: std::fmt::Display>(e: E) -> String {
    format!("{e:#}")
}

/// Run `f` on an open review.
fn with<T>(reviews: &Reviews, id: &str, f: impl FnOnce(&mut OpenReview) -> Result<T, String>) -> Result<T, String> {
    let open = reviews.get(id)?;
    let mut guard = open.lock().unwrap();
    f(&mut *guard)
}

/// A client when signed in (local label files don't need one).
fn client(core: &Core) -> Option<jetstream_transfer::gcs::GcsClient> {
    core.client().ok()
}

// ----- finding and opening -----

/// What a file is (COCO, kwcoco, results, YOLO, catalog, sites).
#[tauri::command]
pub async fn review_sniff(core: tauri::State<'_, Core>, path: String) -> Result<review::sniff::Sniffed, String> {
    load::sniff_source(client(&core).as_ref(), path.trim()).await.map_err(err)
}

/// Label files, catalogs and site tables under a bucket folder (one level down too).
#[tauri::command]
pub async fn review_discover(core: tauri::State<'_, Core>, bucket: String, prefix: String) -> Result<Vec<load::Suggestion>, String> {
    load::discover(&core.client()?, bucket.trim(), &prefix).await.map_err(err)
}

#[derive(Serialize)]
pub struct Opened {
    info: store::ReviewInfo,
    overview: stats::Overview,
    /// How images were linked to sites (when there's a site table).
    site_link: Option<sites::SiteLink>,
    /// Edits from earlier sessions applied again, and ones that no longer apply.
    replayed: usize,
    replay_failed: Vec<String>,
    can_undo: bool,
    can_redo: bool,
    /// The sources it was opened from.
    spec: load::ReviewSpec,
    /// When the images were listed, and whether that listing was kept from an earlier open.
    listing: ListingInfo,
}

#[derive(Serialize, Clone, Copy, Default)]
pub struct ListingInfo {
    listed_at: u64,
    saved: bool,
}

/// The listing kept with a review (its images, to open it again without listing them).
fn listing_file(store: &store::Store) -> PathBuf {
    store.dir().join("listing.json")
}

fn read_listing(store: &store::Store) -> Option<load::Listed> {
    let bytes = std::fs::read(listing_file(store)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Keep `listed` with the review (written aside, then put in place).
fn save_listing(dir: &std::path::Path, listed: &load::Listed) {
    let path = dir.join("listing.json");
    let part = dir.join("listing.json.part");
    if let Ok(bytes) = serde_json::to_vec(listed) {
        if std::fs::write(&part, bytes).is_ok() {
            let _ = std::fs::rename(&part, &path);
        }
    }
}

impl OpenReview {
    /// The open review as `review_open` reports it.
    fn opened(&self, replayed: usize, replay_failed: Vec<String>, listing: ListingInfo) -> Result<Opened, String> {
        let (applied, undone) = self.store.edit_counts().map_err(err)?;
        let info = self.store.info().map_err(err)?;
        let site_link = self.spec.sites.as_ref().map(|s| s.link.clone());
        Ok(Opened { info, overview: stats::overview(&self.review), site_link, replayed, replay_failed, can_undo: applied > 0, can_redo: undone > 0, spec: self.spec.clone(), listing })
    }
}

/// Open a review. With `spec`: new sources (or changed ones for review `id`); the same images
/// and label files as a saved review resume it. Without: review `id` as saved. `catalog_op`:
/// a Catalogs listing to use instead of listing the bucket again. Emits "cloud-op-progress"
/// (stage 1 listing images, 2 reading labels, 3 matching).
#[tauri::command]
pub async fn review_open(app: AppHandle, op_id: String, spec: Option<serde_json::Value>, id: Option<String>, catalog_op: Option<String>, reload: Option<bool>) -> Result<Opened, String> {
    // Already open (back from another tab): as it is, nothing read again.
    if let (Some(id), None, false) = (&id, &spec, reload.unwrap_or(false)) {
        let reviews = app.state::<Reviews>();
        if let Ok(open) = reviews.get(id) {
            let open = open.lock().unwrap();
            // Not "saved": it was checked (or offered to be) when it was opened.
            let listing = ListingInfo { saved: false, ..open.listing };
            return open.opened(0, Vec::new(), listing);
        }
    }
    // In a task of its own, so a bug that stops it comes back as a message rather than an
    // answer that never arrives.
    match tauri::async_runtime::spawn(open_review(app, op_id, spec, id, catalog_op)).await {
        Ok(result) => result,
        Err(e) => Err(crate::bug_message("opening the review", &e.to_string())),
    }
}

async fn open_review(app: AppHandle, op_id: String, spec: Option<serde_json::Value>, id: Option<String>, catalog_op: Option<String>) -> Result<Opened, String> {
    let core = app.state::<Core>();
    let reviews = app.state::<Reviews>();
    let root = root();
    let mut created = None;
    let store = match (&id, &spec) {
        (Some(id), _) => store::Store::open(&root, id).map_err(err)?,
        (None, Some(_)) => {
            let spec: load::ReviewSpec = serde_json::from_value(spec.clone().unwrap()).map_err(|e| format!("Invalid review sources: {e}"))?;
            match store::find(&root, &spec.fingerprint()) {
                Some(found) => store::Store::open(&root, &found.id).map_err(err)?,
                None => {
                    let store = store::Store::create(&root, &spec.name, &serde_json::to_string(&spec).unwrap_or_default(), &spec.sources(), &spec.fingerprint()).map_err(err)?;
                    created = Some(store.info().map_err(err)?.id);
                    store
                }
            }
        }
        (None, None) => return Err("Choose images and labels to review".into()),
    };
    // A new review that couldn't open isn't kept in the list.
    let forget = |store: store::Store, e: String| -> String {
        if let Some(id) = &created {
            drop(store);
            let _ = store::delete(&root, id);
        }
        e
    };
    let spec: load::ReviewSpec = match spec {
        Some(v) => serde_json::from_value(v).map_err(|e| format!("Invalid review sources: {e}"))?,
        None => serde_json::from_str(&store.spec().map_err(err)?).map_err(|e| format!("The saved sources can't be read: {e}"))?,
    };
    if spec.sets.is_empty() && matches!(spec.images, load::ImageSource::None) {
        return Err(forget(store, "Choose images, labels, or both".into()));
    }
    let listed = match catalog_op.as_deref().map(|op| catalog_listing(&core, op)) {
        Some(Ok(listed)) => Some(listed),
        Some(Err(e)) => return Err(forget(store, e)),
        None => None,
    };
    let gcs = client(&core);
    let cache = data_dir().join("cache").join("review");
    let spec_for_open = spec.clone();
    // The images as listed last time, unless Catalogs hands over a new listing.
    let known = if listed.is_some() { None } else { read_listing(&store) };
    let known_at = known.as_ref().filter(|k| k.source == load::listing_key(&spec)).map(|k| k.listed_at);
    let loaded = track(&app, &core, &op_id, |progress| async move { load::open_with(gcs.as_ref(), &spec_for_open, listed.as_deref(), known, &cache, &progress).await.map_err(err) }).await;
    let (mut opened, link, used) = match loaded {
        Ok(done) => done,
        Err(e) => return Err(forget(store, e)),
    };
    let listing = ListingInfo { listed_at: used.listed_at, saved: known_at.is_some() };
    if known_at.is_none() {
        let dir = store.dir().to_path_buf();
        // Written while the review is used: it can be large.
        tauri::async_runtime::spawn_blocking(move || save_listing(&dir, &used));
    }
    // Sizes read earlier, then the corrections.
    let probes = store.probes().map_err(err)?;
    if !probes.is_empty() {
        for img in &mut opened.images {
            if let Some(p) = probes.get(&img.key) {
                img.probe = Some(*p);
            }
        }
    }
    let (replayed, replay_failed) = store::replay(&mut opened, &store).map_err(err)?;
    let mut saved = spec.clone();
    if let (Some(s), Some(l)) = (saved.sites.as_mut(), link.clone()) {
        s.link = l;
    }
    store.set_meta("spec", &serde_json::to_string(&saved).unwrap_or_default()).map_err(err)?;
    store.set_meta("name", &saved.name).map_err(err)?;
    store.set_meta("sources", &saved.sources()).map_err(err)?;
    store.set_meta("fingerprint", &saved.fingerprint()).map_err(err)?;
    let labels: usize = opened.sets.iter().map(|s| s.live().count()).sum();
    store.touch(opened.images.len(), labels).map_err(err)?;
    let open = OpenReview { review: opened, store, spec: saved, issues: None, tiny_px: 4.0, listing };
    let mut result = open.opened(replayed, replay_failed, listing)?;
    result.site_link = link;
    reviews.put(result.info.id.clone(), open);
    Ok(result)
}

/// List the open review's images again and compare with the listing it was opened with. The
/// new listing is kept for next time; `Update` (opening it again with reload) uses it.
#[tauri::command]
pub async fn review_check_storage(app: AppHandle, core: tauri::State<'_, Core>, reviews: tauri::State<'_, Reviews>, op_id: String, id: String) -> Result<load::StorageChanges, String> {
    let (spec, sets, dir) = with(&reviews, &id, |o| {
        // Only a review without an image source needs its label sets to know where to look.
        let sets = if matches!(o.spec.images, load::ImageSource::None) { o.review.sets.clone() } else { Vec::new() };
        Ok((o.spec.clone(), sets, o.store.dir().to_path_buf()))
    })?;
    let before: load::Listed = std::fs::read(dir.join("listing.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let gcs = client(&core);
    let fresh = track(&app, &core, &op_id, |progress| async move { load::list_images(gcs.as_ref(), &spec, &sets, &progress).await.map_err(err) }).await?;
    let changes = load::StorageChanges::between(&before, &fresh);
    tauri::async_runtime::spawn_blocking(move || save_listing(&dir, &fresh)).await.map_err(err)?;
    Ok(changes)
}

/// Saved reviews, most recent first.
#[tauri::command]
pub fn review_list() -> Vec<store::ReviewInfo> {
    store::list(&root())
}

/// Delete a saved review: its edits and the versions written in it (not the label files).
#[tauri::command]
pub fn review_delete(reviews: tauri::State<'_, Reviews>, id: String) -> Result<(), String> {
    reviews.close(&id);
    store::delete(&root(), &id).map_err(err)
}

#[tauri::command]
pub fn review_close(reviews: tauri::State<'_, Reviews>, id: String) {
    reviews.close(&id);
}

#[tauri::command]
pub fn review_rename(reviews: tauri::State<'_, Reviews>, id: String, name: String) -> Result<(), String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("A review needs a name".into());
    }
    with(&reviews, &id, |r| {
        r.spec.name = name.clone();
        r.store.set_meta("name", &name).map_err(err)?;
        r.store.set_meta("spec", &serde_json::to_string(&r.spec).unwrap_or_default()).map_err(err)
    })
}

// ----- looking -----

#[tauri::command]
pub fn review_overview(reviews: tauri::State<'_, Reviews>, id: String) -> Result<stats::Overview, String> {
    with(&reviews, &id, |r| Ok(stats::overview(&r.review)))
}

/// The class table (all classes, with counts per set).
#[tauri::command]
pub fn review_categories(reviews: tauri::State<'_, Reviews>, id: String) -> Result<Vec<stats::CategoryRow>, String> {
    with(&reviews, &id, |r| Ok(stats::categories(&r.review)))
}

#[tauri::command]
pub fn review_query(reviews: tauri::State<'_, Reviews>, id: String, query: query::Query, offset: usize, limit: usize) -> Result<query::Page, String> {
    with(&reviews, &id, |r| {
        r.issues();
        Ok(query::page(&r.review, r.issues.as_ref(), &query, offset, limit))
    })
}

/// Image rows matching a query (for selecting all, or stepping through them in the viewer).
#[tauri::command]
pub fn review_select(reviews: tauri::State<'_, Reviews>, id: String, query: query::Query) -> Result<Vec<u32>, String> {
    with(&reviews, &id, |r| {
        r.issues();
        Ok(query::select(&r.review, r.issues.as_ref(), &query))
    })
}

#[derive(Serialize)]
pub struct ImageDetail {
    item: query::Item,
    issues: Vec<issues::ImageIssue>,
    /// Other frames of its video: (frame, row).
    sequence: Vec<(u32, u32)>,
    /// When the record matched several images: the candidates.
    candidates: Vec<String>,
    /// Per label set: the record's own fields (JSON object text), for the details panel.
    records: Vec<Option<String>>,
}

/// One image with all its labels, problems and record details (for the viewer).
#[tauri::command]
pub fn review_image(reviews: tauri::State<'_, Reviews>, id: String, index: u32, query: Option<query::Query>) -> Result<ImageDetail, String> {
    with(&reviews, &id, |r| {
        if index as usize >= r.review.images.len() {
            return Err("No such image".into());
        }
        let mut q = query.unwrap_or_default();
        q.max_anns = Some(q.max_anns.unwrap_or(20_000));
        r.issues();
        let found = r.issues.as_ref().unwrap();
        let item = query::item(&r.review, Some(found), index, &q, None);
        let image_issues = issues::for_image(&r.review, found, index);
        let key = &r.review.images[index as usize].key;
        let base = |p: &str| p.rsplit(['/', '\\']).next().unwrap_or(p).to_lowercase();
        let candidates = if r.review.images[index as usize].ambiguous { r.review.join.ambiguous.iter().find(|a| base(&a.record) == base(key)).map(|a| a.candidates.clone()).unwrap_or_default() } else { Vec::new() };
        let records = r.review.sets.iter().map(|s| s.rec_by_image.get(&index).and_then(|&rec| s.records[rec as usize].extra.as_deref().map(str::to_string))).collect();
        Ok(ImageDetail { item, issues: image_issues, sequence: query::sequence_of(&r.review, index), candidates, records })
    })
}

/// The labelled frames of a video row.
#[tauri::command]
pub fn review_frames(reviews: tauri::State<'_, Reviews>, id: String, video: u32, query: Option<query::Query>) -> Result<Vec<query::Item>, String> {
    with(&reviews, &id, |r| {
        r.issues();
        Ok(query::frames_of(&r.review, r.issues.as_ref(), video, &query.unwrap_or_default()))
    })
}

/// Problems found, with how many images each touches. `tiny_px`: the smallest box size.
#[tauri::command]
pub fn review_issues(reviews: tauri::State<'_, Reviews>, id: String, tiny_px: Option<f32>) -> Result<Vec<issues::IssueRow>, String> {
    with(&reviews, &id, |r| {
        if let Some(t) = tiny_px.filter(|t| t.is_finite() && *t >= 0.0) {
            if t != r.tiny_px {
                r.tiny_px = t;
                r.issues = None;
            }
        }
        Ok(r.issues().rows.clone())
    })
}

#[tauri::command]
pub fn review_map(reviews: tauri::State<'_, Reviews>, id: String) -> Result<stats::MapData, String> {
    with(&reviews, &id, |r| Ok(stats::map(&r.review)))
}

/// Link images to sites another way; returns how it linked and how many images.
#[tauri::command]
pub fn review_link_sites(reviews: tauri::State<'_, Reviews>, id: String, link: sites::SiteLink) -> Result<(sites::SiteLink, usize), String> {
    with(&reviews, &id, |r| {
        let (chosen, n) = sites::link(&mut r.review, &link);
        if let Some(s) = r.spec.sites.as_mut() {
            s.link = chosen.clone();
            r.store.set_meta("spec", &serde_json::to_string(&r.spec).unwrap_or_default()).map_err(err)?;
        }
        Ok((chosen, n))
    })
}

// ----- correcting -----

#[derive(Serialize)]
pub struct EditDone {
    /// What was done, undone or redone.
    label: String,
    can_undo: bool,
    can_redo: bool,
    edits: usize,
    labels: usize,
}

fn edit_done(r: &OpenReview, label: String) -> Result<EditDone, String> {
    let (applied, undone) = r.store.edit_counts().map_err(err)?;
    Ok(EditDone { label, can_undo: applied > 0, can_redo: undone > 0, edits: applied, labels: r.labels() })
}

/// Apply a correction (see `edits::Op`) and log it.
#[tauri::command]
pub fn review_edit(reviews: tauri::State<'_, Reviews>, id: String, op: edits::Op) -> Result<EditDone, String> {
    with(&reviews, &id, |r| {
        let inverse = edits::apply(&mut r.review, &op).map_err(err)?;
        let label = op.describe(&r.review);
        r.store.append(&edits::pinned(&op, &inverse), &inverse, &label).map_err(err)?;
        r.issues = None;
        edit_done(r, label)
    })
}

#[tauri::command]
pub fn review_undo(reviews: tauri::State<'_, Reviews>, id: String) -> Result<EditDone, String> {
    with(&reviews, &id, |r| {
        let (seq, inverse, label) = r.store.undo_target().map_err(err)?.ok_or("Nothing to undo")?;
        edits::apply(&mut r.review, &inverse).map_err(err)?;
        r.store.set_undone(seq, true).map_err(err)?;
        r.issues = None;
        edit_done(r, label)
    })
}

#[tauri::command]
pub fn review_redo(reviews: tauri::State<'_, Reviews>, id: String) -> Result<EditDone, String> {
    with(&reviews, &id, |r| {
        let (seq, op, label) = r.store.redo_target().map_err(err)?.ok_or("Nothing to redo")?;
        edits::apply(&mut r.review, &op).map_err(err)?;
        r.store.set_undone(seq, false).map_err(err)?;
        r.issues = None;
        edit_done(r, label)
    })
}

#[tauri::command]
pub fn review_history(reviews: tauri::State<'_, Reviews>, id: String, offset: usize, limit: usize) -> Result<Vec<store::EditRow>, String> {
    with(&reviews, &id, |r| r.store.history(offset, limit.min(500)).map_err(err))
}

/// The image's size as the viewer loaded it (upright), when the header wasn't read.
#[tauri::command]
pub fn review_set_dims(reviews: tauri::State<'_, Reviews>, id: String, index: u32, width: u32, height: u32) -> Result<(), String> {
    with(&reviews, &id, |r| {
        let Some(img) = r.review.images.get_mut(index as usize) else { return Err("No such image".into()) };
        if img.probe.is_some() || width == 0 || height == 0 {
            return Ok(());
        }
        let probe = review::Probe { width, height, orientation: 1, lat: None, lon: None };
        img.probe = Some(probe);
        let key = img.key.clone();
        r.store.save_probes(&[(key, probe)]).map_err(err)?;
        r.issues = None;
        Ok(())
    })
}

/// Read one image's header for the viewer, when its size isn't known (YOLO labels don't give it):
/// the size, EXIF turn and GPS position, kept with the review. None for videos, images not in
/// storage, and cold storage unless `allow_cold`.
#[tauri::command]
pub async fn review_probe_one(core: tauri::State<'_, Core>, reviews: tauri::State<'_, Reviews>, id: String, index: u32, allow_cold: Option<bool>) -> Result<Option<review::Probe>, String> {
    let open = reviews.get(&id)?;
    let (key, obj) = {
        let r = open.lock().unwrap();
        let Some(img) = r.review.images.get(index as usize) else { return Err("No such image".into()) };
        if img.probe.is_some() {
            return Ok(img.probe);
        }
        let Some(obj) = img.object.clone().filter(|_| img.kind == review::ImageKind::Still) else { return Ok(None) };
        (img.key.clone(), obj)
    };
    if !allow_cold.unwrap_or(false) && jetstream_transfer::thumbs::is_cold(obj.storage_class.as_deref()) {
        return Ok(None);
    }
    let client = core.client()?;
    let probe = review::probe::probe(&client, &obj).await.map_err(|e| format!("Couldn't read the picture's size: {e:#}"))?;
    let mut r = open.lock().unwrap();
    if let Some(i) = r.review.image_index(&key) {
        r.review.images[i as usize].probe = Some(probe);
    }
    r.store.save_probes(&[(key, probe)]).map_err(err)?;
    r.issues = None;
    Ok(Some(probe))
}

/// Read image headers (size, EXIF orientation, GPS) for images whose size isn't known, or all
/// with `all`; cold-storage images only with `allow_cold`. Emits "cloud-op-progress".
#[tauri::command]
pub async fn review_probe(app: AppHandle, core: tauri::State<'_, Core>, reviews: tauri::State<'_, Reviews>, op_id: String, id: String, all: Option<bool>, allow_cold: Option<bool>) -> Result<usize, String> {
    let open = reviews.get(&id)?;
    let wanted: Vec<(String, review::Obj)> = {
        let r = open.lock().unwrap();
        r.review
            .images
            .iter()
            .filter(|img| img.kind == review::ImageKind::Still && (all.unwrap_or(false) || img.probe.is_none()))
            .filter_map(|img| Some((img.key.clone(), img.object.clone()?)))
            .filter(|(_, o)| allow_cold.unwrap_or(false) || !jetstream_transfer::thumbs::is_cold(o.storage_class.as_deref()))
            .collect()
    };
    if wanted.is_empty() {
        return Ok(0);
    }
    let client = core.client()?;
    let found = track(&app, &core, &op_id, |progress| async move { Ok(review::probe::probe_many(&client, wanted, &progress).await) }).await?;
    let mut r = open.lock().unwrap();
    for (key, p) in &found {
        if let Some(i) = r.review.image_index(key) {
            r.review.images[i as usize].probe = Some(*p);
        }
    }
    r.store.save_probes(&found).map_err(err)?;
    r.issues = None;
    Ok(found.len())
}

// ----- scoring a model -----

#[tauri::command]
pub fn review_evaluate(reviews: tauri::State<'_, Reviews>, id: String, params: eval::EvalParams) -> Result<eval::EvalResult, String> {
    with(&reviews, &id, |r| {
        let result = eval::evaluate(&r.review, params).map_err(err)?;
        r.review.eval = Some(result.clone());
        Ok(result)
    })
}

// ----- versions and exports -----

#[derive(Serialize)]
pub struct VersionOut {
    #[serde(flatten)]
    row: store::VersionRow,
    /// Where it would be uploaded by default (beside the set's source in its bucket).
    upload_to: Option<String>,
    exists: bool,
}

fn version_out(r: &OpenReview, row: store::VersionRow) -> VersionOut {
    let name = std::path::Path::new(&row.path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let upload_to = r.review.sets.iter().find(|s| s.name == row.set_name).and_then(|s| export::default_upload(s, &name));
    let exists = std::path::Path::new(&row.path).exists();
    VersionOut { row, upload_to, exists }
}

/// Write a set with its corrections as a new version, kept with the review.
#[tauri::command]
pub async fn review_save_version(reviews: tauri::State<'_, Reviews>, id: String, request: serde_json::Value) -> Result<VersionOut, String> {
    let request: export::VersionRequest = serde_json::from_value(request).map_err(|e| format!("Invalid version options: {e}"))?;
    let open = reviews.get(&id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let r = open.lock().unwrap();
        let set = r.review.sets.get(request.set).ok_or("No such label set")?;
        let n = r.store.next_version(&set.name).map_err(err)?;
        let written = export::write_version(&r.review, &request, &r.store.versions_dir(), n).map_err(err)?;
        if written.no_size > 0 && written.images == 0 {
            let _ = std::fs::remove_dir_all(&written.path);
            return Err("No image's size is known, so pixel labels can't be written as YOLO. Read their sizes first (Overview › Read sizes).".to_string());
        }
        let row = store::VersionRow {
            id: 0,
            at: review::now_iso(),
            set_name: set.name.clone(),
            format: export::format_name(request.format).into(),
            path: written.path.display().to_string(),
            uploaded: None,
            edits: r.store.head().map_err(err)?,
            note: request.note.clone().filter(|n| !n.trim().is_empty()),
            images: written.images,
            labels: written.labels,
        };
        let vid = r.store.add_version(&row).map_err(err)?;
        let row = r.store.version(vid).map_err(err)?;
        Ok(version_out(&r, row))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn review_versions(reviews: tauri::State<'_, Reviews>, id: String) -> Result<Vec<VersionOut>, String> {
    with(&reviews, &id, |r| Ok(r.store.versions().map_err(err)?.into_iter().map(|v| version_out(r, v)).collect()))
}

/// Copy a version to a file (or, for YOLO, into a folder) on this computer.
#[tauri::command]
pub fn review_export_version(reviews: tauri::State<'_, Reviews>, id: String, version: i64, dest: String) -> Result<String, String> {
    with(&reviews, &id, |r| {
        let row = r.store.version(version).map_err(err)?;
        export::copy_to(std::path::Path::new(&row.path), std::path::Path::new(&dest)).map(|p| p.display().to_string()).map_err(err)
    })
}

/// Upload a version to gs:// (beside the original by default), never replacing anything.
/// Emits "cloud-op-progress".
#[tauri::command]
pub async fn review_upload_version(app: AppHandle, core: tauri::State<'_, Core>, reviews: tauri::State<'_, Reviews>, op_id: String, id: String, version: i64, dest: Option<String>) -> Result<String, String> {
    let open = reviews.get(&id)?;
    let (path, dest) = {
        let r = open.lock().unwrap();
        let row = r.store.version(version).map_err(err)?;
        let out = version_out(&r, row.clone());
        let dest = dest.filter(|d| !d.trim().is_empty()).or(out.upload_to).ok_or("Choose where in a bucket to upload it (gs://bucket/folder/)")?;
        (PathBuf::from(row.path), dest)
    };
    let client = core.client()?;
    let uri = track(&app, &core, &op_id, |progress| async move { export::upload(&client, &path, &dest, &progress).await.map_err(err) }).await?;
    let r = open.lock().unwrap();
    r.store.set_uploaded(version, &uri).map_err(err)?;
    Ok(uri)
}

fn write_text(dest: &str, text: &str) -> Result<String, String> {
    std::fs::write(dest, text).map_err(|e| format!("Couldn't write {dest}: {e}"))?;
    Ok(dest.to_string())
}

/// The edit log as CSV.
#[tauri::command]
pub fn review_export_edits(reviews: tauri::State<'_, Reviews>, id: String, dest: String) -> Result<String, String> {
    with(&reviews, &id, |r| write_text(&dest, &export::edits_csv(&r.store.log().map_err(err)?)))
}

/// The images matching a query as CSV (state, labels per set, problems).
#[tauri::command]
pub fn review_export_images(reviews: tauri::State<'_, Reviews>, id: String, query: query::Query, dest: String) -> Result<String, String> {
    with(&reviews, &id, |r| {
        r.issues();
        let rows = query::select(&r.review, r.issues.as_ref(), &query);
        write_text(&dest, &export::images_csv(&r.review, r.issues.as_ref(), &rows))
    })
}

/// The images matching a query as an image catalog (JSON, the Catalogs view's format).
#[tauri::command]
pub fn review_export_catalog(reviews: tauri::State<'_, Reviews>, id: String, query: query::Query, dest: String) -> Result<String, String> {
    with(&reviews, &id, |r| {
        r.issues();
        let rows = query::select(&r.review, r.issues.as_ref(), &query);
        let value = export::subset_catalog(&r.review, &rows);
        write_text(&dest, &serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?)
    })
}

/// Save a report (HTML made by the app) and open it.
#[tauri::command]
pub fn review_write_report(app: AppHandle, dest: String, html: String, open: Option<bool>) -> Result<String, String> {
    write_text(&dest, &html)?;
    if open.unwrap_or(true) {
        use tauri_plugin_opener::OpenerExt;
        let _ = app.opener().open_path(dest.clone(), None::<&str>);
    }
    Ok(dest)
}

/// Show a review's folder (versions and its database) in the file manager.
#[tauri::command]
pub fn review_reveal(app: AppHandle, id: String, version: Option<String>) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let dir = root().join(&id);
    if !dir.is_dir() {
        return Err("That review is gone".into());
    }
    let target = version.map(PathBuf::from).filter(|p| p.starts_with(&dir) && p.exists()).unwrap_or_else(|| dir.join("versions"));
    app.opener().reveal_item_in_dir(&target).map_err(|e| e.to_string())
}

// ----- the jsmedia scheme: images and videos streamed from Cloud Storage -----

/// Largest piece sent per request (the player asks for the next one).
const CHUNK: u64 = 4 * 1024 * 1024;
/// Images read whole (no Range header) up to this size.
const WHOLE_IMAGE: u64 = 64 * 1024 * 1024;

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "mpg" | "mpeg" => "video/mpeg",
        "jpg" | "jpeg" | "jpe" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        _ => "application/octet-stream",
    }
}

type MediaResponse = tauri::http::Response<Vec<u8>>;

fn plain(status: u16, text: &str) -> MediaResponse {
    tauri::http::Response::builder().status(status).header("Access-Control-Allow-Origin", "*").header("Content-Type", "text/plain").body(text.as_bytes().to_vec()).unwrap()
}

/// `jsmedia://localhost/<bucket>/<object>?size=&gen=&sc=&cold=1` (Windows:
/// `http://jsmedia.localhost/...`): answers Range requests with 206 and a piece of the object.
async fn media(app: &AppHandle, request: &tauri::http::Request<Vec<u8>>) -> MediaResponse {
    let uri = request.uri();
    let path = uri.path().trim_start_matches('/');
    let Some((bucket, object)) = path.split_once('/') else { return plain(400, "expected /bucket/object") };
    let (bucket, object) = (percent_decode(bucket), percent_decode(object));
    let params: HashMap<String, String> = uri.query().unwrap_or("").split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), percent_decode(v))).collect();
    let generation = params.get("gen").filter(|g| !g.is_empty()).cloned();
    let class = params.get("sc").cloned();
    if jetstream_transfer::thumbs::is_cold(class.as_deref()) && params.get("cold").map(String::as_str) != Some("1") {
        return plain(403, "cold storage: open it on purpose");
    }
    let core = app.state::<Core>();
    let Ok(client) = core.client() else { return plain(401, "not signed in") };
    let mut size: u64 = params.get("size").and_then(|s| s.parse().ok()).unwrap_or(0);
    if size == 0 {
        match client.get_object_raw(&bucket, &object).await {
            Ok(Some(meta)) => size = meta.get("size").and_then(|s| s.as_str()).and_then(|s| s.parse().ok()).unwrap_or(0),
            Ok(None) => return plain(404, "not found"),
            Err(e) => return plain(502, &e.to_string()),
        }
    }
    if size == 0 {
        return tauri::http::Response::builder().status(200).header("Access-Control-Allow-Origin", "*").header("Content-Type", content_type(&object)).body(Vec::new()).unwrap();
    }
    let range = request.headers().get("range").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("bytes=")).map(|r| {
        let (a, b) = r.split_once('-').unwrap_or((r, ""));
        (a.trim().parse::<u64>().ok(), b.trim().parse::<u64>().ok())
    });
    let (start, end, partial) = match range {
        Some((Some(a), b)) => (a, b.unwrap_or(u64::MAX).min(a.saturating_add(CHUNK) - 1).min(size - 1), true),
        // bytes=-N: the last N bytes.
        Some((None, Some(n))) => (size.saturating_sub(n), size - 1, true),
        _ if size <= WHOLE_IMAGE && !review::is_video_name(&object) => (0, size - 1, false),
        _ => (0, (CHUNK - 1).min(size - 1), true),
    };
    if start >= size || start > end {
        return tauri::http::Response::builder().status(416).header("Access-Control-Allow-Origin", "*").header("Content-Range", format!("bytes */{size}")).body(Vec::new()).unwrap();
    }
    let data = match client.download_range(&bucket, &object, generation.as_deref(), start, end).await {
        Ok(d) => d,
        Err(e) => return plain(502, &e.to_string()),
    };
    let mut response = tauri::http::Response::builder()
        .header("Access-Control-Allow-Origin", "*")
        .header("Content-Type", content_type(&object))
        .header("Accept-Ranges", "bytes")
        .header("Cache-Control", "private, max-age=3600")
        .header("Content-Length", data.len().to_string());
    response = if partial { response.status(206).header("Content-Range", format!("bytes {start}-{}/{size}", start + data.len() as u64 - 1)) } else { response.status(200) };
    response.body(data).unwrap()
}

/// Register as an asynchronous URI scheme protocol.
pub fn media_protocol(app: &AppHandle, request: tauri::http::Request<Vec<u8>>, responder: tauri::UriSchemeResponder) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        responder.respond(media(&app, &request).await);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_paths() {
        assert_eq!(percent_decode("survey%2Fa%20b.jpg"), "survey/a b.jpg");
        assert_eq!(percent_decode("caf%C3%A9.png"), "café.png");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(content_type("x/CLIP.MP4"), "video/mp4");
    }
}
