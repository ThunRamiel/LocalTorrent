//! Error model and code catalog (contracts.md §7). Codes are stable i18n keys:
//! every code must have a translation in `ui/src/locales/{pl,en}.json` (tested below).

use std::{collections::BTreeMap, io, path::PathBuf};

use serde::Serialize;

use super::TorrentId;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("invalid {field}: {reason}")]
    InvalidInput { field: &'static str, reason: String },
    #[error("torrent {0} not found")]
    NotFound(TorrentId),
    #[error("torrent {0} already exists")]
    AlreadyExists(TorrentId),
    #[error(transparent)]
    Core(#[from] CoreError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Network(#[from] NetworkError),
    #[error(transparent)]
    Security(#[from] SecurityError),
    #[error("internal error: {0}")]
    Internal(String),
}

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("metadata not received in time")]
    MetadataTimeout,
    #[error("torrent has no v1 info (v2-only is not supported)")]
    UnsupportedV2Only,
    #[error("engine error: {0}")]
    Engine(String),
}

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("disk full")]
    DiskFull,
    #[error("permission denied")]
    PermissionDenied,
    #[error("file is locked by another process")]
    FileLocked,
    #[error("blocked or removed by antivirus")]
    BlockedByAv,
    #[error("file already exists: {0}")]
    FileExists(PathBuf),
    #[error("invalid path: {0}")]
    PathInvalid(String),
    /// The torrent's save folder is gone (e.g. a drive that is not connected).
    #[error("folder is missing: {}", .0.display())]
    PathMissing(PathBuf),
    #[error("{} file(s) could not be deleted", .0.len())]
    PartialDelete(Vec<PathBuf>),
    #[error("i/o error: {0}")]
    Io(String),
}

impl From<&io::Error> for StorageError {
    /// Maps Windows OS error codes; everything else stays a generic `Io`.
    fn from(e: &io::Error) -> Self {
        match e.raw_os_error() {
            Some(112) | Some(39) => Self::DiskFull, // ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL
            Some(5) => Self::PermissionDenied,      // ERROR_ACCESS_DENIED
            Some(32) | Some(33) => Self::FileLocked, // sharing / lock violation
            Some(225) => Self::BlockedByAv,         // ERROR_VIRUS_INFECTED
            _ => Self::Io(e.to_string()),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum NetworkError {
    #[error("could not bind to the network interface: {0}")]
    BindFailed(String),
    #[error("binding to a network interface is not supported on this system")]
    BindNotSupported,
    #[error("network interface is down")]
    InterfaceDown,
}

#[derive(Debug, thiserror::Error)]
pub enum SecurityError {
    /// No usable antivirus: no AMSI provider and no running Defender (MpCmdRun fallback).
    #[error("no antivirus is available")]
    AntivirusUnavailable,
    #[error("antivirus scan error: {0}")]
    AntivirusError(String),
    #[error("scan failed: {0}")]
    ScanFailed(String),
}

/// Every code the backend can emit. Keep in sync with `EngineError::code`.
pub const ALL_CODES: &[&str] = &[
    "input.invalid",
    "torrent.not_found",
    "torrent.already_exists",
    "core.metadata_timeout",
    "core.unsupported_v2_only",
    "core.engine",
    "storage.disk_full",
    "storage.permission_denied",
    "storage.file_locked",
    "storage.blocked_by_av",
    "storage.file_exists",
    "storage.path_invalid",
    "storage.path_missing",
    "storage.partial_delete",
    "storage.io",
    "network.bind_failed",
    "network.bind_not_supported",
    "network.interface_down",
    "security.antivirus_unavailable",
    "security.antivirus_error",
    "security.scan_failed",
    "internal",
];

/// Codes used only in `notice` events (not errors). Translated like error codes.
/// `network.p2p_blocked` / `network.p2p_ok`: P2P-blocked detection (§12.1).
pub const NOTICE_CODES: &[&str] = &[
    "network.interface_up",
    "network.p2p_blocked",
    "network.p2p_ok",
];

impl EngineError {
    pub fn code(&self) -> &'static str {
        use EngineError as E;
        match self {
            E::InvalidInput { .. } => "input.invalid",
            E::NotFound(_) => "torrent.not_found",
            E::AlreadyExists(_) => "torrent.already_exists",
            E::Core(CoreError::MetadataTimeout) => "core.metadata_timeout",
            E::Core(CoreError::UnsupportedV2Only) => "core.unsupported_v2_only",
            E::Core(CoreError::Engine(_)) => "core.engine",
            E::Storage(s) => match s {
                StorageError::DiskFull => "storage.disk_full",
                StorageError::PermissionDenied => "storage.permission_denied",
                StorageError::FileLocked => "storage.file_locked",
                StorageError::BlockedByAv => "storage.blocked_by_av",
                StorageError::FileExists(_) => "storage.file_exists",
                StorageError::PathInvalid(_) => "storage.path_invalid",
                StorageError::PathMissing(_) => "storage.path_missing",
                StorageError::PartialDelete(_) => "storage.partial_delete",
                StorageError::Io(_) => "storage.io",
            },
            E::Network(n) => match n {
                NetworkError::BindFailed(_) => "network.bind_failed",
                NetworkError::BindNotSupported => "network.bind_not_supported",
                NetworkError::InterfaceDown => "network.interface_down",
            },
            E::Security(s) => match s {
                SecurityError::AntivirusUnavailable => "security.antivirus_unavailable",
                SecurityError::AntivirusError(_) => "security.antivirus_error",
                SecurityError::ScanFailed(_) => "security.scan_failed",
            },
            E::Internal(_) => "internal",
        }
    }

    /// Parameters the UI interpolates into the translated message.
    pub fn params(&self) -> BTreeMap<&'static str, String> {
        let mut p = BTreeMap::new();
        match self {
            Self::InvalidInput { field, reason } => {
                p.insert("field", field.to_string());
                p.insert("reason", reason.clone());
            }
            Self::NotFound(id) | Self::AlreadyExists(id) => {
                p.insert("id", id.to_string());
            }
            Self::Storage(StorageError::FileExists(path) | StorageError::PathMissing(path)) => {
                p.insert("path", path.display().to_string());
            }
            Self::Storage(StorageError::PartialDelete(files)) => {
                p.insert("count", files.len().to_string());
            }
            _ => {}
        }
        p
    }
}

/// What crosses the Tauri boundary. `detail` is for the diagnostics view only.
#[derive(Debug, Clone, Serialize)]
pub struct UiError {
    pub code: &'static str,
    pub params: BTreeMap<&'static str, String>,
    pub detail: String,
}

impl From<EngineError> for UiError {
    fn from(e: EngineError) -> Self {
        if matches!(e, EngineError::Internal(_)) {
            tracing::error!(error = %e, "internal error reached the UI boundary");
        }
        Self {
            code: e.code(),
            params: e.params(),
            detail: e.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_of_each() -> Vec<EngineError> {
        let id = TorrentId::parse("d016d558f3b9944505ae2a2ea87ec12749f3add9").unwrap();
        vec![
            EngineError::InvalidInput {
                field: "x",
                reason: "y".into(),
            },
            EngineError::NotFound(id.clone()),
            EngineError::AlreadyExists(id),
            CoreError::MetadataTimeout.into(),
            CoreError::UnsupportedV2Only.into(),
            CoreError::Engine("e".into()).into(),
            StorageError::DiskFull.into(),
            StorageError::PermissionDenied.into(),
            StorageError::FileLocked.into(),
            StorageError::BlockedByAv.into(),
            StorageError::FileExists("a".into()).into(),
            StorageError::PathInvalid("a".into()).into(),
            StorageError::PathMissing("a".into()).into(),
            StorageError::PartialDelete(vec!["a".into()]).into(),
            StorageError::Io("a".into()).into(),
            NetworkError::BindFailed("a".into()).into(),
            NetworkError::BindNotSupported.into(),
            NetworkError::InterfaceDown.into(),
            SecurityError::AntivirusUnavailable.into(),
            SecurityError::AntivirusError("a".into()).into(),
            SecurityError::ScanFailed("a".into()).into(),
            EngineError::Internal("a".into()),
        ]
    }

    #[test]
    fn catalog_matches_variants() {
        let codes: Vec<_> = one_of_each().iter().map(EngineError::code).collect();
        assert_eq!(
            codes, ALL_CODES,
            "ALL_CODES must list every variant's code, in order"
        );
    }

    #[test]
    fn windows_os_errors_map_to_codes() {
        let code =
            |n| EngineError::from(StorageError::from(&io::Error::from_raw_os_error(n))).code();
        assert_eq!(code(112), "storage.disk_full");
        assert_eq!(code(39), "storage.disk_full");
        assert_eq!(code(5), "storage.permission_denied");
        assert_eq!(code(32), "storage.file_locked");
        assert_eq!(code(225), "storage.blocked_by_av");
        assert_eq!(code(2), "storage.io");
    }

    #[test]
    fn every_code_is_translated() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui/src/locales");
        for lang in ["pl", "en"] {
            let text = std::fs::read_to_string(format!("{root}/{lang}.json")).unwrap();
            let json: serde_json::Value = serde_json::from_str(&text).unwrap();
            for code in ALL_CODES.iter().chain(NOTICE_CODES) {
                assert!(
                    json["errors"][code].is_string(),
                    "missing translation errors.\"{code}\" in {lang}.json"
                );
            }
        }
    }
}
