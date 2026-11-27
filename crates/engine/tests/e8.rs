//! E8: DeepGuard wired into the engine (contracts.md §9). Local seeders only; no malware
//! samples: Malicious verdicts come from an injected scanner, the real scanner is exercised
//! with a benign heuristic hit (an executable named `.mp4`). The installed antivirus is off
//! (`common::config`).

mod common;

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use common::*;
use engine::{
    Engine,
    api::{
        AddSource, Deepguard, EngineEvent, EventKind, FileReport, Finding, Layer, LayerStatus,
        ScanHook, SecurityReport, SettingsPatch, Severity, TorrentId, TorrentState, Verdict,
    },
};
use tempfile::TempDir;

fn dirs() -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let root = TempDir::with_prefix("lt-e8").unwrap();
    let (data, save) = (root.path().join("data"), root.path().join("out"));
    std::fs::create_dir_all(&save).unwrap();
    (root, data, save)
}

fn record(e: &Engine) -> Arc<Mutex<Vec<EngineEvent>>> {
    let out = Arc::new(Mutex::new(Vec::new()));
    let mut rx = e.subscribe();
    let o = out.clone();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => o.lock().unwrap().push(ev),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => return,
            }
        }
    });
    out
}

/// Waits for the n-th (1-based) `scanFinished` of `id` and returns its verdict.
async fn scan_finished(ev: &Mutex<Vec<EngineEvent>>, id: &TorrentId, n: usize) -> Verdict {
    let start = Instant::now();
    loop {
        let found: Vec<Verdict> = ev
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match &e.kind {
                EventKind::ScanFinished { id: i, verdict, .. } if i == id => Some(*verdict),
                _ => None,
            })
            .collect();
        if found.len() >= n {
            return found[n - 1];
        }
        assert!(start.elapsed() < WAIT, "no scanFinished #{n} for {id}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn count(ev: &Mutex<Vec<EngineEvent>>, f: impl Fn(&EventKind) -> bool) -> usize {
    ev.lock().unwrap().iter().filter(|e| f(&e.kind)).count()
}

/// Reports every file named `bad.bin` as Malicious, everything else as no findings.
fn fake_scanner() -> ScanHook {
    ScanHook(Arc::new(|req| {
        let files: Vec<FileReport> = req
            .files
            .iter()
            .map(|p| {
                let bad = p.file_name().is_some_and(|n| n == "bad.bin");
                FileReport {
                    path: p.clone(),
                    verdict: if bad {
                        Verdict::Malicious
                    } else {
                        Verdict::NoFindings
                    },
                    findings: bad
                        .then(|| Finding {
                            layer: Layer::Yara,
                            severity: Severity::High,
                            id: "yara.Test_Malicious".into(),
                            description: "test verdict".into(),
                            location: None,
                        })
                        .into_iter()
                        .collect(),
                    antivirus: LayerStatus::Scanned,
                    yara: LayerStatus::Scanned,
                    heuristics: LayerStatus::Scanned,
                    detected_type: None,
                    sha256: None,
                }
            })
            .collect();
        let verdict = if files.iter().any(|f| f.verdict == Verdict::Malicious) {
            Verdict::Malicious
        } else {
            Verdict::NoFindings
        };
        SecurityReport {
            torrent_name: req.torrent_name.clone(),
            verdict,
            files,
            engines: engine::api::EngineInfo {
                antivirus: None,
                yara_x: "test".into(),
                rules: "test".into(),
            },
            scanned_at: None,
        }
    }))
}

fn selected(e: &Engine, id: &TorrentId, path: &str) -> bool {
    e.details(id)
        .unwrap()
        .files
        .unwrap()
        .into_iter()
        .find(|f| f.path.ends_with(path))
        .unwrap()
        .selected
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn malicious_file_is_quarantined_persisted_and_restorable() {
    let good = data(300_000, 1);
    let bad = data(200_000, 2);
    let s = seeder_with(
        &[("good.bin", good.clone()), ("bad.bin", bad.clone())],
        16_384,
        None,
    )
    .await;
    let (_root, data_dir, save) = dirs();
    let mut cfg = config(&data_dir, &save, vec![]);
    cfg.scanner = Some(fake_scanner());
    let e = Engine::start(cfg.clone()).await.unwrap();
    let ev = record(&e);
    let id = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    assert_eq!(scan_finished(&ev, &id, 1).await, Verdict::Malicious);

    let q = ev
        .lock()
        .unwrap()
        .iter()
        .find_map(|e| match &e.kind {
            EventKind::Quarantined {
                id: i,
                quarantine_id,
                file,
            } if *i == id => Some((*quarantine_id, file.clone())),
            _ => None,
        })
        .expect("quarantined event");
    let original = save.join("payload").join("bad.bin");
    assert_eq!(q.1, original);
    assert_eq!(
        std::fs::read(data_dir.join("quarantine").join(q.0.to_string())).unwrap(),
        bad,
        "moved, not deleted"
    );
    // librqbit may leave a placeholder for the deselected file, never its content.
    assert!(std::fs::read(&original).map_or(true, |b| b != bad));
    let list = e.list_quarantine().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(
        (list[0].id, &list[0].original_path, list[0].reason.as_str()),
        (q.0, &original, "yara.Test_Malicious")
    );
    let report = e.security_report(&id).unwrap().report.unwrap();
    assert_eq!(report.verdict, Verdict::Malicious);
    assert!(report.scanned_at.is_some());
    assert_eq!(report.files.len(), 2);
    assert!(!selected(&e, &id, "bad.bin"));
    assert!(selected(&e, &id, "good.bin"));
    let sm = wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    assert_eq!((sm.scanning, sm.verdict), (false, Some(Verdict::Malicious)));
    // Every layer of the fake scanner ran fully.
    assert!(!sm.scan_partial && !e.security_report(&id).unwrap().partial);
    assert_eq!(
        std::fs::read(save.join("payload").join("good.bin")).unwrap(),
        good
    );
    // The re-check after quarantine does not trigger a second scan.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        count(&ev, |k| matches!(k, EventKind::ScanStarted { .. })),
        1
    );

    // Report, verdict and quarantine survive a restart; no rescan of a scanned torrent.
    e.shutdown().await.unwrap();
    drop(e);
    let e = Engine::start(cfg).await.unwrap();
    let ev = record(&e);
    assert_eq!(summary(&e, &id).verdict, Some(Verdict::Malicious));
    assert_eq!(
        e.security_report(&id).unwrap().report.unwrap().verdict,
        Verdict::Malicious
    );
    assert_eq!(e.list_quarantine().unwrap().len(), 1);
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;

    e.quarantine_restore(q.0).await.unwrap();
    assert_eq!(std::fs::read(&original).unwrap(), bad);
    assert!(!data_dir.join("quarantine").join(q.0.to_string()).exists());
    assert!(e.list_quarantine().unwrap().is_empty());
    assert!(selected(&e, &id, "bad.bin"));
    let sm = wait_for(&e, &id, WAIT, |t| {
        t.state == TorrentState::Seeding && t.progress_bytes == s.total()
    })
    .await;
    assert_eq!(sm.total_bytes, s.total());
    s.assert_same_files(&save);
    assert_eq!(
        count(&ev, |k| matches!(k, EventKind::ScanStarted { .. })),
        0
    );
    // Restored entries are gone from quarantine: a second restore is refused.
    assert_eq!(
        e.quarantine_restore(q.0).await.unwrap_err().code(),
        "input.invalid"
    );
    e.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_scanner_flags_without_quarantine_and_rescan_follows_settings() {
    let mut pe = b"MZ\x90\0\x03\0\0\0\x04\0\0\0\xff\xff".to_vec();
    pe.resize(512, 0);
    let s = seeder_with(
        &[("clip.mp4", pe), ("notes.txt", b"just text\n".to_vec())],
        16_384,
        None,
    )
    .await;
    let (_root, data_dir, save) = dirs();
    let e = engine(&data_dir, &save, vec![]).await;
    let ev = record(&e);
    let id = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    // Suspicious is flagged and explained, never quarantined and never "no findings".
    assert_eq!(scan_finished(&ev, &id, 1).await, Verdict::Suspicious);
    assert_eq!(
        count(&ev, |k| matches!(k, EventKind::Quarantined { .. })),
        0
    );
    assert!(e.list_quarantine().unwrap().is_empty());
    let r = e.security_report(&id).unwrap().report.unwrap();
    let clip = r
        .files
        .iter()
        .find(|f| f.path.ends_with("clip.mp4"))
        .unwrap();
    assert_eq!(clip.verdict, Verdict::Suspicious);
    assert!(
        clip.findings
            .iter()
            .any(|f| f.id == "heuristic.disguised_executable")
    );
    assert!(matches!(clip.antivirus, LayerStatus::NotScanned { .. }));
    s.assert_same_files(&save);
    assert_eq!(summary(&e, &id).verdict, Some(Verdict::Suspicious));
    // Antivirus off: the scan is partial, in the list and in the report (QA E8 m2).
    assert!(summary(&e, &id).scan_partial);
    assert!(e.security_report(&id).unwrap().partial);
    let ns = e.network_status();
    assert!(ns.online && ns.bind_interface.is_none() && ns.bound_address.is_none());
    // Antivirus off in test settings: reported as none, without probing AMSI.
    let st = e.deepguard_status().await.unwrap();
    assert_eq!(st.antivirus, None);
    assert!(!st.rules.is_empty());

    e.rescan(&id).await.unwrap();
    assert_eq!(scan_finished(&ev, &id, 2).await, Verdict::Suspicious);

    let off = SettingsPatch {
        deepguard: Some(Deepguard {
            enabled: false,
            ..Default::default()
        }),
        ..Default::default()
    };
    let upd = e.update_settings(off).await.unwrap();
    assert!(upd.restart_required.is_empty());
    assert!(!e.settings().deepguard.enabled);
    assert_eq!(e.rescan(&id).await.unwrap_err().code(), "input.invalid");
    e.shutdown().await.unwrap();
}

use std::sync::atomic::{AtomicU64, Ordering};

fn slow(inner: ScanHook, ms: Arc<AtomicU64>) -> ScanHook {
    ScanHook(Arc::new(move |req| {
        std::thread::sleep(Duration::from_millis(ms.load(Ordering::SeqCst)));
        (inner.0)(req)
    }))
}

struct Q {
    s: Seeder,
    /// Bind it when destructuring (`_root, ..`): `..` drops it at once, deleting the engine's
    /// data and save folders under it (bitfield writes then fail with `storage.io`).
    _root: TempDir,
    data_dir: std::path::PathBuf,
    save: std::path::PathBuf,
    e: Arc<Engine>,
    ev: Arc<Mutex<Vec<EngineEvent>>>,
    id: TorrentId,
    cfg: engine::api::EngineConfig,
}

/// A torrent whose `bad.bin` files were quarantined by the first scan.
async fn quarantined_engine(files: &[(&str, Vec<u8>)]) -> Q {
    let s = seeder_with(files, 16_384, None).await;
    let (root, data_dir, save) = dirs();
    let mut cfg = config(&data_dir, &save, vec![s.addr]);
    cfg.scanner = Some(fake_scanner());
    let e = Engine::start(cfg.clone()).await.unwrap();
    let ev = record(&e);
    let id = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    assert_eq!(scan_finished(&ev, &id, 1).await, Verdict::Malicious);
    Q {
        s,
        _root: root,
        data_dir,
        save,
        e,
        ev,
        id,
        cfg,
    }
}

/// QA E8 M1: a selection that grew (and was being scanned at shutdown) is scanned after a
/// restart; the old "no findings" verdict of the smaller selection is not kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn grown_selection_is_scanned_after_restart() {
    let s = seeder_with(
        &[
            ("good.bin", data(100_000, 1)),
            ("bad.bin", data(200_000, 2)),
        ],
        16_384,
        None,
    )
    .await;
    let (_root, data_dir, save) = dirs();
    let mut cfg = config(&data_dir, &save, vec![]);
    let ms = Arc::new(AtomicU64::new(0));
    cfg.scanner = Some(slow(fake_scanner(), ms.clone()));
    let e = Engine::start(cfg.clone()).await.unwrap();
    let ev = record(&e);
    let paused = engine::api::AddOptions {
        paused: true,
        ..opts(&save, vec![s.addr])
    };
    let id0 = e
        .add(AddSource::TorrentFile(s.torrent.clone()), paused)
        .await
        .unwrap();
    let files = e.details(&id0).unwrap().files.unwrap();
    let gi = files
        .iter()
        .position(|f| f.path.ends_with("good.bin"))
        .unwrap() as u32;
    e.remove(&id0, true).await.unwrap();
    let only_good = engine::api::AddOptions {
        files: Some(vec![gi]),
        ..opts(&save, vec![s.addr])
    };
    let id = e
        .add(AddSource::TorrentFile(s.torrent.clone()), only_good)
        .await
        .unwrap();
    assert_eq!(scan_finished(&ev, &id, 1).await, Verdict::NoFindings);
    ms.store(30_000, Ordering::SeqCst);
    e.set_file_selection(&id, vec![0, 1]).await.unwrap();
    let start = Instant::now();
    while count(&ev, |k| matches!(k, EventKind::ScanStarted { .. })) < 2 {
        assert!(start.elapsed() < WAIT, "no second scan started");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    e.shutdown().await.unwrap();
    drop(e);

    cfg.scanner = Some(fake_scanner());
    let e = Engine::start(cfg).await.unwrap();
    let ev = record(&e);
    assert_eq!(scan_finished(&ev, &id, 1).await, Verdict::Malicious);
    let r = e.security_report(&id).unwrap().report.unwrap();
    assert_eq!(r.files.len(), 2);
    assert!(!selected(&e, &id, "bad.bin"));
    e.shutdown().await.unwrap();
}

/// QA E8: a download that ends straight in Completed (seeding goal 0) or Queued (no seed slot)
/// is scanned too, not only one that passes through Seeding.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn download_ending_in_completed_or_queued_is_scanned() {
    for mode in ["completed", "queued"] {
        let s1 = seeder_with(&[("a.bin", data(100_000, 7))], 16_384, None).await;
        let s = seeder_with(&[("bad.bin", data(200_000, 2))], 16_384, None).await;
        let (_root, data_dir, save) = dirs();
        let mut cfg = config(&data_dir, &save, vec![]);
        match mode {
            "completed" => cfg.settings.seeding.ratio = Some(0.0),
            _ => cfg.settings.queue.max_active_seeds = 1,
        }
        cfg.scanner = Some(fake_scanner());
        let e = Engine::start(cfg).await.unwrap();
        let ev = record(&e);
        if mode == "queued" {
            let id1 = e
                .add(
                    AddSource::TorrentFile(s1.torrent.clone()),
                    opts(&save, vec![s1.addr]),
                )
                .await
                .unwrap();
            scan_finished(&ev, &id1, 1).await;
        }
        let id = e
            .add(
                AddSource::TorrentFile(s.torrent.clone()),
                opts(&save, vec![s.addr]),
            )
            .await
            .unwrap();
        assert_eq!(
            scan_finished(&ev, &id, 1).await,
            Verdict::Malicious,
            "{mode}"
        );
        assert_eq!(e.list_quarantine().unwrap().len(), 1, "{mode}");
        e.shutdown().await.unwrap();
    }
}

/// QA E8 M2: quarantine restore works after the torrent was removed, with or without its files
/// (librqbit's placeholder of the quarantined file goes with the torrent).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restore_after_remove() {
    for delete_files in [false, true] {
        let good = data(100_000, 1);
        let bad = data(200_000, 2);
        let Q {
            e,
            id,
            save,
            s: _s,
            _root,
            ..
        } = quarantined_engine(&[("good.bin", good.clone()), ("bad.bin", bad.clone())]).await;
        wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
        e.remove(&id, delete_files).await.unwrap();
        let good_path = save.join("payload").join("good.bin");
        assert_eq!(
            good_path.exists(),
            !delete_files,
            "only the placeholder goes"
        );
        let q = e.list_quarantine().unwrap();
        assert_eq!(q.len(), 1, "quarantine survives removal");
        e.quarantine_restore(q[0].id).await.unwrap();
        assert_eq!(
            std::fs::read(save.join("payload").join("bad.bin")).unwrap(),
            bad
        );
        if !delete_files {
            assert_eq!(std::fs::read(&good_path).unwrap(), good);
        }
        e.shutdown().await.unwrap();
    }
}

/// QA E8 m1: with every file quarantined, resume is refused instead of "seeding" nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resume_with_every_file_quarantined_is_refused() {
    let Q {
        e,
        id,
        s: _s,
        _root,
        ..
    } = quarantined_engine(&[
        ("bad.bin", data(200_000, 2)),
        ("sub/bad.bin", data(50_000, 3)),
    ])
    .await;
    assert_eq!(e.list_quarantine().unwrap().len(), 2);
    let err = e.resume(&id).await.unwrap_err();
    assert_eq!(err.code(), "input.invalid");
    assert!(err.to_string().contains("quarantined"), "{err}");
    assert_eq!(summary(&e, &id).state, TorrentState::Paused);
    e.shutdown().await.unwrap();
}

/// QA E8 M3: a quarantine move interrupted by a crash is repaired at the next start, and the
/// file never becomes selected again (its deselection is persisted before the move).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interrupted_quarantine_move_is_repaired_at_start() {
    let bad = data(200_000, 2);
    let Q {
        mut e,
        id,
        save,
        data_dir,
        cfg,
        ev,
        s: _s,
        _root,
        ..
    } = quarantined_engine(&[("good.bin", data(100_000, 1)), ("bad.bin", bad.clone())]).await;
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    let qid = e.list_quarantine().unwrap()[0].id;
    let (orig, stored) = (
        save.join("payload").join("bad.bin"),
        data_dir.join("quarantine").join(qid.to_string()),
    );
    assert_eq!(
        count(&ev, |k| matches!(k, EventKind::Quarantined { .. })),
        1
    );
    // copied: crash after the verified copy, before the source was deleted.
    // partial: crash in the middle of the copy (partial stored file, source intact).
    for case in ["copied", "partial"] {
        e.shutdown().await.unwrap();
        drop(e);
        std::fs::write(&orig, &bad).unwrap();
        if case == "partial" {
            std::fs::write(&stored, &bad[..1000]).unwrap();
        }
        e = Engine::start(cfg.clone()).await.unwrap();
        assert_eq!(std::fs::read(&stored).unwrap(), bad, "{case}");
        assert!(std::fs::read(&orig).map_or(true, |b| b != bad), "{case}");
        assert!(!selected(&e, &id, "bad.bin"), "{case}");
        assert_eq!(e.list_quarantine().unwrap().len(), 1, "{case}");
        wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    }
    e.quarantine_restore(qid).await.unwrap();
    assert_eq!(std::fs::read(&orig).unwrap(), bad);
    e.shutdown().await.unwrap();
}
