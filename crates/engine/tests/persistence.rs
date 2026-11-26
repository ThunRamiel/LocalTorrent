//! E6: restart round trips through SQLite and fastresume, against local seeders (no internet).

mod common;

use common::*;
use engine::{
    api::{AddSource, Language, SettingsPatch, TorrentState},
    storage::{DesiredState, Store},
};
use tempfile::TempDir;

const SMALL: &[(&str, usize)] = &[
    ("a.bin", 100_003),
    ("sub/b.bin", 70_001),
    ("sub/deeper/c.txt", 1_234),
];

/// Two torrents (a .torrent and a magnet): one downloaded to completion, one paused midway.
/// After shutdown and a restart with no peers, both come back in the same state, the completed
/// one seeds without downloading anything, and settings and ratio counters are preserved.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_round_trip_keeps_torrents_states_settings_and_counters() {
    let done = seeder(SMALL, 1, 16_384, None).await;
    // Throttled and larger, so it is still downloading when paused.
    let slow = seeder(&[("big.bin", 4 * 1024 * 1024)], 2, 16_384, Some(256 * 1024)).await;
    let root = TempDir::with_prefix("lt-persist").unwrap();
    let (data, save) = (root.path().join("data"), root.path().join("out"));
    std::fs::create_dir_all(&save).unwrap();

    let e = engine(&data, &save, vec![]).await;
    let a = e
        .add(
            AddSource::TorrentFile(done.torrent.clone()),
            opts(&save, vec![done.addr]),
        )
        .await
        .unwrap();
    let b = e
        .add(
            AddSource::Magnet(format!("magnet:?xt=urn:btih:{}", slow.id)),
            opts(&save, vec![slow.addr]),
        )
        .await
        .unwrap();
    wait_for(&e, &a, WAIT, state_is(TorrentState::Seeding)).await;
    wait_for(&e, &b, WAIT, |s| {
        s.state == TorrentState::Downloading && s.progress_bytes > 0
    })
    .await;
    e.pause(&b).await.unwrap();
    e.pause(&b).await.unwrap();
    let paused_progress = summary(&e, &b).progress_bytes;
    assert!(paused_progress < slow.total(), "paused too late");
    let upd = e
        .update_settings(SettingsPatch {
            language: Some(Language::Pl),
            listen_port: Some(40_123),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(upd.restart_required, ["listenPort"]);
    e.shutdown().await.unwrap();

    let rows = Store::open(&data.join("localtorrent.db"))
        .unwrap()
        .torrents()
        .unwrap();
    let row = |id| rows.iter().find(|r| r.id == id).unwrap();
    assert_eq!(row(a.clone()).desired_state, DesiredState::Running);
    assert_eq!(row(b.clone()).desired_state, DesiredState::Paused);
    assert!(row(a.clone()).owns_files && row(b.clone()).owns_files);
    assert!(row(a.clone()).completed_at.is_some());
    assert!(
        row(b.clone()).metainfo.is_some(),
        "resolved magnet keeps its metainfo"
    );
    let downloaded_a = row(a.clone()).downloaded;
    assert!(
        downloaded_a >= done.total(),
        "downloaded counter {downloaded_a} < {}",
        done.total()
    );
    drop(rows);

    // Restart without peers: nothing can be downloaded.
    let e = engine(&data, &save, vec![]).await;
    let ids: Vec<_> = e.list().into_iter().map(|t| t.id).collect();
    assert_eq!(ids.len(), 2, "restored before the first list(): {ids:?}");
    wait_for(&e, &a, WAIT, state_is(TorrentState::Seeding)).await;
    let sb = wait_for(&e, &b, WAIT, state_is(TorrentState::Paused)).await;
    assert!(
        sb.progress_bytes >= paused_progress.saturating_sub(u64::from(slow.piece_len)),
        "paused torrent lost progress: {} < {paused_progress}",
        sb.progress_bytes
    );
    let s = e.settings();
    assert_eq!((s.language, s.listen_port), (Language::Pl, 40_123));
    done.assert_same_files(&save);
    e.shutdown().await.unwrap();

    // No double counting across restarts.
    let rows = Store::open(&data.join("localtorrent.db"))
        .unwrap()
        .torrents()
        .unwrap();
    assert_eq!(
        rows.iter().find(|r| r.id == a).unwrap().downloaded,
        downloaded_a
    );
}

/// A magnet still resolving at shutdown is stored without metainfo and resolves again on start.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restored_magnet_without_metadata_resumes_resolution() {
    let s = seeder(SMALL, 3, 16_384, None).await;
    let (peer, silent) = silent_peer().await;
    let root = TempDir::with_prefix("lt-persist").unwrap();
    let (data, save) = (root.path().join("data"), root.path().join("out"));
    std::fs::create_dir_all(&save).unwrap();

    let e = engine(&data, &save, vec![]).await;
    let id = e
        .add(
            AddSource::Magnet(s.id.to_string()),
            opts(&save, vec![silent]),
        )
        .await
        .unwrap();
    assert_eq!(summary(&e, &id).state, TorrentState::FetchingMetadata);
    e.shutdown().await.unwrap();
    peer.abort();

    let e = engine(&data, &save, vec![s.addr]).await;
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    s.assert_same_files(&save);
    e.shutdown().await.unwrap();
}

/// Data deleted while the app was stopped is detected despite the stored "complete" bitfield
/// (vendor patch 9) and downloaded again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_deleted_while_stopped_are_downloaded_again() {
    let s = seeder(SMALL, 4, 16_384, None).await;
    let root = TempDir::with_prefix("lt-persist").unwrap();
    let (data, save) = (root.path().join("data"), root.path().join("out"));
    std::fs::create_dir_all(&save).unwrap();

    let e = engine(&data, &save, vec![]).await;
    let id = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    e.shutdown().await.unwrap();
    if engine::core::FASTRESUME {
        assert_eq!(claimed_bytes(&data, &s), Some(s.total()));
    }

    std::fs::remove_file(save.join("payload").join("sub").join("b.bin")).unwrap();
    let e = engine(&data, &save, vec![s.addr]).await;
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    s.assert_same_files(&save);
    e.shutdown().await.unwrap();
}

/// Graceful shutdown mid-download writes the final bitfield (librqbit itself flushes only every
/// 16 MiB): a restart without peers shows at least the progress seen before shutdown.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn graceful_shutdown_flushes_the_bitfield() {
    if !engine::core::FASTRESUME {
        eprintln!("skipped: fastresume is off (engine::core::FASTRESUME)");
        return;
    }
    let s = seeder(
        &[("big.bin", 12 * 1024 * 1024)],
        5,
        32_768,
        Some(2 * 1024 * 1024),
    )
    .await;
    let root = TempDir::with_prefix("lt-persist").unwrap();
    let (data, save) = (root.path().join("data"), root.path().join("out"));
    std::fs::create_dir_all(&save).unwrap();

    let e = engine(&data, &save, vec![]).await;
    let id = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    // Downloading, not Checking: during the initial check progress_bytes counts checked bytes,
    // and a shutdown then interrupts the check before any bitfield exists.
    let before = wait_for(&e, &id, WAIT, |t| {
        t.state == TorrentState::Downloading && t.progress_bytes >= 2 * 1024 * 1024
    })
    .await
    .progress_bytes;
    assert!(before < s.total(), "finished before shutdown");
    e.shutdown().await.unwrap();
    let claimed = claimed_bytes(&data, &s).expect("bitfield file");
    assert!(
        claimed >= before,
        "bitfield claims {claimed} bytes, progress before shutdown was {before}"
    );

    let e = engine(&data, &save, vec![]).await;
    let after = wait_for(&e, &id, WAIT, |t| t.state == TorrentState::Downloading)
        .await
        .progress_bytes;
    assert!(after >= before, "progress after restart {after} < {before}");
    e.shutdown().await.unwrap();
}
