//! A review on disk: `reviews/<id>/review.sqlite` holds what it was opened from, the edit log,
//! image sizes read from headers, and the versions written; `reviews/<id>/versions/` holds the
//! version files. Nothing here touches the original label files.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::edits::{self, Op};
use super::{now_iso, Probe, Review};

/// A saved review, for the list of recent reviews.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReviewInfo {
    pub id: String,
    pub name: String,
    pub created: String,
    pub updated: String,
    /// What it was opened from, in a few words.
    pub sources: String,
    /// The same sources reopen the same review.
    pub fingerprint: String,
    pub images: usize,
    pub labels: usize,
    pub edits: usize,
    pub versions: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct EditRow {
    pub seq: i64,
    pub at: String,
    pub label: String,
    pub undone: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VersionRow {
    pub id: i64,
    pub at: String,
    pub set_name: String,
    /// coco, kwcoco, coco_results or yolo.
    pub format: String,
    /// The file or folder written.
    pub path: String,
    /// Where it was uploaded (gs://), if it was.
    pub uploaded: Option<String>,
    /// The edit log position it includes.
    pub edits: i64,
    pub note: Option<String>,
    pub images: usize,
    pub labels: usize,
}

pub struct Store {
    conn: Connection,
    dir: PathBuf,
    id: String,
}

/// Where reviews live under the app's data folder.
pub fn reviews_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("reviews")
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn new_id() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("r{secs:x}-{:04x}", rand::random::<u16>())
}

impl Store {
    /// A new review folder.
    pub fn create(root: &Path, name: &str, spec: &str, sources: &str, fingerprint: &str) -> Result<Self> {
        let id = new_id();
        let store = Self::open_dir(root.join(&id), id)?;
        let now = now_iso();
        for (k, v) in [("name", name), ("spec", spec), ("sources", sources), ("fingerprint", fingerprint), ("created", &now), ("updated", &now)] {
            store.set_meta(k, v)?;
        }
        Ok(store)
    }

    pub fn open(root: &Path, id: &str) -> Result<Self> {
        if !valid_id(id) {
            bail!("Not a review id: {id}");
        }
        let dir = root.join(id);
        if !dir.join("review.sqlite").is_file() {
            bail!("That review is gone (it may have been deleted)");
        }
        Self::open_dir(dir, id.to_string())
    }

    fn open_dir(dir: PathBuf, id: String) -> Result<Self> {
        std::fs::create_dir_all(dir.join("versions")).with_context(|| format!("could not create {}", dir.display()))?;
        let conn = Connection::open(dir.join("review.sqlite")).with_context(|| format!("could not open the review in {}", dir.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA busy_timeout=5000;
             CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS edits (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                at TEXT NOT NULL,
                label TEXT NOT NULL,
                op TEXT NOT NULL,
                inverse TEXT NOT NULL,
                undone INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS probes (
                key TEXT PRIMARY KEY,
                width INTEGER NOT NULL,
                height INTEGER NOT NULL,
                orientation INTEGER NOT NULL,
                lat REAL,
                lon REAL
             );
             CREATE TABLE IF NOT EXISTS versions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                at TEXT NOT NULL,
                set_name TEXT NOT NULL,
                format TEXT NOT NULL,
                path TEXT NOT NULL,
                uploaded TEXT,
                edits INTEGER NOT NULL,
                note TEXT,
                images INTEGER NOT NULL DEFAULT 0,
                labels INTEGER NOT NULL DEFAULT 0
             );",
        )?;
        Ok(Self { conn, dir, id })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn versions_dir(&self) -> PathBuf {
        self.dir.join("versions")
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute("INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![key, value])?;
        Ok(())
    }

    /// The spec it was opened from (JSON).
    pub fn spec(&self) -> Result<String> {
        self.meta("spec")?.context("The review has no sources saved")
    }

    /// Record the counts shown in the list of reviews.
    pub fn touch(&self, images: usize, labels: usize) -> Result<()> {
        self.set_meta("updated", &now_iso())?;
        self.set_meta("images", &images.to_string())?;
        self.set_meta("labels", &labels.to_string())
    }

    pub fn info(&self) -> Result<ReviewInfo> {
        let get = |k: &str| -> Result<String> { Ok(self.meta(k)?.unwrap_or_default()) };
        let (edits, _) = self.edit_counts()?;
        let versions: i64 = self.conn.query_row("SELECT COUNT(*) FROM versions", [], |r| r.get(0))?;
        Ok(ReviewInfo {
            id: self.id.clone(),
            name: get("name")?,
            created: get("created")?,
            updated: get("updated")?,
            sources: get("sources")?,
            fingerprint: get("fingerprint")?,
            images: get("images")?.parse().unwrap_or(0),
            labels: get("labels")?.parse().unwrap_or(0),
            edits,
            versions: versions as usize,
        })
    }

    // ----- the edit log -----

    /// Log an applied edit. Edits that were undone can't be redone after a new one.
    pub fn append(&mut self, op: &Op, inverse: &Op, label: &str) -> Result<i64> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM edits WHERE undone = 1", [])?;
        tx.execute("INSERT INTO edits (at, label, op, inverse) VALUES (?1, ?2, ?3, ?4)", params![now_iso(), label, serde_json::to_string(op)?, serde_json::to_string(inverse)?])?;
        let seq = tx.last_insert_rowid();
        tx.execute("INSERT INTO meta (key, value) VALUES ('updated', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [now_iso()])?;
        tx.commit()?;
        Ok(seq)
    }

    /// The edits in effect, oldest first (to replay onto a freshly opened review).
    pub fn applied(&self) -> Result<Vec<(i64, Op)>> {
        let mut stmt = self.conn.prepare("SELECT seq, op FROM edits WHERE undone = 0 ORDER BY seq")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (seq, text) = row?;
            out.push((seq, serde_json::from_str(&text).with_context(|| format!("edit {seq} can't be read"))?));
        }
        Ok(out)
    }

    /// The newest edit in effect and how to undo it.
    pub fn undo_target(&self) -> Result<Option<(i64, Op, String)>> {
        let row: Option<(i64, String, String)> = self.conn.query_row("SELECT seq, inverse, label FROM edits WHERE undone = 0 ORDER BY seq DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        row.map(|(seq, text, label)| Ok((seq, serde_json::from_str(&text)?, label))).transpose()
    }

    /// The oldest undone edit (to redo).
    pub fn redo_target(&self) -> Result<Option<(i64, Op, String)>> {
        let row: Option<(i64, String, String)> = self.conn.query_row("SELECT seq, op, label FROM edits WHERE undone = 1 ORDER BY seq LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        row.map(|(seq, text, label)| Ok((seq, serde_json::from_str(&text)?, label))).transpose()
    }

    pub fn set_undone(&self, seq: i64, undone: bool) -> Result<()> {
        self.conn.execute("UPDATE edits SET undone = ?1 WHERE seq = ?2", params![undone as i64, seq])?;
        Ok(())
    }

    /// (in effect, undone).
    pub fn edit_counts(&self) -> Result<(usize, usize)> {
        let (a, u): (i64, i64) = self.conn.query_row("SELECT COALESCE(SUM(undone = 0), 0), COALESCE(SUM(undone = 1), 0) FROM edits", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok((a as usize, u as usize))
    }

    /// The position of the newest edit in effect (0: none).
    pub fn head(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM edits WHERE undone = 0", [], |r| r.get(0))?)
    }

    /// Newest first.
    pub fn history(&self, offset: usize, limit: usize) -> Result<Vec<EditRow>> {
        let mut stmt = self.conn.prepare("SELECT seq, at, label, undone FROM edits ORDER BY seq DESC LIMIT ?1 OFFSET ?2")?;
        let rows = stmt.query_map(params![limit as i64, offset as i64], |r| Ok(EditRow { seq: r.get(0)?, at: r.get(1)?, label: r.get(2)?, undone: r.get::<_, i64>(3)? != 0 }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every edit in effect with its operation (JSON), oldest first, for the edit log export.
    pub fn log(&self) -> Result<Vec<(EditRow, String)>> {
        let mut stmt = self.conn.prepare("SELECT seq, at, label, undone, op FROM edits WHERE undone = 0 ORDER BY seq")?;
        let rows = stmt.query_map([], |r| Ok((EditRow { seq: r.get(0)?, at: r.get(1)?, label: r.get(2)?, undone: false }, r.get::<_, String>(4)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ----- image headers -----

    pub fn save_probes(&mut self, probes: &[(String, Probe)]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare("INSERT OR REPLACE INTO probes (key, width, height, orientation, lat, lon) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
            for (key, p) in probes {
                stmt.execute(params![key, p.width, p.height, p.orientation, p.lat, p.lon])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn probes(&self) -> Result<HashMap<String, Probe>> {
        let mut stmt = self.conn.prepare("SELECT key, width, height, orientation, lat, lon FROM probes")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, Probe { width: r.get(1)?, height: r.get(2)?, orientation: r.get(3)?, lat: r.get(4)?, lon: r.get(5)? })))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ----- versions -----

    /// The next version number for a set (1, 2, ...).
    pub fn next_version(&self, set_name: &str) -> Result<u32> {
        let n: i64 = self.conn.query_row("SELECT COUNT(*) FROM versions WHERE set_name = ?1", [set_name], |r| r.get(0))?;
        Ok(n as u32 + 1)
    }

    pub fn add_version(&self, v: &VersionRow) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO versions (at, set_name, format, path, uploaded, edits, note, images, labels) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![v.at, v.set_name, v.format, v.path, v.uploaded, v.edits, v.note, v.images as i64, v.labels as i64],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn versions(&self) -> Result<Vec<VersionRow>> {
        let mut stmt = self.conn.prepare("SELECT id, at, set_name, format, path, uploaded, edits, note, images, labels FROM versions ORDER BY id DESC")?;
        let rows = stmt.query_map([], |r| {
            Ok(VersionRow {
                id: r.get(0)?,
                at: r.get(1)?,
                set_name: r.get(2)?,
                format: r.get(3)?,
                path: r.get(4)?,
                uploaded: r.get(5)?,
                edits: r.get(6)?,
                note: r.get(7)?,
                images: r.get::<_, i64>(8)? as usize,
                labels: r.get::<_, i64>(9)? as usize,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn version(&self, id: i64) -> Result<VersionRow> {
        self.versions()?.into_iter().find(|v| v.id == id).context("No such version")
    }

    pub fn set_uploaded(&self, id: i64, uri: &str) -> Result<()> {
        self.conn.execute("UPDATE versions SET uploaded = ?1 WHERE id = ?2", params![uri, id])?;
        Ok(())
    }
}

/// Replay the edit log onto a freshly opened review. Edits that no longer apply (the sources
/// changed) are skipped and counted.
pub fn replay(review: &mut Review, store: &Store) -> Result<(usize, Vec<String>)> {
    let mut applied = 0;
    let mut failed = Vec::new();
    for (seq, op) in store.applied()? {
        match edits::apply(review, &op) {
            Ok(_) => applied += 1,
            Err(e) => failed.push(format!("Edit {seq} no longer applies: {e:#}")),
        }
    }
    review.reindex();
    Ok((applied, failed))
}

/// Saved reviews, most recently changed first.
pub fn list(root: &Path) -> Vec<ReviewInfo> {
    let Ok(dirs) = std::fs::read_dir(root) else { return Vec::new() };
    let mut out: Vec<ReviewInfo> = dirs
        .flatten()
        .filter_map(|d| {
            let id = d.file_name().to_string_lossy().to_string();
            Store::open(root, &id).and_then(|s| s.info()).ok()
        })
        .collect();
    out.sort_by(|a, b| b.updated.cmp(&a.updated));
    out
}

/// A review already made from the same sources (one review per dataset).
pub fn find(root: &Path, fingerprint: &str) -> Option<ReviewInfo> {
    list(root).into_iter().find(|r| r.fingerprint == fingerprint)
}

/// Delete a review and its versions.
pub fn delete(root: &Path, id: &str) -> Result<()> {
    if !valid_id(id) {
        bail!("Not a review id: {id}");
    }
    let dir = root.join(id);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).with_context(|| format!("could not delete {}", dir.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::{edits, fixtures, Status};

    #[test]
    fn log_undo_redo_and_replay() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut store = Store::create(root, "Survey", "{}", "gt.json", "fp1").unwrap();
        let mut review = fixtures::review_with_preds();
        let key = review.images[0].key.clone();
        let fish = 0u32;

        let op = edits::Op::AddAnn { set: 0, image: key.clone(), id: None, category: fish, bbox: Some([1.0, 1.0, 2.0, 2.0]), poly: None, score: None };
        let inv = edits::apply(&mut review, &op).unwrap();
        store.append(&edits::pinned(&op, &inv), &inv, &op.describe(&review)).unwrap();
        let op2 = edits::Op::SetState { images: vec![key.clone()], status: Some(Status::Reviewed), add_tags: vec![], remove_tags: vec![], note: None };
        let inv2 = edits::apply(&mut review, &op2).unwrap();
        store.append(&op2, &inv2, "reviewed").unwrap();
        assert_eq!(store.edit_counts().unwrap(), (2, 0));

        // Undo the state change.
        let (seq, undo, _) = store.undo_target().unwrap().unwrap();
        edits::apply(&mut review, &undo).unwrap();
        store.set_undone(seq, true).unwrap();
        assert_eq!(review.states[0].status, Status::Unreviewed);
        assert_eq!(store.redo_target().unwrap().unwrap().0, seq);

        // A fresh review from the same sources gets the add back, not the undone state.
        let mut fresh = fixtures::review_with_preds();
        let (n, failed) = replay(&mut fresh, &store).unwrap();
        assert_eq!((n, failed.len()), (1, 0));
        assert_eq!(fresh.sets[0].on_image(0).count(), 3);
        assert_eq!(fresh.states[0].status, Status::Unreviewed);

        // A new edit drops the redo tail.
        store.append(&edits::Op::Noop, &edits::Op::Noop, "noop").unwrap();
        assert!(store.redo_target().unwrap().is_none());
        assert_eq!(store.history(0, 10).unwrap().len(), 2);

        store.save_probes(&[(key.clone(), Probe { width: 4, height: 3, orientation: 6, lat: Some(1.5), lon: None })]).unwrap();
        assert_eq!(store.probes().unwrap()[&key].orientation, 6);

        let n = store.next_version("gt").unwrap();
        let id = store.add_version(&VersionRow { at: now_iso(), set_name: "gt".into(), format: "coco".into(), path: "x".into(), edits: store.head().unwrap(), images: 2, labels: 4, ..Default::default() }).unwrap();
        store.set_uploaded(id, "gs://b/x").unwrap();
        assert_eq!((n, store.next_version("gt").unwrap()), (1, 2));
        assert_eq!(store.version(id).unwrap().uploaded.as_deref(), Some("gs://b/x"));

        store.touch(2, 4).unwrap();
        let listed = list(root);
        assert_eq!(listed.len(), 1);
        assert_eq!((listed[0].name.as_str(), listed[0].images, listed[0].edits, listed[0].versions), ("Survey", 2, 2, 1));
        assert_eq!(find(root, "fp1").unwrap().id, store.id());
        let id = store.id().to_string();
        drop(store);
        assert!(Store::open(root, "../etc").is_err());
        delete(root, &id).unwrap();
        assert!(list(root).is_empty());
    }
}
