//! Settings v1 (contracts.md §13). Fields for E7/E8 are added in those stages.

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
        }
    }
}
