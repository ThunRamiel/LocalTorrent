//! Engine facade inputs and query results (contracts.md §3, §5).

use std::{
    net::{IpAddr, Ipv6Addr, SocketAddr},
    path::PathBuf,
    time::Duration,
};

use serde::{Deserialize, Serialize};

use super::{FileIndex, Settings, TorrentSummary};

/// Read once by `Engine::start`. Changing it needs a new session (§13).
#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// App data root (`%LOCALAPPDATA%\LocalTorrent`). DHT state goes to `dht\` below it (§11).
    pub data_dir: PathBuf,
    /// Uses `download_dir`, `listen_port` (0 = any free port), `dht`, `upnp`.
    pub settings: Settings,
    /// Magnet metadata resolution limit; then `Error(core.metadata_timeout)` (§3).
    pub metadata_timeout: Duration,
    /// Listener address; `[::]` (all interfaces) by default. Tests use 127.0.0.1.
    pub listen_ip: IpAddr,
    /// BEP 14 local service discovery (LAN multicast). On by default.
    pub local_discovery: bool,
    /// Extra peers for every torrent restored from the database (peers are not persisted).
    /// Empty by default; for tests and diagnostics.
    pub initial_peers: Vec<SocketAddr>,
}

impl EngineConfig {
    pub fn new(data_dir: PathBuf, settings: Settings) -> Self {
        Self {
            data_dir,
            settings,
            metadata_timeout: Duration::from_secs(600),
            listen_ip: Ipv6Addr::UNSPECIFIED.into(),
            local_discovery: true,
            initial_peers: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum AddSource {
    /// `magnet:?xt=urn:btih:...` or a bare 40-hex / 32-base32 info-hash.
    Magnet(String),
    /// Raw `.torrent` bytes (max 10 MiB).
    TorrentFile(Vec<u8>),
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AddOptions {
    /// Absolute, existing, writable directory. `None` = `Settings::download_dir`.
    pub save_path: Option<PathBuf>,
    pub paused: bool,
    /// Files to download. `None` = all. A magnet's `so=` is ignored.
    pub files: Option<Vec<FileIndex>>,
    /// Reuse files already on disk (overwrite + full re-check) instead of failing with `storage.file_exists`.
    pub use_existing_files: bool,
    /// Extra peers to contact, besides DHT and trackers. Not part of the UI contract
    /// (never deserialized); for tests and diagnostics.
    #[serde(skip)]
    pub initial_peers: Vec<SocketAddr>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub index: FileIndex,
    /// Relative path inside the torrent, `/`-separated.
    pub path: String,
    pub length_bytes: u64,
    pub progress_bytes: u64,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentDetails {
    #[serde(flatten)]
    pub summary: TorrentSummary,
    /// `None` while a magnet's metadata is pending.
    pub files: Option<Vec<FileEntry>>,
    /// Uploaded in the current live session only (librqbit resets it on pause, §11).
    pub uploaded_bytes: u64,
    /// Pieces that failed the hash check since the torrent last went live (§8 item 5).
    pub hash_failed_pieces: u64,
    /// Raw engine message for an `Error` state; diagnostics view only.
    pub error_detail: Option<String>,
}

/// A connected (live) peer.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerInfo {
    pub addr: String,
    pub client: Option<String>,
    /// `tcp`, `utp` or `socks`.
    pub connection: Option<String>,
    pub downloaded_bytes: u64,
    pub uploaded_bytes: u64,
}
