//! Lifecycle and backend → UI events (contracts.md §4, §6).

use std::{collections::BTreeMap, path::PathBuf};

use serde::Serialize;

use super::{QuarantineId, TorrentId, Verdict};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TorrentState {
    FetchingMetadata,
    Checking { paused: bool },
    Paused,
    Downloading,
    Seeding,
    Queued,
    Completed,
    Error { code: &'static str },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentSummary {
    pub id: TorrentId,
    pub name: String,
    pub state: TorrentState,
    pub save_path: PathBuf,
    pub total_bytes: u64,
    pub progress_bytes: u64,
    pub down_bps: u64,
    pub up_bps: u64,
    pub peers: u32,
    pub eta_secs: Option<u64>,
    /// A DeepGuard scan is queued or running (E8).
    pub scanning: bool,
    /// Verdict of the last DeepGuard scan; `None` = never scanned. `noFindings` means "no
    /// known threats found", never "safe" (§9).
    pub verdict: Option<Verdict>,
    /// The last scan did not cover everything (see `TorrentSecurity.partial`); `false` when
    /// never scanned.
    pub scan_partial: bool,
    /// 0-based position in the one queue shared by downloads and seeds (§4 Queued).
    pub queue_position: u32,
    /// Lifetime uploaded / downloaded (torrent size when nothing was downloaded).
    pub ratio: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsEntry {
    pub id: TorrentId,
    /// Becomes known for a magnet once its metadata arrives.
    pub total_bytes: u64,
    pub progress_bytes: u64,
    pub down_bps: u64,
    pub up_bps: u64,
    pub peers: u32,
    pub eta_secs: Option<u64>,
    pub ratio: f64,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRates {
    pub down_bps: u64,
    pub up_bps: u64,
}

/// One event on `engine://event`. `seq` grows by one per event; a gap means the
/// UI missed something and must reload with `list_torrents`.
#[derive(Debug, Clone, Serialize)]
pub struct EngineEvent {
    pub seq: u64,
    #[serde(flatten)]
    pub kind: EventKind,
}

#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum EventKind {
    TorrentAdded(TorrentSummary),
    TorrentRemoved {
        id: TorrentId,
    },
    TorrentState {
        id: TorrentId,
        state: TorrentState,
    },
    MetadataReady {
        id: TorrentId,
        name: String,
        files: Vec<String>,
    },
    StatsTick {
        full: bool,
        torrents: Vec<StatsEntry>,
        session: SessionRates,
    },
    /// DeepGuard started (or queued) a scan of this torrent (E8).
    ScanStarted {
        id: TorrentId,
    },
    ScanFinished {
        id: TorrentId,
        verdict: Verdict,
        /// Same as `TorrentSummary.scan_partial` after this scan.
        partial: bool,
    },
    /// A file with a Malicious verdict was moved to quarantine (never deleted).
    Quarantined {
        id: TorrentId,
        quarantine_id: QuarantineId,
        file: PathBuf,
    },
    Resync,
    Notice {
        level: &'static str,
        code: &'static str,
        /// Interpolated into the translated message, e.g. `interface`, `path`, `id`.
        params: BTreeMap<&'static str, String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format_is_flat_and_camel_case() {
        let id = TorrentId::parse("d016d558f3b9944505ae2a2ea87ec12749f3add9").unwrap();
        let ev = EngineEvent {
            seq: 7,
            kind: EventKind::TorrentState {
                id,
                state: TorrentState::Checking { paused: true },
            },
        };
        let v = serde_json::to_value(&ev).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "seq": 7,
                "type": "torrentState",
                "id": "d016d558f3b9944505ae2a2ea87ec12749f3add9",
                "state": { "kind": "checking", "paused": true }
            })
        );
    }
}
