//! Helpers for the persistence tests: local seeders, engines, polling waits.
#![allow(dead_code)] // each test binary uses a different subset

use std::{
    net::{Ipv4Addr, SocketAddr},
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use engine::{
    Engine,
    api::{AddOptions, EngineConfig, Settings, TorrentId, TorrentState, TorrentSummary},
};
use librqbit::{
    AddTorrent, AddTorrentOptions, CreateTorrentOptions, ListenerMode, ListenerOptions, Session,
    SessionOptions, create_torrent, limits::LimitsConfig, spawn_utils::BlockingSpawner,
};
use tempfile::TempDir;

pub const WAIT: Duration = Duration::from_secs(90);

pub struct Seeder {
    pub session: Arc<Session>,
    pub dir: TempDir,
    pub payload: PathBuf,
    pub files: Vec<(String, usize)>,
    pub addr: SocketAddr,
    pub torrent: Vec<u8>,
    pub id: TorrentId,
    pub piece_len: u32,
}

/// Deterministic, incompressible-looking bytes (xorshift), different per `seed`.
pub fn data(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

/// A seeder on 127.0.0.1 for a multi-file torrent named `payload`.
/// `upload_bps` throttles it so a download can be interrupted midway.
pub async fn seeder(
    files: &[(&str, usize)],
    seed: u64,
    piece_len: u32,
    upload_bps: Option<u32>,
) -> Seeder {
    let contents: Vec<_> = files
        .iter()
        .enumerate()
        .map(|(i, (rel, len))| (*rel, data(*len, seed * 1000 + i as u64)))
        .collect();
    seeder_with(&contents, piece_len, upload_bps).await
}

/// Like `seeder`, with given file contents.
pub async fn seeder_with(
    files: &[(&str, Vec<u8>)],
    piece_len: u32,
    upload_bps: Option<u32>,
) -> Seeder {
    let dir = TempDir::with_prefix("lt-seed").unwrap();
    let payload = dir.path().join("payload");
    for (rel, bytes) in files {
        let p = payload.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    let created = create_torrent(
        &payload,
        CreateTorrentOptions {
            piece_length: Some(piece_len),
            ..Default::default()
        },
        &BlockingSpawner::new(1),
    )
    .await
    .unwrap();
    let torrent = created.as_bytes().unwrap().to_vec();
    let id = TorrentId::parse(&created.info_hash().as_string()).unwrap();
    let session = Session::new_with_opts(
        dir.path().join("unused"),
        SessionOptions {
            dht: None,
            listen: Some(ListenerOptions {
                mode: ListenerMode::TcpOnly,
                listen_addr: (Ipv4Addr::LOCALHOST, 0).into(),
                ..Default::default()
            }),
            disable_local_service_discovery: true,
            disable_trackers: true,
            ratelimits: LimitsConfig {
                upload_bps: upload_bps.and_then(NonZeroU32::new),
                download_bps: None,
            },
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let h = session
        .add_torrent(
            AddTorrent::from_bytes(torrent.clone()),
            Some(AddTorrentOptions {
                overwrite: true,
                output_folder: Some(payload.to_str().unwrap().to_owned()),
                ..Default::default()
            }),
        )
        .await
        .unwrap()
        .into_handle()
        .unwrap();
    tokio::time::timeout(WAIT, h.wait_until_completed())
        .await
        .unwrap()
        .unwrap();
    let addr = session.listen_addr().unwrap();
    Seeder {
        session,
        dir,
        payload,
        files: files
            .iter()
            .map(|(r, b)| (r.to_string(), b.len()))
            .collect(),
        addr,
        torrent,
        id,
        piece_len,
    }
}

impl Seeder {
    pub fn total(&self) -> u64 {
        self.files.iter().map(|(_, l)| *l as u64).sum()
    }

    pub fn assert_same_files(&self, save: &Path) {
        for (rel, _) in &self.files {
            let a = std::fs::read(self.payload.join(rel)).unwrap();
            let b = std::fs::read(save.join("payload").join(rel))
                .unwrap_or_else(|e| panic!("{rel}: {e}"));
            assert!(a == b, "{rel} differs");
        }
    }
}

pub fn config(data_dir: &Path, download_dir: &Path, peers: Vec<SocketAddr>) -> EngineConfig {
    let mut settings = Settings::with_download_dir(download_dir.to_path_buf());
    settings.listen_port = 0;
    settings.dht = false;
    settings.upnp = false;
    // Never hand test files to the installed antivirus (Norton sandboxes test binaries).
    settings.deepguard.use_antivirus = false;
    let mut cfg = EngineConfig::new(data_dir.to_path_buf(), settings);
    cfg.listen_ip = Ipv4Addr::LOCALHOST.into();
    cfg.local_discovery = false;
    cfg.metadata_timeout = WAIT;
    cfg.initial_peers = peers;
    cfg
}

pub async fn engine(data_dir: &Path, download_dir: &Path, peers: Vec<SocketAddr>) -> Arc<Engine> {
    Engine::start(config(data_dir, download_dir, peers))
        .await
        .unwrap()
}

pub fn opts(save: &Path, peers: Vec<SocketAddr>) -> AddOptions {
    AddOptions {
        save_path: Some(save.to_path_buf()),
        initial_peers: peers,
        ..Default::default()
    }
}

pub fn summary(e: &Engine, id: &TorrentId) -> TorrentSummary {
    e.list()
        .into_iter()
        .find(|t| t.id == *id)
        .unwrap_or_else(|| panic!("{id} not listed"))
}

/// Polls `list()` until the torrent satisfies `done`. Panics with the last summary on timeout.
pub async fn wait_for(
    e: &Engine,
    id: &TorrentId,
    within: Duration,
    done: impl Fn(&TorrentSummary) -> bool,
) -> TorrentSummary {
    let start = Instant::now();
    loop {
        let s = summary(e, id);
        if done(&s) {
            return s;
        }
        assert!(
            start.elapsed() < within,
            "timed out waiting; last summary: {s:#?}; error detail: {:?}",
            e.details(id).ok().and_then(|d| d.error_detail)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

pub fn state_is(want: TorrentState) -> impl Fn(&TorrentSummary) -> bool {
    move |s| s.state == want
}

/// Bytes the stored fastresume bitfield claims as verified (file = bits + SHA-1 trailer).
/// `None` when there is no bitfield file.
pub fn claimed_bytes(data_dir: &Path, s: &Seeder) -> Option<u64> {
    let buf = std::fs::read(data_dir.join("fastresume").join(format!("{}.bitv", s.id))).ok()?;
    let bits = &buf[..buf.len().checked_sub(20)?];
    let pl = u64::from(s.piece_len);
    let pieces = s.total().div_ceil(pl);
    let mut sum = 0;
    for i in 0..pieces {
        if bits[(i / 8) as usize] & (0x80 >> (i % 8)) != 0 {
            sum += if i == pieces - 1 {
                s.total() - i * pl
            } else {
                pl
            };
        }
    }
    Some(sum)
}

/// A peer that accepts connections and never answers, so metadata never arrives.
pub async fn silent_peer() -> (tokio::task::JoinHandle<()>, SocketAddr) {
    let l = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = l.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let mut held = vec![];
        while let Ok((sock, _)) = l.accept().await {
            held.push(sock);
        }
    });
    (task, addr)
}
