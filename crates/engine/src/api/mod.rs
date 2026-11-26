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
    Language, Limits, Network, Queue, Seeding, Settings, SettingsPatch, SettingsUpdate, Theme,
};
pub use torrent::{
    AddOptions, AddSource, BindResolver, EngineConfig, FileEntry, NetInterface, PeerInfo,
    TorrentDetails, TorrentOptions,
};
