//! E10: a torrent with 5 000 small files downloads, restores after a restart and stays intact.

mod common;

use std::time::{Duration, Instant};

use common::*;
use engine::api::{AddSource, TorrentState};
use tempfile::TempDir;

const FILES: usize = 5_000;
/// Generous bounds for a debug build; the measured times are printed.
const DOWNLOAD_WITHIN: Duration = Duration::from_secs(300);
const RESTORE_WITHIN: Duration = Duration::from_secs(60);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn five_thousand_files_download_and_restore() {
    let names: Vec<String> = (0..FILES)
        .map(|i| format!("d{:02}/f{i:04}.bin", i / 100))
        .collect();
    let files: Vec<(&str, usize)> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), 500 + (i * 37) % 3000))
        .collect();
    let t0 = Instant::now();
    let s = seeder(&files, 9, 16 * 1024, None).await;
    let seed_secs = t0.elapsed().as_secs_f32();

    let root = TempDir::with_prefix("lt-e10m").unwrap();
    let (data_dir, save) = (root.path().join("data"), root.path().join("out"));
    std::fs::create_dir_all(&save).unwrap();
    let e = engine(&data_dir, &save, vec![s.addr]).await;
    let t1 = Instant::now();
    let id = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    let add_secs = t1.elapsed().as_secs_f32();
    wait_for(&e, &id, DOWNLOAD_WITHIN, state_is(TorrentState::Seeding)).await;
    let dl_secs = t1.elapsed().as_secs_f32();
    assert_eq!(e.details(&id).unwrap().files.unwrap().len(), FILES);
    e.shutdown().await.unwrap();
    drop(e);

    // Restart without peers: everything must come back from the stored state alone.
    let t2 = Instant::now();
    let e = engine(&data_dir, &save, vec![]).await;
    let start_secs = t2.elapsed().as_secs_f32();
    let r = wait_for(&e, &id, RESTORE_WITHIN, state_is(TorrentState::Seeding)).await;
    let restore_secs = t2.elapsed().as_secs_f32();
    assert_eq!(r.progress_bytes, s.total());
    e.shutdown().await.unwrap();
    s.assert_same_files(&save);
    println!(
        "E10_MANY_FILES files={FILES} bytes={} seeder_setup={seed_secs:.1}s add={add_secs:.2}s \
         download={dl_secs:.1}s engine_start={start_secs:.2}s restore_to_seeding={restore_secs:.1}s",
        s.total()
    );
}
