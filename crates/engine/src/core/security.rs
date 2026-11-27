//! DeepGuard integration (contracts.md §9, E8): scan on completion and on `rescan`, persist the
//! report, quarantine Malicious files, restore them on request.
//!
//! Scans run on blocking threads, at most `SCAN_SLOTS` at a time, and never hold `cmd` or
//! `state` while scanning, so downloads and commands are never blocked by a scan. Applying a
//! result (persist, quarantine) takes `cmd` like any command.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Weak, atomic::Ordering},
};

use serde::{Deserialize, Serialize};

use super::{Engine, State, lock, now};
use crate::{
    api::{
        EngineError, EngineInfo, EventKind, FileIndex, FileKind, FileReport, LayerStatus,
        NotScannedReason, QuarantineEntry, QuarantineId, ScanRequest, SecurityReport, Severity,
        StorageError, TorrentId, TorrentSecurity, TorrentState, Verdict,
    },
    deepguard::{self, ScanOptions, Scanner},
    storage::{DesiredState, ScanRow},
};

/// Concurrent scans. Scans are disk-bound; two keep one big torrent from starving the rest.
pub(super) const SCAN_SLOTS: usize = 2;

/// `scans.layers` (schema v2): what `FileReport` has beyond the other columns.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Layers {
    antivirus: LayerStatus,
    yara: LayerStatus,
    heuristics: LayerStatus,
    detected_type: Option<FileKind>,
}

fn json<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("report types serialize")
}

fn bad_row(what: &str, e: serde_json::Error) -> EngineError {
    StorageError::Io(format!("stored scan has an invalid {what}: {e}")).into()
}

fn worst(v: impl Iterator<Item = Verdict>) -> Option<Verdict> {
    v.max_by_key(|v| v.rank())
}

fn rows(report: &SecurityReport, at: i64) -> Vec<ScanRow> {
    let engines = json(&report.engines);
    report
        .files
        .iter()
        .map(|f| ScanRow {
            file_path: f.path.clone(),
            sha256: f.sha256.clone(),
            verdict: json(&f.verdict),
            findings: json(&f.findings),
            engines: engines.clone(),
            layers: json(&Layers {
                antivirus: f.antivirus.clone(),
                yara: f.yara.clone(),
                heuristics: f.heuristics.clone(),
                detected_type: f.detected_type,
            }),
            scanned_at: at,
        })
        .collect()
}

/// Rebuilds the stored report; `None` when the torrent was never scanned.
fn report_from_rows(
    torrent_name: String,
    rows: Vec<ScanRow>,
) -> Result<Option<SecurityReport>, EngineError> {
    let Some(first) = rows.first() else {
        return Ok(None);
    };
    let engines = serde_json::from_str(&first.engines).map_err(|e| bad_row("engines", e))?;
    let scanned_at = first.scanned_at;
    let files = rows
        .into_iter()
        .map(|r| {
            let l: Layers = serde_json::from_str(&r.layers).map_err(|e| bad_row("layers", e))?;
            Ok(FileReport {
                path: r.file_path,
                verdict: serde_json::from_str(&r.verdict).map_err(|e| bad_row("verdict", e))?,
                findings: serde_json::from_str(&r.findings).map_err(|e| bad_row("findings", e))?,
                antivirus: l.antivirus,
                yara: l.yara,
                heuristics: l.heuristics,
                detected_type: l.detected_type,
                sha256: r.sha256,
            })
        })
        .collect::<Result<Vec<_>, EngineError>>()?;
    let verdict = worst(files.iter().map(|f| f.verdict)).expect("at least one row");
    Ok(Some(SecurityReport {
        torrent_name,
        verdict,
        files,
        engines,
        scanned_at: Some(scanned_at),
    }))
}

impl Engine {
    /// Verdict of the stored scan, for a torrent restored at start.
    pub(super) fn stored_verdict(&self, id: &TorrentId) -> Option<Verdict> {
        let rows = self.with_store(|s| s.scans(id)).ok()?;
        worst(
            rows.iter()
                .filter_map(|r| serde_json::from_str(&r.verdict).ok()),
        )
    }

    /// Called on every observed transition. Auto-scan when a torrent finishes downloading, or
    /// is found complete and was never scanned (e.g. it completed just before a crash).
    pub(super) fn on_transition(
        &self,
        g: &mut State,
        id: &TorrentId,
        prev: &TorrentState,
        now: &TorrentState,
    ) {
        if *now != TorrentState::Seeding {
            return;
        }
        let dg = self.settings().deepguard;
        let Some(e) = g.torrents.get(id) else {
            return;
        };
        let due = *prev == TorrentState::Downloading || e.verdict.is_none();
        if dg.enabled && dg.auto_scan && due && e.scan_task.is_none() {
            self.start_scan(g, id);
        }
    }

    /// Queues a scan of the torrent's selected files and emits `scanStarted`.
    fn start_scan(&self, g: &mut State, id: &TorrentId) {
        let Some(e) = g.torrents.get_mut(id) else {
            return;
        };
        let Some(meta) = &e.meta else {
            return;
        };
        let sel = e.opts.files.as_ref();
        let files = meta
            .layout
            .files
            .iter()
            .enumerate()
            .filter(|(i, f)| !f.padding && sel.is_none_or(|s| s.contains(&(*i as FileIndex))))
            .map(|(_, f)| f.path.clone())
            .collect();
        let req = ScanRequest {
            torrent_name: e.name.clone(),
            files,
        };
        let use_av = self.settings().deepguard.use_antivirus;
        let (me, tid) = (self.me.clone(), id.clone());
        // Stored while `state` is held, so the task cannot clear it before it is set.
        e.scan_task = Some(tokio::spawn(run_scan(me, tid, req, use_av)));
        self.emit(g, EventKind::ScanStarted { id: id.clone() });
    }

    /// Persists the report, quarantines Malicious files, emits `scanFinished`. Holds `cmd`.
    async fn apply_scan(&self, id: &TorrentId, report: Option<SecurityReport>) {
        let verdict = report.as_ref().map_or(
            Verdict::NotScanned {
                reason: NotScannedReason::ScanFailed,
            },
            |r| r.verdict,
        );
        {
            let mut g = lock(&self.state);
            let Some(e) = g.torrents.get_mut(id) else {
                return; // removed meanwhile; its scan rows went with it
            };
            e.verdict = Some(verdict);
            match &report {
                Some(r) => {
                    let res = self.with_store(|s| s.replace_scans(id, &rows(r, now())));
                    self.persist_or_notice(&mut g, "security report", res);
                }
                None => {
                    let err = EngineError::from(crate::api::SecurityError::ScanFailed(
                        "the scanner stopped unexpectedly".into(),
                    ));
                    self.persist_or_notice(&mut g, "security scan", Err(err));
                }
            }
        }
        if let Some(r) = &report {
            self.quarantine_malicious(id, r).await;
        }
        let mut g = lock(&self.state);
        if let Some(e) = g.torrents.get_mut(id) {
            e.scan_task = None;
            self.emit(
                &mut g,
                EventKind::ScanFinished {
                    id: id.clone(),
                    verdict,
                },
            );
        }
    }

    /// §9 quarantine: stop the torrent in librqbit (it must not serve or reopen the file), move
    /// each Malicious file, deselect it (persisted), and re-add the torrent for a re-check of
    /// what is left. With nothing left the torrent stays paused. Holds `cmd`.
    async fn quarantine_malicious(&self, id: &TorrentId, report: &SecurityReport) {
        let bad: Vec<&FileReport> = report
            .files
            .iter()
            .filter(|f| f.verdict == Verdict::Malicious)
            .collect();
        if bad.is_empty() {
            return;
        }
        let Some(rq) = self.detach(id) else {
            return;
        };
        if let Some((n, _)) = &rq
            && let Err(err) = self.forget(*n).await
        {
            // Nothing moved; the report still says Malicious and the user decides.
            let mut g = lock(&self.state);
            if let Some(e) = g.torrents.get_mut(id) {
                e.installing = false;
                e.rq = rq;
            }
            self.persist_or_notice(&mut g, "quarantine", Err(err));
            return;
        }
        let mut moved = Vec::new();
        for f in bad {
            let reason: Vec<&str> = f
                .findings
                .iter()
                .filter(|x| x.severity == Severity::High)
                .map(|x| x.id.as_str())
                .collect();
            match self.quarantine_one(id, f, &reason.join(", ")).await {
                Ok(q) => {
                    moved.push(f.path.clone());
                    let mut g = lock(&self.state);
                    self.emit(
                        &mut g,
                        EventKind::Quarantined {
                            id: id.clone(),
                            quarantine_id: q,
                            file: f.path.clone(),
                        },
                    );
                }
                Err(err) => {
                    tracing::error!(%id, file = %f.path.display(), "quarantine failed: {err}");
                    self.persist_or_notice(&mut lock(&self.state), "quarantine", Err(err));
                }
            }
        }
        let reinstall = {
            let mut g = lock(&self.state);
            let Some(e) = g.torrents.get_mut(id) else {
                return;
            };
            let meta = e.meta.clone().expect("scanned torrents have metadata");
            let sel: Vec<FileIndex> = meta
                .layout
                .files
                .iter()
                .enumerate()
                .filter(|(i, f)| {
                    let i = *i as FileIndex;
                    !f.padding
                        && e.opts.files.as_ref().is_none_or(|s| s.contains(&i))
                        && !moved.contains(&f.path)
                })
                .map(|(i, _)| i as FileIndex)
                .collect();
            let mut res = Ok(());
            if !moved.is_empty() {
                res = self.with_store(|s| s.set_only_files(id, Some(&sel)));
                e.opts.files = Some(sel.clone());
            }
            // Re-added paused; `enforce` resumes it if it should run.
            e.opts.paused = true;
            let empty = sel.is_empty();
            if empty && !e.paused {
                e.paused = true;
                res = res.and(self.with_store(|s| s.set_desired_state(id, DesiredState::Paused)));
            }
            let reinstall = rq.is_some() && !empty;
            if !reinstall {
                e.installing = false;
            }
            self.persist_or_notice(&mut g, "quarantine selection", res);
            reinstall
        };
        if reinstall && let Some(err) = self.install(id).await {
            tracing::warn!(%id, "re-adding after quarantine failed: {err}");
        }
        self.refresh(&mut lock(&self.state), id);
        self.enforce().await;
    }

    /// Takes the librqbit handle out of the entry (shown as Checking meanwhile). Outer `None`:
    /// the torrent is gone; inner `None`: it had no handle.
    fn detach(&self, id: &TorrentId) -> Option<Option<(usize, Arc<librqbit::ManagedTorrent>)>> {
        let mut g = lock(&self.state);
        let e = g.torrents.get_mut(id)?;
        if let Some((_, h)) = &e.rq {
            e.transfer.account(h);
        }
        let rq = e.rq.take();
        if rq.is_some() {
            e.installing = true;
            e.transfer.restart();
        }
        self.flush_transfer(&mut g, id);
        Some(rq)
    }

    /// Records, then moves one file to `<data_dir>\quarantine\<id>` (never deletes it).
    async fn quarantine_one(
        &self,
        id: &TorrentId,
        f: &FileReport,
        reason: &str,
    ) -> Result<QuarantineId, EngineError> {
        let path = f.path.clone();
        let sha = match f.sha256.clone() {
            Some(s) => s,
            None => {
                blocking(move || {
                    deepguard::sha256_file(&path).map_err(|e| StorageError::from(&e).into())
                })
                .await?
            }
        };
        let q = self.with_store(|s| s.insert_quarantine(id, &f.path, &sha, reason, now()))?;
        let (src, dir) = (f.path.clone(), self.quarantine_dir());
        match blocking(move || deepguard::quarantine_file(&src, &dir, q)).await {
            Ok(stored) => {
                if stored.sha256 != sha {
                    // Changed before the move: restore must verify what is actually stored.
                    self.with_store(|s| s.set_quarantine_sha256(q, &stored.sha256))?;
                }
                Ok(q)
            }
            Err(err) => {
                if let Err(d) = self.with_store(|s| s.delete_quarantine(q)) {
                    tracing::error!(q, "cannot delete record of a failed quarantine: {d}");
                }
                Err(err)
            }
        }
    }

    fn quarantine_dir(&self) -> PathBuf {
        self.cfg.data_dir.join("quarantine")
    }

    /// Latest stored report and whether a scan is pending (§5 `security_report`).
    pub fn security_report(&self, id: &TorrentId) -> Result<TorrentSecurity, EngineError> {
        let (name, scanning) = lock(&self.state)
            .torrents
            .get(id)
            .map(|e| (e.name.clone(), e.scan_task.is_some()))
            .ok_or_else(|| EngineError::NotFound(id.clone()))?;
        Ok(TorrentSecurity {
            scanning,
            report: report_from_rows(name, self.with_store(|s| s.scans(id))?)?,
        })
    }

    /// Which antivirus DeepGuard would use now (AMSI provider, Defender fallback, or `None`),
    /// plus the YARA versions (§5 `deepguard_status`). Probes AMSI off the async runtime.
    pub async fn deepguard_status(&self) -> Result<EngineInfo, EngineError> {
        let use_av = self.settings().deepguard.use_antivirus;
        blocking(move || {
            let s = Scanner::new(ScanOptions {
                use_antivirus: use_av,
                ..Default::default()
            });
            Ok(EngineInfo {
                antivirus: s.antivirus_engine(),
                yara_x: deepguard::YARA_X_VERSION.into(),
                rules: deepguard::RULES_VERSION.into(),
            })
        })
        .await
    }

    /// Scans a completed torrent again (§9). Returns once the scan is queued; results arrive as
    /// `scanFinished`. A scan already running is not started twice.
    pub async fn rescan(&self, id: &TorrentId) -> Result<(), EngineError> {
        let _cmd = self.cmd.lock().await;
        self.check_open()?;
        if !self.settings().deepguard.enabled {
            return Err(super::invalid(
                "deepguard",
                "DeepGuard is turned off in settings",
            ));
        }
        let mut g = lock(&self.state);
        let e = g
            .torrents
            .get(id)
            .ok_or_else(|| EngineError::NotFound(id.clone()))?;
        if e.scan_task.is_some() {
            return Ok(());
        }
        let complete = e.rq.as_ref().is_some_and(|(_, h)| {
            let st = h.stats();
            st.finished
                && matches!(
                    st.state,
                    librqbit::TorrentStatsState::Live | librqbit::TorrentStatsState::Paused
                )
        });
        if !complete {
            return Err(super::invalid(
                "id",
                "only a completely downloaded torrent can be scanned",
            ));
        }
        self.start_scan(&mut g, id);
        Ok(())
    }

    pub fn list_quarantine(&self) -> Result<Vec<QuarantineEntry>, EngineError> {
        self.with_store(|s| s.list_quarantine())
    }

    /// Moves a quarantined file back (never overwrites; verifies its sha256) and selects it
    /// again in its torrent, which is re-added for a re-check (§9).
    pub async fn quarantine_restore(&self, q: QuarantineId) -> Result<(), EngineError> {
        let _cmd = self.cmd.lock().await;
        self.check_open()?;
        let entry = self
            .with_store(|s| s.quarantine_entry(q))?
            .ok_or_else(|| super::invalid("quarantineId", "no such file in quarantine"))?;
        // The file's torrent, if still here, holds a placeholder librqbit made for it.
        let target: Option<(TorrentId, FileIndex)> = entry.torrent_id.as_ref().and_then(|t| {
            let g = lock(&self.state);
            let meta = g.torrents.get(t)?.meta.clone()?;
            let i = meta
                .layout
                .files
                .iter()
                .position(|f| f.path == entry.original_path)?;
            Some((t.clone(), i as FileIndex))
        });
        // Our own deselected file: whatever is at its path is librqbit's placeholder.
        let placeholder = target.as_ref().is_some_and(|(t, i)| {
            lock(&self.state).torrents.get(t).is_some_and(|e| {
                e.owns_files && e.opts.files.as_ref().is_some_and(|s| !s.contains(i))
            })
        });
        let rq = match &target {
            Some((t, _)) => self.detach(t).flatten(),
            None => None,
        };
        if let Some((n, _)) = &rq
            && let Err(err) = self.forget(*n).await
        {
            if let Some((t, _)) = &target
                && let Some(e) = lock(&self.state).torrents.get_mut(t)
            {
                e.installing = false;
                e.rq = rq;
            }
            return Err(err);
        }
        let (stored, original, sha) = (
            self.quarantine_dir().join(q.to_string()),
            entry.original_path.clone(),
            entry.sha256.clone(),
        );
        let res = blocking(move || {
            remove_placeholder(&original, placeholder);
            deepguard::restore(&stored, &original, &sha)
        })
        .await;
        let res = res.and_then(|()| self.with_store(|s| s.mark_restored(q, now())));
        if let Some((t, i)) = &target {
            if res.is_ok() {
                let mut g = lock(&self.state);
                if let Some(e) = g.torrents.get_mut(t)
                    && let Some(sel) = e.opts.files.as_mut()
                    && !sel.contains(i)
                {
                    sel.push(*i);
                    sel.sort_unstable();
                    let sel = sel.clone();
                    let r = self.with_store(|s| s.set_only_files(t, Some(&sel)));
                    self.persist_or_notice(&mut g, "restored file selection", r);
                }
            }
            if rq.is_some() {
                // Re-added either way: after a failed restore the torrent continues as before.
                if let Some(err) = self.install(t).await {
                    tracing::warn!(%t, "re-adding after restore failed: {err}");
                }
            }
        }
        self.enforce().await;
        res
    }
}

/// librqbit creates deselected files (§3), at full length (mostly zeros; bytes of pieces shared
/// with selected files are written). Restore replaces such a placeholder of the torrent's own
/// deselected file (`ours`), or any empty file; never other data.
fn remove_placeholder(p: &Path, ours: bool) {
    if let Ok(m) = std::fs::symlink_metadata(p)
        && m.is_file()
        && (ours || m.len() == 0)
        && let Err(e) = std::fs::remove_file(p)
    {
        tracing::warn!(path = %p.display(), "cannot remove placeholder before restore: {e}");
    }
}

/// Runs file I/O off the async runtime.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, EngineError> + Send + 'static,
) -> Result<T, EngineError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| EngineError::Internal(format!("blocking task failed: {e}")))?
}

/// Scan task: waits for a slot, scans on a blocking thread, then applies the result under `cmd`.
/// Holds only a weak engine reference while scanning, so it never keeps a dropped engine alive.
async fn run_scan(me: Weak<Engine>, id: TorrentId, req: ScanRequest, use_av: bool) {
    let report = {
        let Some(slots) = me.upgrade().map(|e| e.scan_slots.clone()) else {
            return;
        };
        let Ok(_slot) = slots.acquire_owned().await else {
            return; // never closed
        };
        let hook = me.upgrade().and_then(|e| e.cfg.scanner.clone());
        let res = tokio::task::spawn_blocking(move || match hook {
            Some(h) => (h.0)(&req),
            None => Scanner::new(ScanOptions {
                use_antivirus: use_av,
                ..Default::default()
            })
            .scan(&req),
        })
        .await;
        match res {
            Ok(r) => Some(r),
            Err(e) => {
                tracing::error!(%id, "DeepGuard scan task failed: {e}");
                None
            }
        }
    };
    let Some(engine) = me.upgrade() else {
        return;
    };
    let _cmd = engine.cmd.lock().await;
    if engine.closed.load(Ordering::SeqCst) {
        return;
    }
    engine.apply_scan(&id, report).await;
}
