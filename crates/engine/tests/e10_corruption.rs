//! E10: a lying peer serves corrupted pieces.
//!
//! The liar is a normal librqbit seeder whose payload is corrupted on disk after it verified it,
//! so it keeps advertising every piece and serves wrong bytes for each one.

mod common;

use std::time::{Duration, Instant};

use common::*;
use engine::api::{AddSource, TorrentState};
use tempfile::TempDir;

const PIECE: u32 = 64 * 1024;
const SIZE: usize = 4 * 1024 * 1024;

/// Flips one byte in every piece of the liar's file (the seeder already trusts its bitfield).
fn corrupt_every_piece(s: &Seeder) {
    let p = s.payload.join("data.bin");
    let mut b = std::fs::read(&p).unwrap();
    for i in (0..b.len()).step_by(PIECE as usize) {
        b[i + 7] ^= 0xFF;
    }
    std::fs::write(&p, b).unwrap();
}

async fn liar_and_honest(honest_bps: Option<u32>) -> (Seeder, Seeder) {
    let bytes = data(SIZE, 42);
    let liar = seeder_with(&[("data.bin", bytes.clone())], PIECE, None).await;
    let honest = seeder_with(&[("data.bin", bytes)], PIECE, honest_bps).await;
    assert_eq!(
        liar.id, honest.id,
        "same content must give the same info-hash"
    );
    corrupt_every_piece(&liar);
    (liar, honest)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn corrupted_pieces_are_rejected_and_redownloaded() {
    // Honest seeder throttled, so the unthrottled liar gets most first requests.
    let (liar, honest) = liar_and_honest(Some(1024 * 1024)).await;
    let root = TempDir::with_prefix("lt-e10c").unwrap();
    let (data_dir, save) = (root.path().join("data"), root.path().join("out"));
    std::fs::create_dir_all(&save).unwrap();
    let peers = vec![liar.addr, honest.addr];
    let e = engine(&data_dir, &save, peers.clone()).await;
    let id = e
        .add(
            AddSource::TorrentFile(honest.torrent.clone()),
            opts(&save, peers),
        )
        .await
        .unwrap();
    let t0 = Instant::now();
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    let d = e.details(&id).unwrap();
    println!(
        "E10_CORRUPTION done in {:.1}s, hash_failed_pieces={}, pieces={}",
        t0.elapsed().as_secs_f32(),
        d.hash_failed_pieces,
        SIZE / PIECE as usize
    );
    assert!(
        d.hash_failed_pieces > 0,
        "the liar was never asked for a piece"
    );
    assert_eq!(d.summary.progress_bytes, SIZE as u64);
    honest.assert_same_files(&save);
    e.shutdown().await.unwrap();
}

/// Only the liar: nothing may be counted as verified, nothing persisted as had, no Error state.
/// Prints how often the liar is retried (the engine disconnects but does not ban it).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn liar_only_never_yields_verified_bytes() {
    let (liar, _honest) = liar_and_honest(None).await;
    let root = TempDir::with_prefix("lt-e10c").unwrap();
    let (data_dir, save) = (root.path().join("data"), root.path().join("out"));
    std::fs::create_dir_all(&save).unwrap();
    let e = engine(&data_dir, &save, vec![liar.addr]).await;
    let id = e
        .add(
            AddSource::TorrentFile(liar.torrent.clone()),
            opts(&save, vec![liar.addr]),
        )
        .await
        .unwrap();
    let mut samples = vec![];
    for _ in 0..8 {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let d = e.details(&id).unwrap();
        samples.push((d.hash_failed_pieces, e.peers(&id).unwrap().len()));
        assert_eq!(
            d.summary.progress_bytes, 0,
            "a corrupted piece was accepted"
        );
        assert!(
            !matches!(
                d.summary.state,
                TorrentState::Error { .. } | TorrentState::Seeding
            ),
            "{:?}",
            d.summary.state
        );
    }
    println!("E10_LIAR (hash_failed, live peers) every 5 s: {samples:?}");
    assert!(samples.last().unwrap().0 > 0, "the liar was never asked");
    e.shutdown().await.unwrap();
    assert_eq!(
        claimed_bytes(&data_dir, &liar).unwrap_or(0),
        0,
        "the stored bitfield claims corrupted pieces"
    );
}
