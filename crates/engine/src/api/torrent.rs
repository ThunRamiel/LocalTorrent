//! Engine facade inputs and query results (contracts.md §3, §5).

use std::{
    fmt,
    net::{IpAddr, Ipv6Addr, SocketAddr},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use serde::{Deserialize, Serialize};

use super::{
    FileIndex, QuarantineId, ScanRequest, SecurityReport, Settings, TorrentId, TorrentSummary,
};

/// Read once by `Engine::start`. Changing it needs a new session (§13).
#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// App data root (`%LOCALAPPDATA%\io.github.localtorrent`). DHT state goes to `dht\` below it (§11).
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
    /// Maps `Settings::network.bind_interface` to the address to bind. `None` = look the
    /// adapter up with `list_network_interfaces`. Tests inject one to bind by IP and to
    /// simulate an interface going down.
    pub bind_resolver: Option<BindResolver>,
    /// Replaces the DeepGuard scanner (E8). `None` = the real multi-layer scanner. Tests inject
    /// one to produce verdicts (e.g. Malicious) without writing malware samples to disk.
    pub scanner: Option<ScanHook>,
    /// No tracker, DHT or peer success for this long while a torrent is active means the network
    /// blocks BitTorrent (notice `network.p2p_blocked`, §12.1). 150 s by default; tests shorten it.
    pub p2p_blocked_after: Duration,
}

/// Resolves an interface id to a local address; `None` = the interface or its address is gone.
#[derive(Clone)]
pub struct BindResolver(pub Arc<ResolveFn>);

pub type ResolveFn = dyn Fn(&str) -> Option<IpAddr> + Send + Sync;

impl fmt::Debug for BindResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BindResolver(..)")
    }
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
            bind_resolver: None,
            scanner: None,
            p2p_blocked_after: Duration::from_secs(150),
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
    /// Per-torrent seeding goals (`None` = global setting).
    pub options: TorrentOptions,
    /// 0-based position in the queue (§4 Queued).
    pub queue_position: u32,
    /// Lifetime counters (SQLite plus the current live session).
    pub uploaded_total: u64,
    pub downloaded_total: u64,
    /// uploaded_total / downloaded_total (torrent size when nothing was downloaded).
    pub ratio: f64,
    pub seeding_secs: u64,
}

/// Per-torrent options (`set_torrent_options`, §3). `None` = use the global setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TorrentOptions {
    pub seed_ratio: Option<f64>,
    pub seed_minutes: Option<u32>,
}

/// A network adapter for `Settings::network.bind_interface` (`list_network_interfaces`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetInterface {
    /// Value to store in `bind_interface` (the adapter's friendly name on Windows).
    pub id: String,
    pub name: String,
    pub addresses: Vec<String>,
    /// Has at least one address (the adapter list has no link-state flag).
    pub up: bool,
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

/// A replacement DeepGuard scan. Runs on a blocking thread, like the real scanner.
#[derive(Clone)]
pub struct ScanHook(pub Arc<ScanFn>);

pub type ScanFn = dyn Fn(&ScanRequest) -> SecurityReport + Send + Sync;

impl fmt::Debug for ScanHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ScanHook(..)")
    }
}

/// A file in quarantine (`list_quarantine`, §5, §9). Stored at `<data_dir>\quarantine\<id>`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuarantineEntry {
    pub id: QuarantineId,
    /// `None` only for rows whose torrent id could not be read.
    pub torrent_id: Option<TorrentId>,
    pub original_path: PathBuf,
    /// sha256 of the stored file; restore refuses a file that no longer matches.
    pub sha256: String,
    /// Finding ids that caused the quarantine, comma-separated (e.g. `yara.EICAR_Test_File`).
    pub reason: String,
    /// Unix seconds.
    pub created_at: i64,
}

/// Interface binding state (`network_status`, §12), so the UI knows it at startup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkStatus {
    /// `Settings::network.bind_interface` as read at start (binding applies on next start).
    pub bind_interface: Option<String>,
    /// The address the session is bound to; `None` when unbound or offline.
    pub bound_address: Option<String>,
    /// A session exists, so transfers can run. `false` = the bound interface is down (fail closed).
    pub online: bool,
    /// BitTorrent traffic works (§12.1): `true` = a tracker, DHT node or peer answered since activity
    /// started, `false` = nothing answered for `p2p_blocked_after`, `None` = not known yet or offline.
    pub p2p_reachable: Option<bool>,
}

/// `security_report` result (§5, E8).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentSecurity {
    /// A scan is queued or running; `report` is the previous one, if any.
    pub scanning: bool,
    /// Latest stored report; `None` = never scanned.
    pub report: Option<SecurityReport>,
    /// The stored report did not cover everything (some layer `partial` or `notScanned` for
    /// some file): show "no known threats found (partial scan)". `false` when never scanned.
    pub partial: bool,
}
