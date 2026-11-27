//! LocalTorrent E9 benchmark: a local swarm on loopback, before/after the peer-wire switches.
//! Not a unit test (ignored); run in release:
//!
//!   E9_RUNS=3 cargo test --release -p librqbit bench_e9_swarm -- --ignored --nocapture
//!
//! One seed (rqbit with a capped upload, or an external client at `E9_SEED_ADDR`, e.g.
//! qBittorrent), `E9_LEECHERS` rqbit leechers with capped upload that all know each other.
//! Every run tries each config in turn on fresh leechers; the data is deterministic and
//! lives in `E9_DIR` (`<E9_DIR>/seed/e9bench/0.data`, torrent `<E9_DIR>/e9bench.torrent`).
//! Env (defaults): E9_SIZE_MIB=64, E9_PIECE_KIB=256, E9_LEECHERS=6, E9_SEED_UP_KIB=4096,
//! E9_LEECH_UP_KIB=1024, E9_RUNS=3, E9_CONFIGS=upstream,parity,choker, E9_TIMEOUT_S=600.

use std::{
    net::{Ipv4Addr, SocketAddr},
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use bytes::Bytes;
use rand::{Rng, SeedableRng};

use crate::{
    AddTorrent, AddTorrentOptions, ChokerOptions, CreateTorrentOptions, Session, SessionOptions,
    create_torrent,
    limits::LimitsConfig,
    listen::{ListenerMode, ListenerOptions},
    spawn_utils::BlockingSpawner,
};

fn env<T: std::str::FromStr>(k: &str, d: T) -> T {
    std::env::var(k)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(d)
}

fn opts(config: &str, up_kib: u32) -> SessionOptions {
    let (choker, fast, respect) = match config {
        "upstream" => (None, false, false),
        "respect" => (None, false, true),
        "parity" => (None, true, true),
        "choker" => (Some(ChokerOptions::default()), true, true),
        "choker_nofast" => (Some(ChokerOptions::default()), false, true),
        other => panic!("unknown config {other}"),
    };
    SessionOptions {
        dht: None,
        listen: Some(ListenerOptions {
            mode: ListenerMode::TcpOnly,
            listen_addr: (Ipv4Addr::LOCALHOST, 0).into(),
            ..Default::default()
        }),
        disable_local_service_discovery: true,
        ratelimits: LimitsConfig {
            upload_bps: NonZeroU32::new(up_kib * 1024),
            download_bps: None,
        },
        choker,
        fast_extension: fast,
        respect_peer_choke: respect,
        ..Default::default()
    }
}

async fn prepare(dir: &Path, size_mib: usize, piece_kib: u32) -> Bytes {
    let tfile = dir.join("e9bench.torrent");
    let data_dir = dir.join("seed").join("e9bench");
    let data = data_dir.join("0.data");
    if !(tfile.exists() && data.exists()) {
        std::fs::create_dir_all(&data_dir).unwrap();
        let mut rng = rand::rngs::SmallRng::seed_from_u64(0xE9);
        let mut buf = vec![0u8; 1 << 20];
        let mut f = std::fs::File::create(&data).unwrap();
        for _ in 0..size_mib {
            rng.fill_bytes(&mut buf);
            std::io::Write::write_all(&mut f, &buf).unwrap();
        }
        // An odd tail: for a size that is an exact multiple of the piece length,
        // create_torrent (v9.1.0) emits one hash too many, and other clients reject it.
        std::io::Write::write_all(&mut f, &buf[..12345]).unwrap();
        drop(f);
        let t = create_torrent(
            &data_dir,
            CreateTorrentOptions {
                name: Some("e9bench"),
                piece_length: Some(piece_kib * 1024),
                ..Default::default()
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        std::fs::write(&tfile, t.as_bytes().unwrap()).unwrap();
    }
    std::fs::read(&tfile).unwrap().into()
}

async fn add(
    s: &Arc<Session>,
    torrent: Bytes,
    folder: &Path,
    peers: Vec<SocketAddr>,
) -> crate::torrent_state::ManagedTorrentHandle {
    s.add_torrent(
        AddTorrent::TorrentFileBytes(torrent),
        Some(AddTorrentOptions {
            overwrite: true,
            output_folder: Some(folder.to_str().unwrap().to_owned()),
            initial_peers: Some(peers),
            ..Default::default()
        }),
    )
    .await
    .unwrap()
    .into_handle()
    .unwrap()
}

/// One swarm run. Returns each leecher's completion time in seconds (None = timed out).
async fn run_once(
    config: &str,
    torrent: Bytes,
    seed_dir: &Path,
    external_seed: Option<SocketAddr>,
) -> Vec<Option<f64>> {
    let leechers: usize = env("E9_LEECHERS", 6);
    let seed_up: u32 = env("E9_SEED_UP_KIB", 4096);
    let leech_up: u32 = env("E9_LEECH_UP_KIB", 1024);
    let limit = Duration::from_secs(env("E9_TIMEOUT_S", 600));

    let mut _seed_keep = None;
    let seed_addr = match external_seed {
        Some(a) => a,
        None => {
            let s = Session::new_with_opts(PathBuf::from("."), opts(config, seed_up))
                .await
                .unwrap();
            let h = add(&s, torrent.clone(), seed_dir, vec![]).await;
            tokio::time::timeout(Duration::from_secs(120), h.wait_until_completed())
                .await
                .expect("seed did not verify its data")
                .unwrap();
            let a = s.listen_addr().unwrap();
            _seed_keep = Some((s, h));
            a
        }
    };

    let mut sessions = Vec::new();
    for _ in 0..leechers {
        let dir = tempfile::TempDir::with_prefix("e9bench_leech").unwrap();
        let s = Session::new_with_opts(dir.path().to_owned(), opts(config, leech_up))
            .await
            .unwrap();
        sessions.push((s, dir));
    }
    let addrs: Vec<SocketAddr> = sessions
        .iter()
        .map(|(s, _)| s.listen_addr().unwrap())
        .collect();

    let start = Instant::now();
    let mut tasks = Vec::new();
    for (i, (s, dir)) in sessions.iter().enumerate() {
        let mut peers = vec![seed_addr];
        peers.extend(
            addrs
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, a)| *a),
        );
        let h = add(s, torrent.clone(), dir.path(), peers).await;
        tasks.push(tokio::spawn(async move {
            match tokio::time::timeout(limit, h.wait_until_completed()).await {
                Ok(Ok(())) => Some(start.elapsed().as_secs_f64()),
                _ => None,
            }
        }));
    }
    let mut out = Vec::new();
    for t in tasks {
        out.push(t.await.unwrap());
    }
    for (s, _) in &sessions {
        s.stop().await;
    }
    if let Some((s, _)) = _seed_keep {
        s.stop().await;
    }
    out
}

fn stats(xs: &[f64]) -> (f64, f64, f64, f64) {
    let n = xs.len() as f64;
    let mean = xs.iter().sum::<f64>() / n;
    let sd = if xs.len() > 1 {
        (xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt()
    } else {
        0.0
    };
    let min = xs.iter().cloned().fold(f64::INFINITY, f64::min);
    let max = xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    (mean, sd, min, max)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "benchmark, run manually in release"]
async fn bench_e9_swarm() {
    let dir: PathBuf = env("E9_DIR", std::env::temp_dir().join("e9bench"));
    let torrent = prepare(&dir, env("E9_SIZE_MIB", 64), env("E9_PIECE_KIB", 256)).await;
    let seed_dir = dir.join("seed").join("e9bench");
    let external: Option<SocketAddr> = std::env::var("E9_SEED_ADDR")
        .ok()
        .map(|v| v.parse().unwrap());
    let runs: usize = env("E9_RUNS", 3);
    let configs: Vec<String> = env("E9_CONFIGS", "upstream,parity,choker".to_owned())
        .split(',')
        .map(str::to_owned)
        .collect();

    let mut swarm: Vec<Vec<f64>> = vec![Vec::new(); configs.len()];
    let mut mean_leech: Vec<Vec<f64>> = vec![Vec::new(); configs.len()];
    for run in 0..runs {
        for (ci, c) in configs.iter().enumerate() {
            let times = run_once(c, torrent.clone(), &seed_dir, external).await;
            let done: Vec<f64> = times.iter().flatten().copied().collect();
            let timeouts = times.len() - done.len();
            let max = done.iter().cloned().fold(0.0, f64::max);
            let mean = done.iter().sum::<f64>() / done.len().max(1) as f64;
            println!(
                "E9BENCH run={run} config={c} swarm_s={max:.2} mean_leecher_s={mean:.2} \
                 timeouts={timeouts} per_leecher={done:.1?}"
            );
            if timeouts == 0 {
                swarm[ci].push(max);
                mean_leech[ci].push(mean);
            }
        }
    }
    for (ci, c) in configs.iter().enumerate() {
        if swarm[ci].is_empty() {
            println!("E9BENCH SUMMARY config={c} no complete runs");
            continue;
        }
        let (m, sd, lo, hi) = stats(&swarm[ci]);
        let (lm, lsd, _, _) = stats(&mean_leech[ci]);
        println!(
            "E9BENCH SUMMARY config={c} runs={} swarm_s mean={m:.2} sd={sd:.2} min={lo:.2} \
             max={hi:.2} | mean_leecher_s mean={lm:.2} sd={lsd:.2}",
            swarm[ci].len()
        );
    }
}
