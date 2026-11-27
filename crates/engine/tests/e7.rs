//! E7 (rate limits, file selection, seeding goals, queue, interface binding) and the QA E6
//! regressions F1(b), F3, F4. Local seeders only; no internet.

mod common;

use std::{
    io::{Seek, SeekFrom, Write},
    net::IpAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use common::*;
use engine::{
    Engine,
    api::{
        AddSource, BindResolver, EventKind, Limits, Network, Queue, SettingsPatch, TorrentOptions,
        TorrentState,
    },
};
use tempfile::TempDir;

fn dirs(prefix: &str) -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let root = TempDir::with_prefix(prefix).unwrap();
    let (data, save) = (root.path().join("data"), root.path().join("out"));
    std::fs::create_dir_all(&save).unwrap();
    (root, data, save)
}

fn is_checking(s: &engine::api::TorrentSummary) -> bool {
    matches!(s.state, TorrentState::Checking { .. })
}

/// Collects notice codes from the event stream.
fn notices(e: &Engine) -> Arc<Mutex<Vec<&'static str>>> {
    let out = Arc::new(Mutex::new(Vec::new()));
    let mut rx = e.subscribe();
    let o = out.clone();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    if let EventKind::Notice { code, .. } = ev.kind {
                        o.lock().unwrap().push(code);
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => return,
            }
        }
    });
    out
}

async fn wait_notice(n: &Mutex<Vec<&'static str>>, code: &str) {
    let start = std::time::Instant::now();
    while !n.lock().unwrap().contains(&code) {
        assert!(
            start.elapsed() < WAIT,
            "no notice {code}: {:?}",
            n.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rate_limit_changes_apply_at_runtime() {
    let s = seeder(&[("big.bin", 4 * 1024 * 1024)], 101, 16_384, None).await;
    let (_root, data, save) = dirs("lt-e7");
    let e = engine(&data, &save, vec![]).await;
    let limit = |k| SettingsPatch {
        limits: Some(Limits {
            down_kibps: k,
            up_kibps: None,
        }),
        ..Default::default()
    };
    let upd = e.update_settings(limit(Some(128))).await.unwrap();
    assert!(upd.restart_required.is_empty());
    let id = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    wait_for(&e, &id, WAIT, |t| {
        t.state == TorrentState::Downloading && t.progress_bytes > 0
    })
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    // Unlimited, 4 MiB over loopback takes well under a second; 128 KiB/s allows ~0.5 MiB here.
    let p = summary(&e, &id).progress_bytes;
    assert!(p < 2 * 1024 * 1024, "limit not applied: {p} B after 3 s");
    e.update_settings(limit(None)).await.unwrap();
    wait_for(
        &e,
        &id,
        Duration::from_secs(20),
        state_is(TorrentState::Seeding),
    )
    .await;
    e.shutdown().await.unwrap();
    s.assert_same_files(&save);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn file_selection_downloads_only_chosen_files_and_persists() {
    let files = &[("a.bin", 300_007), ("b.bin", 200_003), ("c.bin", 50_001)];
    let s = seeder(files, 102, 16_384, None).await;
    let (_root, data, save) = dirs("lt-e7");
    let e = engine(&data, &save, vec![s.addr]).await;
    let mut o = opts(&save, vec![s.addr]);
    o.paused = true;
    let id = e
        .add(AddSource::TorrentFile(s.torrent.clone()), o)
        .await
        .unwrap();
    wait_for(&e, &id, WAIT, state_is(TorrentState::Paused)).await;
    let code = |r: Result<(), engine::api::EngineError>| r.unwrap_err().code();
    assert_eq!(
        code(e.set_file_selection(&id, vec![]).await),
        "input.invalid"
    );
    assert_eq!(
        code(e.set_file_selection(&id, vec![3]).await),
        "input.invalid"
    );
    e.set_file_selection(&id, vec![2, 0, 2]).await.unwrap();
    e.resume(&id).await.unwrap();
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    for (rel, want) in [("a.bin", true), ("c.bin", true)] {
        let got = std::fs::read(save.join("payload").join(rel)).unwrap();
        assert_eq!(got == std::fs::read(s.payload.join(rel)).unwrap(), want);
    }
    let sel = |e: &Engine| -> Vec<bool> {
        let d = e.details(&id).unwrap();
        d.files.unwrap().iter().map(|f| f.selected).collect()
    };
    assert_eq!(sel(&e), [true, false, true]);
    e.shutdown().await.unwrap();

    // Restored with the same selection, and changeable while running.
    let e = engine(&data, &save, vec![s.addr]).await;
    assert_eq!(sel(&e), [true, false, true]);
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    e.set_file_selection(&id, vec![0, 1, 2]).await.unwrap();
    assert_eq!(sel(&e), [true, true, true]);
    wait_for(&e, &id, WAIT, |t| {
        t.state == TorrentState::Seeding && t.progress_bytes == s.total()
    })
    .await;
    e.shutdown().await.unwrap();
    s.assert_same_files(&save);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn seeding_goal_completes_persists_and_counts() {
    let s = seeder(&[("a.bin", 200_003)], 103, 16_384, None).await;
    let (_root, data, save) = dirs("lt-e7");
    let e = engine(&data, &save, vec![]).await;
    let id = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let d = e.details(&id).unwrap();
    assert!(d.downloaded_total >= s.total(), "{d:?}");
    assert!(d.seeding_secs >= 1, "seeding time not counted: {d:?}");
    assert_eq!(d.ratio, 0.0);
    assert_eq!(
        e.set_torrent_options(
            &id,
            TorrentOptions {
                seed_ratio: Some(-1.0),
                seed_minutes: None
            }
        )
        .await
        .unwrap_err()
        .code(),
        "input.invalid"
    );
    // Ratio 0 is reached at once (per-torrent value overrides the unset global one).
    let goal = TorrentOptions {
        seed_ratio: Some(0.0),
        seed_minutes: None,
    };
    e.set_torrent_options(&id, goal).await.unwrap();
    wait_for(&e, &id, WAIT, state_is(TorrentState::Completed)).await;
    e.shutdown().await.unwrap();

    let e = engine(&data, &save, vec![]).await;
    let d = e.details(&id).unwrap();
    assert_eq!(d.options, goal);
    assert!(
        d.seeding_secs >= 1 && d.downloaded_total >= s.total(),
        "{d:?}"
    );
    wait_for(&e, &id, WAIT, state_is(TorrentState::Completed)).await;
    // Without a goal, resume seeds again.
    e.set_torrent_options(&id, TorrentOptions::default())
        .await
        .unwrap();
    e.resume(&id).await.unwrap();
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    e.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queue_limits_slots_and_moves() {
    // Throttled so both are still downloading while the queue is checked.
    let a = seeder(&[("a.bin", 4 * 1024 * 1024)], 104, 16_384, Some(256 * 1024)).await;
    let b = seeder(&[("b.bin", 4 * 1024 * 1024)], 105, 16_384, Some(256 * 1024)).await;
    let (_root, data, save) = dirs("lt-e7");
    let e = engine(&data, &save, vec![]).await;
    e.update_settings(SettingsPatch {
        queue: Some(Queue {
            max_active_downloads: 1,
            max_active_seeds: 0,
        }),
        ..Default::default()
    })
    .await
    .unwrap();
    let add = |s: &Seeder| {
        e.add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
    };
    let ia = add(&a).await.unwrap();
    let ib = add(&b).await.unwrap();
    wait_for(&e, &ia, WAIT, state_is(TorrentState::Downloading)).await;
    wait_for(&e, &ib, WAIT, state_is(TorrentState::Queued)).await;
    assert_eq!(e.details(&ib).unwrap().queue_position, 1);

    e.move_in_queue(&ib, 0).await.unwrap();
    wait_for(&e, &ib, WAIT, state_is(TorrentState::Downloading)).await;
    wait_for(&e, &ia, WAIT, state_is(TorrentState::Queued)).await;
    assert_eq!(e.details(&ia).unwrap().queue_position, 1);

    // A user pause frees the slot; the paused torrent is never started by the queue.
    e.pause(&ib).await.unwrap();
    wait_for(&e, &ia, WAIT, state_is(TorrentState::Downloading)).await;
    e.shutdown().await.unwrap();

    let e = engine(&data, &save, vec![a.addr]).await;
    assert_eq!(e.details(&ib).unwrap().queue_position, 0);
    wait_for(&e, &ia, WAIT, state_is(TorrentState::Seeding)).await;
    assert_eq!(summary(&e, &ib).state, TorrentState::Paused);
    e.shutdown().await.unwrap();
    a.assert_same_files(&save);
}

/// Bind by IP (test resolver) to 127.0.0.2; the seeder on 127.0.0.1 must see that address.
/// The address disappearing pauses everything with `network.interface_down`; its return
/// recreates the session (`network.interface_up`) and the download completes. A start while
/// the address is missing runs nothing until it appears (fail closed).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bound_interface_down_pauses_and_up_resumes() {
    let bind: IpAddr = "127.0.0.2".parse().unwrap();
    let s = seeder(
        &[("big.bin", 4 * 1024 * 1024)],
        106,
        16_384,
        Some(512 * 1024),
    )
    .await;
    let (_root, data, save) = dirs("lt-e7");
    let current = Arc::new(Mutex::new(Some(bind)));
    let mut cfg = config(&data, &save, vec![s.addr]);
    cfg.settings.network = Network {
        bind_interface: Some("test-vpn".into()),
        kill_switch: true,
        ..Default::default()
    };
    let c = current.clone();
    cfg.bind_resolver = Some(BindResolver(Arc::new(move |name: &str| {
        assert_eq!(name, "test-vpn");
        *c.lock().unwrap()
    })));
    let e = Engine::start(cfg.clone()).await.unwrap();
    let n = notices(&e);
    let id = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    wait_for(&e, &id, WAIT, |t| {
        t.state == TorrentState::Downloading && t.progress_bytes > 0
    })
    .await;
    let seen: Vec<String> = s
        .session
        .with_torrents(|t| t.next().unwrap().1.clone())
        .live()
        .unwrap()
        .per_peer_stats_snapshot(Default::default())
        .peers
        .into_keys()
        .collect();
    assert!(!seen.is_empty());
    assert!(
        seen.iter().all(|a| a.starts_with("127.0.0.2:")),
        "connections not from the bound address: {seen:?}"
    );

    *current.lock().unwrap() = None;
    // (Paused may show briefly while the session stops.)
    let down = TorrentState::Error {
        code: "network.interface_down",
    };
    wait_for(&e, &id, WAIT, state_is(down)).await;
    wait_notice(&n, "network.interface_down").await;
    let p = summary(&e, &id).progress_bytes;
    assert!(p < s.total(), "finished before the interface went down");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        summary(&e, &id).progress_bytes,
        p,
        "transfer continued while down"
    );

    *current.lock().unwrap() = Some(bind);
    wait_notice(&n, "network.interface_up").await;
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    e.shutdown().await.unwrap();
    s.assert_same_files(&save);

    // Fail closed at start: address missing -> no session, nothing runs.
    *current.lock().unwrap() = None;
    let e = Engine::start(cfg).await.unwrap();
    let n = notices(&e);
    assert_eq!(
        summary(&e, &id).state,
        TorrentState::Error {
            code: "network.interface_down"
        }
    );
    wait_notice(&n, "network.interface_down").await;
    *current.lock().unwrap() = Some(bind);
    wait_notice(&n, "network.interface_up").await;
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    e.shutdown().await.unwrap();
}

/// QA E6 F1(b): a bitfield left behind by a remove must not let a `use_existing_files` re-add
/// skip the full check. The stale file is put back by hand, so the test does not depend on the
/// vendor flusher race.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn readd_with_existing_files_ignores_stale_bitfield() {
    let s = seeder(&[("big.bin", 2 * 1024 * 1024)], 107, 16_384, None).await;
    let (_root, data, save) = dirs("lt-e7");
    let e = engine(&data, &save, vec![]).await;
    let id = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    let bitv = data.join("fastresume").join(format!("{id}.bitv"));
    let start = std::time::Instant::now();
    while claimed_bytes(&data, &s) != Some(s.total()) {
        assert!(start.elapsed() < WAIT, "bitfield never claimed everything");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let stale = std::fs::read(&bitv).unwrap();
    e.remove(&id, false).await.unwrap();
    std::fs::write(&bitv, &stale).unwrap();
    // Corrupt one piece in the middle (fastresume validation only spot-checks).
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .open(save.join("payload").join("big.bin"))
        .unwrap();
    f.seek(SeekFrom::Start(64 * 16_384 + 100)).unwrap();
    f.write_all(&[0xAA; 64]).unwrap();
    drop(f);

    let mut o = opts(&save, vec![]); // no peers: the bad piece cannot be re-downloaded
    o.use_existing_files = true;
    let id = e
        .add(AddSource::TorrentFile(s.torrent.clone()), o)
        .await
        .unwrap();
    let t = wait_for(&e, &id, WAIT, |t| !is_checking(t)).await;
    assert_eq!(t.state, TorrentState::Downloading, "{t:?}");
    assert_eq!(t.progress_bytes, s.total() - 16_384, "{t:?}");
    e.shutdown().await.unwrap();
}

/// QA E6 F3: a second engine on the same data dir is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn second_instance_on_same_data_dir_is_refused() {
    let (_root, data, save) = dirs("lt-e7");
    let e = engine(&data, &save, vec![]).await;
    let err = Engine::start(config(&data, &save, vec![]))
        .await
        .err()
        .expect("second instance must not start");
    assert_eq!(err.code(), "storage.file_locked");
    e.shutdown().await.unwrap();
    engine(&data, &save, vec![]).await.shutdown().await.unwrap();
}

/// QA E6 F4: a restored torrent whose save folder vanished goes to Error instead of recreating
/// the folder; Resume retries once the folder is back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restore_with_missing_save_folder_errors_until_it_is_back() {
    let s = seeder(
        &[("a.bin", 100_003), ("sub/b.bin", 70_001)],
        108,
        16_384,
        None,
    )
    .await;
    let (root, data, save) = dirs("lt-e7");
    let dl = root.path().join("dl");
    std::fs::create_dir_all(&dl).unwrap();
    let e = engine(&data, &dl, vec![s.addr]).await;
    let id = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    e.shutdown().await.unwrap();
    std::fs::remove_dir_all(&save).unwrap();

    let e = engine(&data, &dl, vec![s.addr]).await;
    let missing = TorrentState::Error {
        code: "storage.path_missing",
    };
    assert_eq!(summary(&e, &id).state, missing);
    assert_eq!(
        e.resume(&id).await.unwrap_err().code(),
        "storage.path_missing"
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!save.exists(), "the missing folder was recreated");
    assert_eq!(summary(&e, &id).state, missing);

    std::fs::create_dir_all(&save).unwrap();
    e.resume(&id).await.unwrap();
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    e.shutdown().await.unwrap();
    s.assert_same_files(&save);
}
