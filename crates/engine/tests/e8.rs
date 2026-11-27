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
                EventKind::ScanFinished { id: i, verdict } if i == id => Some(*verdict),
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
