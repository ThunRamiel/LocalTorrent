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
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsUpdate {
    pub settings: Settings,
    /// camelCase names of changed settings that apply only after a restart (§13).
    pub restart_required: Vec<&'static str>,
}
