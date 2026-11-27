//! DeepGuard integration (contracts.md §9, E8): scan on completion and on `rescan`, persist the
//! report, quarantine Malicious files, restore them on request.
//!
//! Scans run on blocking threads, at most `SCAN_SLOTS` at a time, and never hold `cmd` or
//! `state` while scanning, so downloads and commands are never blocked by a scan. Applying a
//! result (persist, quarantine) takes `cmd` like any command.

use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
    sync::{Arc, Weak, atomic::Ordering},
};

use serde::{Deserialize, Serialize};

use super::{Engine, Entry, State, lock, now, paths};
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

/// `scans.layers` (schema v2): what `FileReport` has beyond the other columns. Rows migrated
/// from v1 hold `{}`: their layers read as not recorded (so the scan counts as partial).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Layers {
    antivirus: LayerStatus,
    yara: LayerStatus,
    heuristics: LayerStatus,
    detected_type: Option<FileKind>,
}

impl Default for Layers {
    fn default() -> Self {
        let unknown = LayerStatus::NotScanned {
            reason: NotScannedReason::ScanFailed,
            detail: "not recorded by this older scan".into(),
        };
        Self {
            antivirus: unknown.clone(),
            yara: unknown.clone(),
            heuristics: unknown,
            detected_type: None,
        }
    }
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
    /// Verdict and partial flag of the stored scan, for a torrent restored at start.
    pub(super) fn stored_verdict(&self, id: &TorrentId) -> (Option<Verdict>, bool) {
        let name = String::new();
        match self
            .with_store(|s| s.scans(id))
            .and_then(|r| report_from_rows(name, r))
        {
            Ok(Some(r)) => (Some(r.verdict), deepguard::partial_scan(&r.files)),
            Ok(None) => (None, false),
            Err(e) => {
                tracing::warn!(%id, "cannot read the stored scan: {e}");
                (None, false)
            }
        }
    }

    /// True when the stored scan has a row for every selected file. A selection that grew
    /// (by `set_file_selection`, possibly before a restart) makes a scan due again.
    fn scan_covers(&self, id: &TorrentId, e: &Entry) -> bool {
        let Ok(rows) = self.with_store(|s| s.scans(id)) else {
            return e.verdict.is_some(); // unreadable: do not rescan in a loop
        };
        let have: HashSet<&Path> = rows.iter().map(|r| r.file_path.as_path()).collect();
        !rows.is_empty() && selected_paths(e).iter().all(|p| have.contains(p.as_path()))
    }

    /// Called on every observed transition. Auto-scan when a torrent's download finishes
    /// (into Seeding, or straight into Completed/Queued when the seeding goal is met or no seed
    /// slot is free), or when it is found complete and the stored scan misses a selected file
    /// (never scanned, completed just before a crash, or the selection grew).
    pub(super) fn on_transition(
        &self,
        g: &mut State,
        id: &TorrentId,
        prev: &TorrentState,
        now: &TorrentState,
    ) {
        let dg = self.settings().deepguard;
        if !(dg.enabled && dg.auto_scan) {
            return;
        }
        let Some(e) = g.torrents.get(id) else {
            return;
        };
        let finished = match now {
            TorrentState::Seeding => true,
            TorrentState::Completed | TorrentState::Queued => {
                e.rq.as_ref().is_some_and(|(_, h)| h.stats().finished)
            }
            _ => false,
        };
        if !finished || e.scan_task.is_some() {
            return;
        }
        if *prev == TorrentState::Downloading || !self.scan_covers(id, e) {
            self.start_scan(g, id);
        }
    }

    /// Queues a scan of the torrent's selected files and emits `scanStarted`.
    fn start_scan(&self, g: &mut State, id: &TorrentId) {
        let Some(e) = g.torrents.get_mut(id) else {
            return;
        };
        if e.meta.is_none() {
            return;
        }
        let files = selected_paths(e);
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
            e.scan_partial = report
                .as_ref()
                .is_some_and(|r| deepguard::partial_scan(&r.files));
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
            let partial = e.scan_partial;
            self.emit(
                &mut g,
                EventKind::ScanFinished {
                    id: id.clone(),
                    verdict,
                    partial,
                },
            );
        }
    }

    /// §9 quarantine: stop the torrent in librqbit (it must not serve or reopen the file),
    /// deselect every Malicious file (persisted first, so neither a crash mid-move nor a failed
    /// move leaves it selected), move each one, and re-add the torrent for a re-check of what
    /// is left. With nothing left the torrent stays paused. Holds `cmd`.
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
        let empty = {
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
                        && !bad.iter().any(|b| b.path == f.path)
                })
                .map(|(i, _)| i as FileIndex)
                .collect();
            let mut res = self.with_store(|s| s.set_only_files(id, Some(&sel)));
            e.opts.files = Some(sel.clone());
            // Re-added paused; `enforce` resumes it if it should run.
            e.opts.paused = true;
            let empty = sel.is_empty();
            if empty && !e.paused {
                e.paused = true;
                res = res.and(self.with_store(|s| s.set_desired_state(id, DesiredState::Paused)));
            }
            self.persist_or_notice(&mut g, "quarantine selection", res);
            empty
        };
        for f in bad {
            let reason: Vec<&str> = f
                .findings
                .iter()
                .filter(|x| x.severity == Severity::High)
                .map(|x| x.id.as_str())
                .collect();
            match self.quarantine_one(id, f, &reason.join(", ")).await {
                Ok(q) => {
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
                    // The file stays where it is, still deselected: a known Malicious file is
                    // never seeded again. The report keeps saying Malicious.
                    tracing::error!(%id, file = %f.path.display(), "quarantine failed: {err}");
                    self.persist_or_notice(&mut lock(&self.state), "quarantine", Err(err));
                }
            }
        }
        let reinstall = rq.is_some() && !empty;
        if !reinstall && let Some(e) = lock(&self.state).torrents.get_mut(id) {
            e.installing = false;
        }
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
                // Changed before the move: restore must verify what is actually stored.
                if stored.sha256 != sha
                    && let Err(err) =
                        self.with_store(|s| s.set_quarantine_sha256(q, &stored.sha256))
                {
                    // The file is moved (and stays deselected) all the same; restore refuses
                    // it while the record's hash does not match, which is the safe side.
                    tracing::error!(q, "cannot record the quarantined file's sha256: {err}");
                    self.persist_or_notice(&mut lock(&self.state), "quarantine record", Err(err));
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
        let report = report_from_rows(name, self.with_store(|s| s.scans(id))?)?;
        Ok(TorrentSecurity {
            scanning,
            partial: report
                .as_ref()
                .is_some_and(|r| deepguard::partial_scan(&r.files)),
            report,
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
        check_restore_path(&entry.original_path)?;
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
        // Our own deselected file: a file of its full length at its path is librqbit's
        // placeholder.
        let placeholder: Option<u64> = target.as_ref().and_then(|(t, i)| {
            let g = lock(&self.state);
            let e = g.torrents.get(t)?;
            let ours = e.owns_files && e.opts.files.as_ref().is_some_and(|s| !s.contains(i));
            ours.then(|| e.meta.as_ref().map(|m| m.layout.files[*i as usize].len))
                .flatten()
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

    /// `remove` without deleting files: librqbit's placeholders of this torrent's quarantined
    /// (deselected) files would otherwise block their restore forever (`storage.file_exists`).
    pub(super) fn drop_quarantine_placeholders(&self, id: &TorrentId, e: &Entry) {
        let Some(meta) = e.meta.as_ref().filter(|_| e.owns_files) else {
            return;
        };
        let list = match self.with_store(|s| s.list_quarantine()) {
            Ok(l) => l,
            Err(err) => return tracing::warn!(%id, "cannot list quarantine on remove: {err}"),
        };
        for q in list.iter().filter(|q| q.torrent_id.as_ref() == Some(id)) {
            let Some((i, f)) =
                (meta.layout.files.iter().enumerate()).find(|(_, f)| f.path == q.original_path)
            else {
                continue;
            };
            let deselected = e
                .opts
                .files
                .as_ref()
                .is_some_and(|s| !s.contains(&(i as FileIndex)));
            if deselected && !has_link_ancestor(&f.path) {
                remove_placeholder(&f.path, Some(f.len));
            }
        }
    }

    /// Start-up repair of moves a crash interrupted (§9). Records are inserted before the
    /// move, so each one not restored is checked against what is on disk.
    pub(super) async fn reconcile_quarantine(&self) {
        let list = match self.with_store(|s| s.list_quarantine()) {
            Ok(l) => l,
            Err(e) => return tracing::error!("cannot check the quarantine at start: {e}"),
        };
        for q in list {
            let dir = self.quarantine_dir();
            let res =
                blocking(move || reconcile_one(&dir, q.id, &q.original_path, &q.sha256)).await;
            if let Err(e) = res {
                tracing::error!(q = q.id, "cannot repair an interrupted quarantine: {e}");
                lock(&self.startup_notices).push(("error", e.code(), e.params()));
            }
        }
    }
}

/// One quarantine record at start. Only the file that is exactly the recorded one (sha256) is
/// ever moved or deleted:
/// - stored copy complete and the original still there (crash after the cross-volume copy,
///   before deleting the source): the original, a verified duplicate, is deleted;
/// - stored copy missing or partial and the original intact (crash before the move finished):
///   the partial copy is dropped and the move is done again.
///
/// Anything else (the usual placeholder at the original path, the torrent removed) is left.
fn reconcile_one(
    dir: &Path,
    q: QuarantineId,
    original: &Path,
    sha: &str,
) -> Result<(), EngineError> {
    let io = |e: std::io::Error| EngineError::from(StorageError::from(&e));
    let is_rec = |p: &Path| deepguard::sha256_file(p).is_ok_and(|s| s.eq_ignore_ascii_case(sha));
    let Ok(m) = std::fs::symlink_metadata(original) else {
        return Ok(()); // moved (normal) or gone
    };
    if !m.is_file() || has_link_ancestor(original) {
        return Ok(());
    }
    let stored = dir.join(q.to_string());
    let stored_len = std::fs::metadata(&stored).ok().map(|s| s.len());
    if stored_len == Some(m.len()) {
        // Usually librqbit's placeholder (same length, mostly zeros): cheap check first.
        if samples_differ(&stored, original).map_err(io)? {
            return Ok(());
        }
        if is_rec(&stored) && is_rec(original) {
            tracing::info!(q, path = %original.display(), "deleting the source of a finished quarantine move");
            std::fs::remove_file(original).map_err(io)?;
        }
        return Ok(());
    }
    if is_rec(original) {
        if stored_len.is_some() {
            tracing::info!(q, "dropping a partial quarantine copy");
            std::fs::remove_file(&stored).map_err(io)?;
        }
        deepguard::quarantine_file(original, dir, q)?;
        tracing::info!(q, path = %original.display(), "finished an interrupted quarantine move");
    }
    Ok(())
}

/// Compares 64 KiB at the start, middle and end of two files of equal length.
fn samples_differ(a: &Path, b: &Path) -> std::io::Result<bool> {
    use std::io::{Read, Seek, SeekFrom};
    const N: u64 = 64 * 1024;
    let (mut fa, mut fb) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let len = fa.metadata()?.len();
    for off in [0, (len / 2).saturating_sub(N / 2), len.saturating_sub(N)] {
        let (mut x, mut y) = (Vec::new(), Vec::new());
        fa.seek(SeekFrom::Start(off))?;
        fb.seek(SeekFrom::Start(off))?;
        (&mut fa).take(N).read_to_end(&mut x)?;
        (&mut fb).take(N).read_to_end(&mut y)?;
        if x != y {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The selected, non-padding files of an entry with metadata (what a scan covers).
fn selected_paths(e: &Entry) -> Vec<PathBuf> {
    let Some(meta) = &e.meta else {
        return Vec::new();
    };
    let sel = e.opts.files.as_ref();
    meta.layout
        .files
        .iter()
        .enumerate()
        .filter(|(i, f)| !f.padding && sel.is_none_or(|s| s.contains(&(*i as FileIndex))))
        .map(|(_, f)| f.path.clone())
        .collect()
}

/// A symlink or junction on any existing ancestor could redirect the write (or delete).
fn has_link_ancestor(p: &Path) -> bool {
    p.ancestors()
        .skip(1)
        .any(|a| std::fs::symlink_metadata(a).is_ok_and(|m| paths::is_link(&m)))
}

/// Restore writes to a path read from the DB: re-apply the §8.4 policy and refuse links.
fn check_restore_path(p: &Path) -> Result<(), EngineError> {
    let bad = |why: String| EngineError::from(StorageError::PathInvalid(why));
    let mut base = PathBuf::new();
    let mut rest = Vec::new();
    for c in p.components() {
        match c {
            Component::Prefix(_) | Component::RootDir if rest.is_empty() => base.push(c),
            Component::Normal(s) => rest.push(
                s.to_str()
                    .ok_or_else(|| bad(format!("{} is not valid Unicode", p.display())))?,
            ),
            _ => return Err(bad(format!("{} is not a plain absolute path", p.display()))),
        }
    }
    if !p.is_absolute() {
        return Err(bad(format!("{} is not an absolute path", p.display())));
    }
    paths::safe_join(&base, rest).map_err(bad)?;
    if has_link_ancestor(p) {
        return Err(bad(format!(
            "a folder on the way to {} is a symbolic link or junction",
            p.display()
        )));
    }
    Ok(())
}

/// librqbit creates deselected files (§3), at full length (mostly zeros; bytes of pieces shared
/// with selected files are written). Removes such a placeholder of the torrent's own deselected
/// file (`ours_len`: a regular file of exactly that length), or any empty file; never other data.
fn remove_placeholder(p: &Path, ours_len: Option<u64>) {
    if let Ok(m) = std::fs::symlink_metadata(p)
        && m.is_file()
        && (m.len() == 0 || Some(m.len()) == ours_len)
        && let Err(e) = std::fs::remove_file(p)
    {
        tracing::warn!(path = %p.display(), "cannot remove placeholder: {e}");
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
        let Ok(slot) = slots.acquire_owned().await else {
            return; // never closed
        };
        let hook = me.upgrade().and_then(|e| e.cfg.scanner.clone());
        // The slot lives in the blocking closure: an aborted task (remove, shutdown) cannot
        // stop a running scan, but its slot stays taken until the scan really ends.
        let res = tokio::task::spawn_blocking(move || {
            let _slot = slot;
            match hook {
                Some(h) => (h.0)(&req),
                None => Scanner::new(ScanOptions {
                    use_antivirus: use_av,
                    ..Default::default()
                })
                .scan(&req),
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_path_policy() {
        let dir = tempfile::tempdir().unwrap();
        let ok = dir.path().join("out").join("bad.bin");
        check_restore_path(&ok).unwrap();
        for bad in [
            PathBuf::from("relative").join("bad.bin"),
            dir.path().join("..").join("bad.bin"),
            dir.path().join("CON"),
            dir.path().join("x."),
        ] {
            assert_eq!(
                check_restore_path(&bad).unwrap_err().code(),
                "storage.path_invalid",
                "{}",
                bad.display()
            );
        }
    }

    /// A junction on the way to the original path would redirect the restored file (m5).
    #[cfg(windows)]
    #[test]
    fn restore_refuses_junction_ancestor() {
        let dir = tempfile::tempdir().unwrap();
        let (save, outside) = (dir.path().join("save"), dir.path().join("outside"));
        std::fs::create_dir_all(&save).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let st = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(save.join("t"))
            .arg(&outside)
            .output()
            .unwrap();
        assert!(st.status.success(), "mklink failed: {st:?}");
        let p = save.join("t").join("sub").join("bad.bin");
        assert_eq!(
            check_restore_path(&p).unwrap_err().code(),
            "storage.path_invalid"
        );
        std::fs::remove_dir(save.join("t")).unwrap(); // the junction, not its target
    }

    #[test]
    fn reconcile_finishes_or_cleans_interrupted_moves() {
        let dir = tempfile::tempdir().unwrap();
        let (q, orig) = (dir.path().join("q"), dir.path().join("bad.bin"));
        std::fs::create_dir_all(&q).unwrap();
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&orig, &data).unwrap();
        let sha = deepguard::sha256_file(&orig).unwrap();

        // Crash mid cross-volume copy: partial copy, source intact -> move done again.
        std::fs::write(q.join("1"), &data[..1000]).unwrap();
        reconcile_one(&q, 1, &orig, &sha).unwrap();
        assert!(!orig.exists());
        assert_eq!(std::fs::read(q.join("1")).unwrap(), data);

        // Crash after the verified copy, before deleting the source -> duplicate deleted.
        std::fs::write(&orig, &data).unwrap();
        reconcile_one(&q, 1, &orig, &sha).unwrap();
        assert!(!orig.exists());
        assert_eq!(std::fs::read(q.join("1")).unwrap(), data);

        // Usual state: a same-length placeholder at the original path stays untouched.
        std::fs::write(&orig, vec![0u8; data.len()]).unwrap();
        reconcile_one(&q, 1, &orig, &sha).unwrap();
        assert_eq!(std::fs::read(&orig).unwrap(), vec![0u8; data.len()]);
        // Other data (not the recorded file) is never touched either, and a missing stored
        // copy with no matching original is left alone.
        std::fs::write(&orig, b"user data").unwrap();
        std::fs::remove_file(q.join("1")).unwrap();
        reconcile_one(&q, 1, &orig, &sha).unwrap();
        assert_eq!(std::fs::read(&orig).unwrap(), b"user data");
        assert!(!q.join("1").exists());
    }

    #[test]
    fn placeholder_removal_needs_exact_length() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f");
        std::fs::write(&p, b"12345").unwrap();
        remove_placeholder(&p, Some(4));
        remove_placeholder(&p, None);
        assert!(p.exists(), "other lengths are user data");
        remove_placeholder(&p, Some(5));
        assert!(!p.exists());
        std::fs::write(&p, b"").unwrap();
        remove_placeholder(&p, None);
        assert!(!p.exists(), "empty files are always placeholders");
    }

    #[test]
    fn v1_rows_without_layers_read_as_partial() {
        let l: Layers = serde_json::from_str("{}").unwrap();
        assert!(matches!(l.yara, LayerStatus::NotScanned { .. }));
        assert_eq!(l.detected_type, None);
    }
}
