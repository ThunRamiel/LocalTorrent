//! Types shared across modules and with the UI (contracts.md §2–§7, §13).
//! Owned by the main session; other modules depend on these, never on each other.

mod error;
mod event;
mod ids;
mod settings;
mod torrent;

pub use error::{
    ALL_CODES, CoreError, EngineError, NOTICE_CODES, NetworkError, SecurityError, StorageError,
    UiError,
};
pub use event::{EngineEvent, EventKind, SessionRates, StatsEntry, TorrentState, TorrentSummary};
pub use ids::{FileIndex, QuarantineId, TorrentId};
pub use settings::{
    Deepguard, Encryption, Language, Limits, Network, Queue, Seeding, Settings, SettingsPatch,
    SettingsUpdate, Theme,
};
pub use torrent::{
    AddOptions, AddSource, BindResolver, EngineConfig, FileEntry, NetInterface, NetworkStatus,
    PeerInfo, QuarantineEntry, ScanFn, ScanHook, TorrentDetails, TorrentOptions, TorrentSecurity,
};
// DeepGuard report types (§9) are plain data defined next to the scanner; re-exported so
// adapters and the UI contract see them as `api` types.
pub use crate::deepguard::{
    EngineInfo, FileKind, FileReport, Finding, Layer, LayerStatus, NotScannedReason, ScanRequest,
    SecurityReport, Severity, Verdict,
};
