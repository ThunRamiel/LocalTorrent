//! Metadata store (contracts.md §11, §11.1). SQLite holds metadata only, never
//! downloaded data.
//!
//! Persistence assumptions:
//! - One process owns the DB; one connection behind a `Mutex`, so every method is
//!   atomic relative to other callers of the same `Store`.
//! - WAL + `synchronous=FULL`: a method that returned `Ok` survives a crash or power
//!   loss. Dropping the `Store` without an explicit close loses nothing.
//! - The user's DB is never deleted, truncated or downgraded: a corrupt file or a
//!   newer schema is reported as `storage.io` and left as is.
//! - `upsert_torrent` keeps `added_at`, `uploaded`, `downloaded` and `seeding_secs` of an
//!   existing row; lifetime counters change only through `add_transfer` and `add_seeding_secs`.

use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use rusqlite::{Connection, ErrorCode, OptionalExtension, Row, TransactionBehavior, params};

use crate::api::{
    EngineError, FileIndex, QuarantineEntry, QuarantineId, Settings, StorageError, TorrentId,
};

const SCHEMA_VERSION: i64 = 2;

/// v2 (E8): per-file layer statuses and detected type of a scan, JSON, so a stored
/// `SecurityReport` can be shown again without rescanning.
const SCHEMA_V2: &str = "ALTER TABLE scans ADD COLUMN layers TEXT NOT NULL DEFAULT '{}';";

const SCHEMA_V1: &str = "
CREATE TABLE torrents (
  id            TEXT PRIMARY KEY,
  name          TEXT NOT NULL,
  metainfo      BLOB,
  magnet        TEXT,
  save_path     TEXT NOT NULL,
  desired_state TEXT NOT NULL CHECK (desired_state IN ('running','paused','completed')),
  only_files    TEXT,
  queue_pos     INTEGER,
  added_at      INTEGER NOT NULL,
  completed_at  INTEGER,
  uploaded      INTEGER NOT NULL DEFAULT 0,
  downloaded    INTEGER NOT NULL DEFAULT 0,
  seed_ratio    REAL,
  seed_minutes  INTEGER,
  seeding_secs  INTEGER NOT NULL DEFAULT 0,
  owns_files    INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE scans (
  id INTEGER PRIMARY KEY, torrent_id TEXT NOT NULL REFERENCES torrents(id) ON DELETE CASCADE,
  file_path TEXT NOT NULL, sha256 TEXT, verdict TEXT NOT NULL,
  findings TEXT NOT NULL,
  engines TEXT NOT NULL,
  scanned_at INTEGER NOT NULL
);
CREATE TABLE quarantine (
  id INTEGER PRIMARY KEY, torrent_id TEXT, original_path TEXT NOT NULL,
  sha256 TEXT NOT NULL, reason TEXT NOT NULL, created_at INTEGER NOT NULL, restored_at INTEGER
);
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesiredState {
    Running,
    Paused,
    Completed,
}

impl DesiredState {
    fn as_sql(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Completed => "completed",
        }
    }

    fn from_sql(s: &str) -> Option<Self> {
        match s {
            "running" => Some(Self::Running),
            "paused" => Some(Self::Paused),
            "completed" => Some(Self::Completed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StoredTorrent {
    pub id: TorrentId,
    pub name: String,
    pub metainfo: Option<Vec<u8>>,
    pub magnet: Option<String>,
    pub save_path: PathBuf,
    pub desired_state: DesiredState,
    pub only_files: Option<Vec<FileIndex>>,
    pub owns_files: bool,
    pub added_at: i64,
    pub completed_at: Option<i64>,
    pub uploaded: u64,
    pub downloaded: u64,
    /// Position in the download/seed queue (E7). `None` = end of the queue.
    pub queue_pos: Option<u32>,
    /// Per-torrent seeding goals (E7). `None` = the global setting.
    pub seed_ratio: Option<f64>,
    pub seed_minutes: Option<u32>,
    /// Lifetime seconds spent seeding; changes only through `add_seeding_secs`.
    pub seeding_secs: u64,
}

pub struct Store {
    conn: Mutex<Connection>,
}

fn io_err(msg: impl Into<String>) -> EngineError {
    StorageError::Io(msg.into()).into()
}

fn map_err(e: rusqlite::Error) -> EngineError {
    let storage = match e.sqlite_error_code() {
        Some(ErrorCode::DiskFull) => StorageError::DiskFull,
        Some(ErrorCode::ReadOnly | ErrorCode::PermissionDenied) => StorageError::PermissionDenied,
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => StorageError::FileLocked,
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => StorageError::Io(format!(
            "database is corrupt or not a SQLite file; it was left untouched: {e}"
        )),
        _ => StorageError::Io(format!("sqlite: {e}")),
    };
    storage.into()
}

/// SQLite INTEGER is i64; lifetime byte counters saturate instead of wrapping.
fn to_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn only_files_json(files: Option<&[FileIndex]>) -> Option<String> {
    // Serializing a slice of u32 cannot fail.
    files.map(|f| serde_json::to_string(f).expect("u32 slice serializes"))
}

/// Overlays `stored` onto `defaults`, keeping only keys `defaults` knows (unknown
/// fields are dropped) and recursing into nested objects.
fn merge(defaults: &mut serde_json::Value, stored: serde_json::Value) {
    match (defaults, stored) {
        (serde_json::Value::Object(d), serde_json::Value::Object(s)) => {
            for (k, v) in s {
                if let Some(slot) = d.get_mut(&k) {
                    merge(slot, v);
                }
            }
        }
        (slot, v) => *slot = v,
    }
}

/// Tolerant decode: each top-level field falls back to its default when missing,
/// unknown, or of the wrong type. Garbage JSON yields `defaults`.
fn decode_settings(raw: &str, defaults: &Settings) -> Settings {
    let base = serde_json::to_value(defaults).expect("Settings serializes");
    let stored = match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(serde_json::Value::Object(o)) => o,
        _ => {
            tracing::warn!("stored settings are not a JSON object; using defaults");
            return defaults.clone();
        }
    };
    let mut acc = base;
    for (k, v) in stored {
        let mut trial = acc.clone();
        merge(&mut trial, serde_json::json!({ k.clone(): v }));
        if serde_json::from_value::<Settings>(trial.clone()).is_ok() {
            acc = trial;
        } else {
            tracing::warn!(field = %k, "invalid stored setting; using default");
        }
    }
    serde_json::from_value(acc).unwrap_or_else(|_| defaults.clone())
}

fn row_to_torrent(r: &Row<'_>) -> Result<StoredTorrent, EngineError> {
    let raw_id: String = r.get("id").map_err(map_err)?;
    let bad = |what: &str| io_err(format!("torrents row {raw_id:?}: invalid {what}"));
    let id = TorrentId::parse(&raw_id).map_err(|_| bad("id"))?;
    let state: String = r.get("desired_state").map_err(map_err)?;
    let only_files: Option<String> = r.get("only_files").map_err(map_err)?;
    let only_files = only_files
        .map(|j| serde_json::from_str::<Vec<FileIndex>>(&j))
        .transpose()
        .map_err(|_| bad("only_files"))?;
    let counter = |col: &str| -> Result<u64, EngineError> {
        let v: i64 = r.get(col).map_err(map_err)?;
        u64::try_from(v).map_err(|_| bad(col))
    };
    Ok(StoredTorrent {
        name: r.get("name").map_err(map_err)?,
        metainfo: r.get("metainfo").map_err(map_err)?,
        magnet: r.get("magnet").map_err(map_err)?,
        save_path: PathBuf::from(r.get::<_, String>("save_path").map_err(map_err)?),
        desired_state: DesiredState::from_sql(&state).ok_or_else(|| bad("desired_state"))?,
        only_files,
        owns_files: r.get::<_, i64>("owns_files").map_err(map_err)? != 0,
        added_at: r.get("added_at").map_err(map_err)?,
        completed_at: r.get("completed_at").map_err(map_err)?,
        uploaded: counter("uploaded")?,
        downloaded: counter("downloaded")?,
        queue_pos: r
            .get::<_, Option<i64>>("queue_pos")
            .map_err(map_err)?
            .map(|v| u32::try_from(v).map_err(|_| bad("queue_pos")))
            .transpose()?,
        seed_ratio: r.get("seed_ratio").map_err(map_err)?,
        seed_minutes: r
            .get::<_, Option<i64>>("seed_minutes")
            .map_err(map_err)?
            .map(|v| u32::try_from(v).map_err(|_| bad("seed_minutes")))
            .transpose()?,
        seeding_secs: counter("seeding_secs")?,
        id,
    })
}

impl Store {
    pub fn open(path: &Path) -> Result<Store, EngineError> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| StorageError::from(&e))?;
        }
        // Open with std first so OS errors (access denied, sharing violation) map to
        // precise codes; SQLite reports them all as CANTOPEN. Does not truncate.
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|e| StorageError::from(&e))?;

        let mut conn = Connection::open(path).map_err(map_err)?;
        // One app instance per DB: the lock taken by the first write below is held until the
        // connection closes, so a second instance fails with `storage.file_locked`.
        conn.execute_batch("PRAGMA locking_mode=EXCLUSIVE;")
            .map_err(map_err)?;
        let mode: String = conn
            .query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))
            .map_err(map_err)?;
        conn.execute_batch("PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;")
            .map_err(map_err)?;
        let sync: i64 = conn
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .map_err(map_err)?;
        let fk: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .map_err(map_err)?;
        if !mode.eq_ignore_ascii_case("wal") || sync != 2 || fk != 1 {
            return Err(io_err(format!(
                "sqlite pragmas not applied (journal_mode={mode}, synchronous={sync}, foreign_keys={fk})"
            )));
        }

        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_err)?;
        let version: i64 = tx
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(map_err)?;
        if version > SCHEMA_VERSION {
            return Err(io_err(format!(
                "database schema v{version} is newer than this app supports (v{SCHEMA_VERSION}); update LocalTorrent"
            )));
        }
        if version < 1 {
            tx.execute_batch(SCHEMA_V1).map_err(map_err)?;
        }
        if version < 2 {
            tx.execute_batch(SCHEMA_V2).map_err(map_err)?;
        }
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)
            .map_err(map_err)?;
        tx.commit().map_err(map_err)?;

        Ok(Store {
            conn: Mutex::new(conn),
        })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock cannot leave a half-applied statement:
        // SQLite rolls back an unfinished transaction, so the connection stays usable.
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Runs an UPDATE on one torrent; zero affected rows means it does not exist.
    fn update_one(
        &self,
        id: &TorrentId,
        sql: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> Result<(), EngineError> {
        let n = self.conn().execute(sql, args).map_err(map_err)?;
        if n == 0 {
            return Err(EngineError::NotFound(id.clone()));
        }
        Ok(())
    }

    /// Deviation from §11.1: takes `defaults` because `Settings` has no `Default`
    /// (`download_dir` is machine-specific). Missing, unknown or invalid fields fall
    /// back to `defaults`. `None` means nothing was ever saved.
    pub fn load_settings(&self, defaults: &Settings) -> Result<Option<Settings>, EngineError> {
        let raw: Option<String> = self
            .conn()
            .query_row(
                "SELECT value FROM settings WHERE key = 'settings'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(map_err)?;
        Ok(raw.map(|r| decode_settings(&r, defaults)))
    }

    pub fn save_settings(&self, s: &Settings) -> Result<(), EngineError> {
        let json = serde_json::to_string(s).map_err(|e| EngineError::Internal(e.to_string()))?;
        self.conn()
            .execute(
                "INSERT INTO settings (key, value) VALUES ('settings', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [json],
            )
            .map_err(map_err)?;
        Ok(())
    }

    /// Ordered by `added_at`. A row that fails validation is an error (not skipped),
    /// so a broken DB is reported instead of torrents silently disappearing.
    pub fn torrents(&self) -> Result<Vec<StoredTorrent>, EngineError> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare("SELECT * FROM torrents ORDER BY added_at, id")
            .map_err(map_err)?;
        let mut rows = stmt.query([]).map_err(map_err)?;
        let mut out = Vec::new();
        while let Some(r) = rows.next().map_err(map_err)? {
            out.push(row_to_torrent(r)?);
        }
        Ok(out)
    }

    /// Inserts, or updates an existing row while keeping its `added_at`, `uploaded`,
    /// `downloaded` and `seeding_secs` (lifetime counters move only via their `add_*` methods).
    pub fn upsert_torrent(&self, t: &StoredTorrent) -> Result<(), EngineError> {
        self.conn()
            .execute(
                "INSERT INTO torrents (id, name, metainfo, magnet, save_path, desired_state,
                   only_files, owns_files, added_at, completed_at, uploaded, downloaded,
                   queue_pos, seed_ratio, seed_minutes, seeding_secs)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                 ON CONFLICT(id) DO UPDATE SET
                   name = excluded.name, metainfo = excluded.metainfo, magnet = excluded.magnet,
                   save_path = excluded.save_path, desired_state = excluded.desired_state,
                   only_files = excluded.only_files, owns_files = excluded.owns_files,
                   completed_at = excluded.completed_at, queue_pos = excluded.queue_pos,
                   seed_ratio = excluded.seed_ratio, seed_minutes = excluded.seed_minutes",
                params![
                    t.id.as_str(),
                    t.name,
                    t.metainfo,
                    t.magnet,
                    path_to_sql(&t.save_path)?,
                    t.desired_state.as_sql(),
                    only_files_json(t.only_files.as_deref()),
                    t.owns_files,
                    t.added_at,
                    t.completed_at,
                    to_i64(t.uploaded),
                    to_i64(t.downloaded),
                    t.queue_pos,
                    t.seed_ratio,
                    t.seed_minutes,
                    to_i64(t.seeding_secs),
                ],
            )
            .map_err(map_err)?;
        Ok(())
    }

    pub fn set_desired_state(&self, id: &TorrentId, s: DesiredState) -> Result<(), EngineError> {
        self.update_one(
            id,
            "UPDATE torrents SET desired_state = ?2 WHERE id = ?1",
            &[&id.as_str(), &s.as_sql()],
        )
    }

    pub fn set_metainfo(
        &self,
        id: &TorrentId,
        name: &str,
        metainfo: &[u8],
    ) -> Result<(), EngineError> {
        self.update_one(
            id,
            "UPDATE torrents SET name = ?2, metainfo = ?3 WHERE id = ?1",
            &[&id.as_str(), &name, &metainfo],
        )
    }

    pub fn set_owns_files(&self, id: &TorrentId, owns: bool) -> Result<(), EngineError> {
        self.update_one(
            id,
            "UPDATE torrents SET owns_files = ?2 WHERE id = ?1",
            &[&id.as_str(), &owns],
        )
    }

    pub fn set_only_files(
        &self,
        id: &TorrentId,
        files: Option<&[FileIndex]>,
    ) -> Result<(), EngineError> {
        self.update_one(
            id,
            "UPDATE torrents SET only_files = ?2 WHERE id = ?1",
            &[&id.as_str(), &only_files_json(files)],
        )
    }

    /// Adds deltas to the lifetime counters, saturating at i64::MAX.
    pub fn add_transfer(
        &self,
        id: &TorrentId,
        uploaded: u64,
        downloaded: u64,
    ) -> Result<(), EngineError> {
        // SQLite turns an overflowing integer sum into REAL, so clamp before adding.
        self.update_one(
            id,
            "UPDATE torrents SET
               uploaded = CASE WHEN ?2 > 9223372036854775807 - uploaded
                          THEN 9223372036854775807 ELSE uploaded + ?2 END,
               downloaded = CASE WHEN ?3 > 9223372036854775807 - downloaded
                          THEN 9223372036854775807 ELSE downloaded + ?3 END
             WHERE id = ?1",
            &[&id.as_str(), &to_i64(uploaded), &to_i64(downloaded)],
        )
    }

    pub fn mark_completed(&self, id: &TorrentId, at: i64) -> Result<(), EngineError> {
        self.update_one(
            id,
            "UPDATE torrents SET completed_at = ?2 WHERE id = ?1",
            &[&id.as_str(), &at],
        )
    }

    pub fn set_queue_pos(&self, id: &TorrentId, pos: Option<u32>) -> Result<(), EngineError> {
        self.update_one(
            id,
            "UPDATE torrents SET queue_pos = ?2 WHERE id = ?1",
            &[&id.as_str(), &pos],
        )
    }

    /// Per-torrent seeding goals; `None` falls back to the global setting.
    pub fn set_seed_options(
        &self,
        id: &TorrentId,
        ratio: Option<f64>,
        minutes: Option<u32>,
    ) -> Result<(), EngineError> {
        self.update_one(
            id,
            "UPDATE torrents SET seed_ratio = ?2, seed_minutes = ?3 WHERE id = ?1",
            &[&id.as_str(), &ratio, &minutes],
        )
    }

    /// Adds to the lifetime seeding time, saturating at i64::MAX.
    pub fn add_seeding_secs(&self, id: &TorrentId, secs: u64) -> Result<(), EngineError> {
        self.update_one(
            id,
            "UPDATE torrents SET seeding_secs = CASE WHEN ?2 > 9223372036854775807 - seeding_secs
               THEN 9223372036854775807 ELSE seeding_secs + ?2 END WHERE id = ?1",
            &[&id.as_str(), &to_i64(secs)],
        )
    }

    /// Idempotent: deleting a missing torrent is `Ok`. Scan rows cascade.
    pub fn delete_torrent(&self, id: &TorrentId) -> Result<(), EngineError> {
        self.conn()
            .execute("DELETE FROM torrents WHERE id = ?1", [id.as_str()])
            .map_err(map_err)?;
        Ok(())
    }

    /// Replaces the stored scan of a torrent (only the latest scan is kept), atomically.
    pub fn replace_scans(&self, id: &TorrentId, rows: &[ScanRow]) -> Result<(), EngineError> {
        let mut conn = self.conn();
        let tx = conn.transaction().map_err(map_err)?;
        tx.execute("DELETE FROM scans WHERE torrent_id = ?1", [id.as_str()])
            .map_err(map_err)?;
        for r in rows {
            tx.execute(
                "INSERT INTO scans (torrent_id, file_path, sha256, verdict, findings, engines,
                   layers, scanned_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id.as_str(),
                    path_to_sql(&r.file_path)?,
                    r.sha256,
                    r.verdict,
                    r.findings,
                    r.engines,
                    r.layers,
                    r.scanned_at,
                ],
            )
            .map_err(map_err)?;
        }
        tx.commit().map_err(map_err)
    }

    /// Rows of the latest scan, in insertion (file) order. Empty = never scanned.
    pub fn scans(&self, id: &TorrentId) -> Result<Vec<ScanRow>, EngineError> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare(
                "SELECT file_path, sha256, verdict, findings, engines, layers, scanned_at
                 FROM scans WHERE torrent_id = ?1 ORDER BY id",
            )
            .map_err(map_err)?;
        let rows = stmt
            .query_map([id.as_str()], |r| {
                Ok(ScanRow {
                    file_path: PathBuf::from(r.get::<_, String>(0)?),
                    sha256: r.get(1)?,
                    verdict: r.get(2)?,
                    findings: r.get(3)?,
                    engines: r.get(4)?,
                    layers: r.get(5)?,
                    scanned_at: r.get(6)?,
                })
            })
            .map_err(map_err)?;
        rows.collect::<Result<_, _>>().map_err(map_err)
    }

    /// Records a quarantine before the move, so a crash never leaves a moved file without a
    /// record. Returns the id that names the stored file.
    pub fn insert_quarantine(
        &self,
        torrent_id: &TorrentId,
        original: &Path,
        sha256: &str,
        reason: &str,
        at: i64,
    ) -> Result<QuarantineId, EngineError> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO quarantine (torrent_id, original_path, sha256, reason, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                torrent_id.as_str(),
                path_to_sql(original)?,
                sha256,
                reason,
                at
            ],
        )
        .map_err(map_err)?;
        Ok(conn.last_insert_rowid())
    }

    /// The sha256 of the file as actually stored (it may differ if it changed before the move).
    pub fn set_quarantine_sha256(&self, q: QuarantineId, sha256: &str) -> Result<(), EngineError> {
        self.conn()
            .execute(
                "UPDATE quarantine SET sha256 = ?2 WHERE id = ?1",
                params![q, sha256],
            )
            .map_err(map_err)?;
        Ok(())
    }

    /// Only for a quarantine whose move failed (the file never left its place).
    pub fn delete_quarantine(&self, q: QuarantineId) -> Result<(), EngineError> {
        self.conn()
            .execute("DELETE FROM quarantine WHERE id = ?1", [q])
            .map_err(map_err)?;
        Ok(())
    }

    /// Files currently in quarantine (not restored), oldest first.
    pub fn list_quarantine(&self) -> Result<Vec<QuarantineEntry>, EngineError> {
        self.query_quarantine("WHERE restored_at IS NULL ORDER BY id", [])
    }

    /// One entry still in quarantine; `None` if unknown or already restored.
    pub fn quarantine_entry(
        &self,
        q: QuarantineId,
    ) -> Result<Option<QuarantineEntry>, EngineError> {
        Ok(self
            .query_quarantine("WHERE id = ?1 AND restored_at IS NULL", [q])?
            .pop())
    }

    pub fn mark_restored(&self, q: QuarantineId, at: i64) -> Result<(), EngineError> {
        self.conn()
            .execute(
                "UPDATE quarantine SET restored_at = ?2 WHERE id = ?1",
                params![q, at],
            )
            .map_err(map_err)?;
        Ok(())
    }

    fn query_quarantine(
        &self,
        tail: &str,
        args: impl rusqlite::Params,
    ) -> Result<Vec<QuarantineEntry>, EngineError> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT id, torrent_id, original_path, sha256, reason, created_at FROM quarantine {tail}"
            ))
            .map_err(map_err)?;
        let rows = stmt
            .query_map(args, |r| {
                Ok(QuarantineEntry {
                    id: r.get(0)?,
                    torrent_id: r
                        .get::<_, Option<String>>(1)?
                        .and_then(|s| TorrentId::parse(&s).ok()),
                    original_path: PathBuf::from(r.get::<_, String>(2)?),
                    sha256: r.get(3)?,
                    reason: r.get(4)?,
                    created_at: r.get(5)?,
                })
            })
            .map_err(map_err)?;
        rows.collect::<Result<_, _>>().map_err(map_err)
    }
}

/// One file of a stored scan (`scans` table, §11). JSON columns are written and read by Core;
/// Storage does not interpret them.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanRow {
    pub file_path: PathBuf,
    pub sha256: Option<String>,
    /// JSON `Verdict`.
    pub verdict: String,
    /// JSON array of findings.
    pub findings: String,
    /// JSON `EngineInfo` (antivirus engine, yara-x and rules versions).
    pub engines: String,
    /// JSON: per-layer status and detected type (schema v2).
    pub layers: String,
    pub scanned_at: i64,
}

/// Windows paths are UTF-16 and may not be valid Unicode; refuse rather than store
/// a lossy path that would point somewhere else on reload.
fn path_to_sql(p: &Path) -> Result<&str, EngineError> {
    p.to_str()
        .ok_or_else(|| StorageError::PathInvalid(p.display().to_string()).into())
}

#[cfg(test)]
mod tests;
