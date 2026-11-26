//! E6 acceptance: an Engine killed hard (TerminateProcess) mid-download loses no data.
//!
//! The parent re-runs this test binary as a child (`kill_helper`, selected by env vars) which
//! downloads from a throttled seeder in the parent. The parent kills it at increasing progress
//! points, checks after each kill what a restart resumes from, and finally completes the
//! download in-process and compares every byte.

mod common;

use std::{
    io::{BufRead, BufReader},
    net::SocketAddr,
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

use common::*;
use engine::api::{AddSource, TorrentState};
use tempfile::TempDir;

const SIZE: usize = 64 * 1024 * 1024;
const PIECE: u32 = 64 * 1024;
/// Seeder upload limit: the whole torrent takes ~8 s, so kills land mid-download.
const RATE: u32 = 8 * 1024 * 1024;
/// Kill points as a share of the torrent (deterministic, so a failure can be reproduced).
const KILL_AT: [f64; 5] = [0.12, 0.30, 0.45, 0.62, 0.80];

#[test]
#[ignore = "child process of kill_during_download_never_corrupts_data"]
fn kill_helper() {
    let Ok(data) = std::env::var("LT_KILL_DATA") else {
        return;
    };
    let env = |k: &str| std::env::var(k).unwrap();
    let peer: SocketAddr = env("LT_KILL_PEER").parse().unwrap();
    let save = PathBuf::from(env("LT_KILL_SAVE"));
    let torrent = std::fs::read(env("LT_KILL_TORRENT")).unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async move {
        let e = engine(&PathBuf::from(data), &save, vec![peer]).await;
        if e.list().is_empty() {
            e.add(AddSource::TorrentFile(torrent), opts(&save, vec![peer]))
                .await
                .unwrap();
        }
        loop {
            let t = &e.list()[0];
            // Progress counts only once checking is over (during it, it is checked bytes).
            if t.state == TorrentState::Downloading || t.state == TorrentState::Seeding {
                println!("LT_PROGRESS {}", t.progress_bytes);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
}

/// Runs the child until it reports `at` bytes, then kills it. Returns the last reported progress.
fn run_and_kill(env: &[(&str, String)], at: u64) -> u64 {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "kill_helper",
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
            if let Some(p) = line.strip_prefix("LT_PROGRESS ") {
                let _ = tx.send(p.trim().parse::<u64>().unwrap());
            }
        }
    });
    let start = Instant::now();
    let mut last = 0;
    while last < at {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(p) => last = p,
            Err(_) if start.elapsed() > WAIT => {
                let _ = child.kill();
                panic!("child stuck at {last} bytes, waiting for {at}");
            }
            Err(_) => {}
        }
    }
    child.kill().unwrap(); // TerminateProcess: no shutdown, no flush
    child.wait().unwrap();
    last
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn kill_during_download_never_corrupts_data() {
    let s = seeder(&[("big.bin", SIZE)], 7, PIECE, Some(RATE)).await;
    let root = TempDir::with_prefix("lt-kill").unwrap();
    let (data, save) = (root.path().join("data"), root.path().join("out"));
    std::fs::create_dir_all(&save).unwrap();
    let torrent_file = root.path().join("t.torrent");
    std::fs::write(&torrent_file, &s.torrent).unwrap();
    let env = [
        ("LT_KILL_DATA", data.display().to_string()),
        ("LT_KILL_SAVE", save.display().to_string()),
        ("LT_KILL_TORRENT", torrent_file.display().to_string()),
        ("LT_KILL_PEER", s.addr.to_string()),
    ];
    let total = s.total();
    let mut report = Vec::new();
    for (i, share) in KILL_AT.iter().enumerate() {
        let at = (total as f64 * share) as u64;
        let t0 = Instant::now();
        let killed_at = run_and_kill(&env, at);
        let child_secs = t0.elapsed().as_secs_f32();
        let claimed = claimed_bytes(&data, &s).unwrap_or(0);
        // Restart without peers: shows what the stored state resumes from, downloads nothing.
        let e = engine(&data, &save, vec![]).await;
        let id = e.list()[0].id.clone();
        let resumed = wait_for(&e, &id, WAIT, |t| {
            !matches!(t.state, TorrentState::Checking { .. })
        })
        .await;
        e.shutdown().await.unwrap();
        let line = format!(
            "iteration {i}: killed at {killed_at} B (target {at}), bitfield claimed {claimed} B, \
             restart resumed at {} B in state {:?} (child {child_secs:.1} s, restart {:.1} s)",
            resumed.progress_bytes,
            resumed.state,
            t0.elapsed().as_secs_f32() - child_secs
        );
        println!("{line}");
        report.push(line);
        assert!(
            !matches!(resumed.state, TorrentState::Error { .. }),
            "{report:#?}"
        );
        assert!(
            resumed.progress_bytes >= claimed,
            "restart lost verified pieces: {report:#?}"
        );
        // Killed after progress: the restart finds the pieces verified before the kill, from the
        // bitfield (fastresume) or by the full re-check. TerminateProcess keeps the OS page cache,
        // so this does not prove fsync durability (vendor patch 6); only its unit test covers that.
        assert!(
            resumed.progress_bytes > 0,
            "restarted from zero after a kill at {killed_at} B: {report:#?}"
        );
    }
    // Finish in-process and compare every byte: any piece claimed before its data was written
    // would survive to here and differ. (A process kill, not a power loss: see above.)
    let e = engine(&data, &save, vec![s.addr]).await;
    let id = e.list()[0].id.clone();
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    e.shutdown().await.unwrap();
    s.assert_same_files(&save);
    println!("{report:#?}");
}
