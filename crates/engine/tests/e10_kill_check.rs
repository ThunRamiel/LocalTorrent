//! E10: an Engine killed hard (TerminateProcess) while Checking existing files never claims a
//! piece it did not verify and never damages the data.
//!
//! The save folder holds the full payload except one corrupted piece. The child (this binary,
//! `kill_check_helper`) adds it with `use_existing_files` and is killed at increasing points of
//! the check; the restart is killed again. The last restart, in-process and without peers, must
//! end with exactly everything except the corrupted piece verified, and the good bytes unchanged.

mod common;

use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

use common::*;
use engine::api::{AddOptions, AddSource, TorrentState};
use librqbit::{CreateTorrentOptions, create_torrent, spawn_utils::BlockingSpawner};
use tempfile::TempDir;

const SIZE: usize = 256 * 1024 * 1024;
const PIECE: u32 = 256 * 1024;
const BAD_PIECE: usize = 700; // ~70 % into the file
const KILL_AT: [f64; 3] = [0.15, 0.40, 0.65];

#[test]
#[ignore = "child process of kill_during_checking_never_claims_unverified_pieces"]
fn kill_check_helper() {
    let Ok(data) = std::env::var("LT_KC_DATA") else {
        return;
    };
    let save = PathBuf::from(std::env::var("LT_KC_SAVE").unwrap());
    let torrent = std::fs::read(std::env::var("LT_KC_TORRENT").unwrap()).unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async move {
        let e = engine(&PathBuf::from(data), &save, vec![]).await;
        if e.list().is_empty() {
            let o = AddOptions {
                use_existing_files: true,
                ..opts(&save, vec![])
            };
            e.add(AddSource::TorrentFile(torrent), o).await.unwrap();
        }
        loop {
            let t = &e.list()[0];
            match t.state {
                TorrentState::Checking { .. } => println!("LT_CHECK {}", t.progress_bytes),
                ref s => println!("LT_OTHER {s:?}"),
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
}

/// Runs the child until its check passed `at` bytes, then kills it. Returns the last progress.
fn run_and_kill(env: &[(&str, String)], at: u64) -> Result<u64, String> {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "kill_check_helper",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .envs(env.iter().map(|(k, v)| (*k, v.as_str())))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let out = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let start = Instant::now();
    let mut seen_check = false;
    let res = loop {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(l) => {
                if let Some(p) = l.strip_prefix("LT_CHECK ") {
                    seen_check = true;
                    let p: u64 = p.trim().parse().unwrap();
                    if p >= at {
                        break Ok(p);
                    }
                } else if seen_check && l.starts_with("LT_OTHER") {
                    break Err(format!("check finished before {at} B: {l}"));
                }
            }
            Err(_) if start.elapsed() > WAIT => break Err(format!("stuck, waiting for {at} B")),
            Err(_) => {}
        }
    };
    let _ = child.kill(); // TerminateProcess: no shutdown, no flush
    child.wait().unwrap();
    res
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn kill_during_checking_never_claims_unverified_pieces() {
    let root = TempDir::with_prefix("lt-e10k").unwrap();
    let (data_dir, save) = (root.path().join("data"), root.path().join("out"));
    let file = save.join("payload").join("big.bin");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let original = data(SIZE, 77);
    std::fs::write(&file, &original).unwrap();
    let created = create_torrent(
        &save.join("payload"),
        CreateTorrentOptions {
            piece_length: Some(PIECE),
            ..Default::default()
        },
        &BlockingSpawner::new(1),
    )
    .await
    .unwrap();
    let torrent_file = root.path().join("t.torrent");
    std::fs::write(&torrent_file, created.as_bytes().unwrap()).unwrap();
    // Corrupt one piece after hashing: the check must never accept it.
    let mut damaged = original.clone();
    damaged[BAD_PIECE * PIECE as usize + 123] ^= 0xFF;
    std::fs::write(&file, &damaged).unwrap();

    let env = [
        ("LT_KC_DATA", data_dir.display().to_string()),
        ("LT_KC_SAVE", save.display().to_string()),
        ("LT_KC_TORRENT", torrent_file.display().to_string()),
    ];
    let mut report = vec![];
    for share in KILL_AT {
        let at = (SIZE as f64 * share) as u64;
        let r = run_and_kill(&env, at);
        println!("E10_KILL_CHECK target {at} B -> {r:?}");
        report.push(format!("{share}: {r:?}"));
        r.unwrap_or_else(|e| panic!("{e}; {report:#?}"));
    }

    // Final restart in-process, no peers: the check must finish and find all but one piece.
    let t0 = Instant::now();
    let e = engine(&data_dir, &save, vec![]).await;
    let id = e.list()[0].id.clone();
    let s = wait_for(&e, &id, WAIT, |t| {
        !matches!(t.state, TorrentState::Checking { .. })
    })
    .await;
    println!(
        "E10_KILL_CHECK final state {:?}, progress {} of {} B, check {:.1}s",
        s.state,
        s.progress_bytes,
        SIZE,
        t0.elapsed().as_secs_f32()
    );
    assert!(!matches!(s.state, TorrentState::Error { .. }), "{s:#?}");
    assert_eq!(
        s.progress_bytes,
        (SIZE - PIECE as usize) as u64,
        "exactly the corrupted piece must be missing"
    );
    e.shutdown().await.unwrap();
    assert!(
        std::fs::read(&file).unwrap() == damaged,
        "the check changed file bytes"
    );
}
