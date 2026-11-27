//! Settings v1 (contracts.md §13).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    #[default]
    System,
    Pl,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    pub down_kibps: Option<u32>,
    pub up_kibps: Option<u32>,
}

/// Global seeding goals (§13, E7). A torrent that reaches either one is paused as `Completed`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Seeding {
    /// Lifetime uploaded / downloaded (downloaded = torrent size when nothing was downloaded).
    pub ratio: Option<f64>,
    pub minutes: Option<u32>,
}

/// Active-torrent slots (§13, E7). 0 = unlimited. Torrents beyond a limit are `Queued`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Queue {
    pub max_active_downloads: u32,
    pub max_active_seeds: u32,
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            max_active_downloads: 3,
            max_active_seeds: 5,
        }
    }
}

/// Interface binding / VPN kill switch (§12). Applies on next start.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Network {
    /// `NetInterface::id`. When set, all traffic is bound to its address and nothing runs
    /// while that address is missing (fail closed).
    pub bind_interface: Option<String>,
    /// Resume transfers automatically when the interface comes back. When off they come back
    /// paused until the user resumes them.
    pub kill_switch: bool,
    /// Peer-wire encryption (MSE/PE), outgoing and incoming. Applies on next start.
    #[serde(default)]
    pub encryption: Encryption,
}

/// MSE/PE policy. `Prefer` matches qBittorrent's default ("allow encryption"): encrypted
/// where the peer can, plain otherwise, so no peer is lost.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Encryption {
    /// Plain BitTorrent only.
    Disabled,
    /// Try MSE on outgoing connections and fall back to plain; accept both incoming.
    #[default]
    Prefer,
    /// Encrypted (RC4) connections only, both directions.
    Require,
}

/// DeepGuard (§9, §13, E8). Applies immediately.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deepguard {
    /// Off: nothing is scanned, `rescan` is refused.
    pub enabled: bool,
    /// Scan each torrent when it completes. Off: only `rescan` scans.
    pub auto_scan: bool,
    /// Use the installed antivirus (AMSI, MpCmdRun fallback) as one layer.
    pub use_antivirus: bool,
}

impl Default for Deepguard {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_scan: true,
            use_antivirus: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub download_dir: PathBuf,
    pub language: Language,
    pub theme: Theme,
    pub limits: Limits,
    /// Applies on next start.
    pub listen_port: u16,
    /// Applies on next start.
    pub dht: bool,
    /// Applies on next start.
    pub upnp: bool,
    #[serde(default)]
    pub seeding: Seeding,
    #[serde(default)]
    pub queue: Queue,
    /// Applies on next start.
    #[serde(default)]
    pub network: Network,
    #[serde(default)]
    pub deepguard: Deepguard,
}

impl Settings {
    pub fn with_download_dir(download_dir: PathBuf) -> Self {
        Self {
            download_dir,
            language: Language::default(),
            theme: Theme::default(),
            limits: Limits::default(),
            // IANA dynamic range; not 6881 (often throttled) nor 51413 (Transmission, used in interop tests).
            listen_port: 50413,
            dht: true,
            upnp: true,
            seeding: Seeding::default(),
            queue: Queue::default(),
            network: Network::default(),
            deepguard: Deepguard::default(),
        }
    }
}

/// Partial update from the UI (`update_settings`, §5/§13). Unknown fields are rejected so a
/// typo in the UI fails loudly instead of being ignored.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsPatch {
    pub download_dir: Option<PathBuf>,
    pub language: Option<Language>,
    pub theme: Option<Theme>,
    pub limits: Option<Limits>,
    pub listen_port: Option<u16>,
    pub dht: Option<bool>,
    pub upnp: Option<bool>,
    pub seeding: Option<Seeding>,
    pub queue: Option<Queue>,
    pub network: Option<Network>,
    pub deepguard: Option<Deepguard>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsUpdate {
    pub settings: Settings,
    /// camelCase names of changed settings that apply only after a restart (§13).
    pub restart_required: Vec<&'static str>,
}
