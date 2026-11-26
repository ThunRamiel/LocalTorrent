//! QA E6 F1 regressions: `remove` must not leave a fastresume bitfield behind, and a later
//! "use existing files" add must re-check the data instead of trusting stale state.
mod common;

use std::{
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use common::*;
use engine::api::{AddSource, TorrentState};
use tempfile::TempDir;

const PIECE: usize = 16_384;

fn bitv(data: &Path, s: &Seeder) -> PathBuf {
    data.join("fastresume").join(format!("{}.bitv", s.id))
}

/// The dropped torrent's final bitv flush used to land after `Session::delete` cleared the
/// file and bring it back (5/5 runs in QA).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_remove_leaves_no_bitfield() {
    let mut stale = 0;
    for i in 0..5 {
        let s = seeder(
            &[("big.bin", 8 * 1024 * 1024)],
            40 + i,
            PIECE as u32,
            Some(1024 * 1024),
        )
        .await;
        let root = TempDir::with_prefix("lt-qa").unwrap();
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
        wait_for(&e, &id, WAIT, |t| {
            t.state == TorrentState::Downloading && t.progress_bytes >= 1024 * 1024
        })
        .await;
        e.remove(&id, false).await.unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
        let exists = bitv(&data, &s).exists();
        println!(
            "iteration {i}: bitfield after remove exists={exists} claimed={:?}",
            claimed_bytes(&data, &s)
        );
        stale += usize::from(exists);
        e.shutdown().await.unwrap();
    }
    assert_eq!(
        stale, 0,
        "stale bitfield left after remove in {stale}/5 runs"
    );
}

/// Contract §3: `use_existing_files` means a full re-check. A downloaded piece in the middle
/// of the file is corrupted between remove and re-add (spot checks would miss it); the
/// result must still match the source.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_readd_use_existing_trusts_stale_bitfield() {
    let s = seeder(
        &[("big.bin", 8 * 1024 * 1024)],
        70,
        PIECE as u32,
        Some(1024 * 1024),
    )
    .await;
    let root = TempDir::with_prefix("lt-qa").unwrap();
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
    wait_for(&e, &id, WAIT, |t| {
        t.state == TorrentState::Downloading && t.progress_bytes >= 2 * 1024 * 1024
    })
    .await;
    e.remove(&id, false).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;

    // Downloaded pieces are the ones that already match the source.
    let file = save.join("payload").join("big.bin");
    let (src, got) = (
        std::fs::read(s.payload.join("big.bin")).unwrap(),
        std::fs::read(&file).unwrap(),
    );
    let have: Vec<usize> = (0..src.len() / PIECE)
        .filter(|p| got.get(p * PIECE..(p + 1) * PIECE) == Some(&src[p * PIECE..(p + 1) * PIECE]))
        .collect();
    assert!(have.len() >= 3, "too few pieces downloaded: {}", have.len());
    let victim = have[have.len() / 2];
    let mut f = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
    f.seek(SeekFrom::Start((victim * PIECE + 100) as u64))
        .unwrap();
    f.write_all(&[0xAA; 64]).unwrap();
    drop(f);
    println!(
        "downloaded pieces {}, corrupted piece {victim}, bitfield present={}",
        have.len(),
        bitv(&data, &s).exists()
    );

    let mut o = opts(&save, vec![s.addr]);
    o.use_existing_files = true;
    let id = e
        .add(AddSource::TorrentFile(s.torrent.clone()), o)
        .await
        .unwrap();
    let t = wait_for(&e, &id, WAIT, |t| {
        !matches!(t.state, TorrentState::Checking { .. })
    })
    .await;
    println!(
        "after re-add: state={:?} progress={}",
        t.state, t.progress_bytes
    );
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    e.shutdown().await.unwrap();
    s.assert_same_files(&save);
}
