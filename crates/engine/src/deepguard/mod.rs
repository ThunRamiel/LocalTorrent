//! DeepGuard: multi-layer scan of a completed torrent (contracts.md §9).
//!
//! Layers:
//! - Antivirus: the installed AV through AMSI (any registered provider: Defender, Norton,
//!   ESET, ...). If no AMSI provider is usable and the Defender service runs, Defender's
//!   `MpCmdRun` is the fallback.
//! - Bundled YARA rules (`yara-x`).
//! - Heuristics (real type vs extension, name tricks, ZIP inspection with limits).
//!
//! Files are only read: never executed, opened with an associated program, or modified.
//! The scan is synchronous and can take minutes on big torrents; call it from
//! `spawn_blocking`. `NoFindings` means "no known threats found", never "safe".
//!
//! Types here are provisional and move to `api` during integration.

#[cfg(windows)]
mod amsi;
mod archive;
mod defender;
mod filetype;
mod heuristics;
mod quarantine;
mod yara;

use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};

pub use archive::ArchiveLimits;
pub use defender::{Defender, DefenderOutcome};
pub use filetype::FileKind;
#[cfg(windows)]
pub use quarantine::mark_of_the_web;
pub use quarantine::{StoredFile, copy_verify_delete, quarantine_file, restore, sha256_file};
pub use yara::{RULES_VERSION, YARA_X_VERSION};

/// Why a layer or a whole file was not scanned. Serialized as snake_case names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotScannedReason {
    /// No usable antivirus: no AMSI provider and no running Defender (or the layer is off).
    AntivirusUnavailable,
    /// The AMSI call failed.
    AntivirusError,
    /// AMSI_RESULT_BLOCKED_BY_ADMIN_*: an admin policy blocked the content, no AV verdict.
    BlockedByAdmin,
    DefenderUnavailable,
    DefenderError,
    /// The file was blocked or removed (best effort: OS error 225 or the file vanished),
    /// usually by real-time antivirus. Pairs with `storage.blocked_by_av`.
    RemovedByAv,
    ScanFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Low,
    Suspicious,
    /// Only antivirus detections and `severity = "high"` YARA rules. Makes the file Malicious.
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Layer {
    /// The installed antivirus (via AMSI, or Defender's MpCmdRun as fallback).
    Antivirus,
    Yara,
    Heuristics,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub layer: Layer,
    pub severity: Severity,
    /// Stable id, e.g. `yara.EICAR_Test_File`, `heuristic.double_extension`,
    /// `antivirus.amsi`, `antivirus.defender`.
    pub id: String,
    /// Plain-language reason shown in the UI.
    pub description: String,
    /// Path inside an archive (`outer.zip/dir/file.exe`), `None` for the file itself.
    pub location: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Verdict {
    /// "No known threats found". Never present this as "safe".
    NoFindings,
    Low,
    Suspicious,
    Malicious,
    NotScanned {
        reason: NotScannedReason,
    },
}

/// True when any layer of any file did not run over everything (antivirus missing, big file
/// read in part, archive limits, RAR/7z not inspected, ...): "no findings" then covers less.
pub fn partial_scan(files: &[FileReport]) -> bool {
    files.iter().any(|f| {
        [&f.antivirus, &f.yara, &f.heuristics]
            .iter()
            .any(|l| **l != LayerStatus::Scanned)
    })
}

impl Verdict {
    /// Torrent verdict = worst file verdict. NotScanned ranks above NoFindings so an
    /// unscanned file is never hidden behind "no known threats found".
    pub(crate) fn rank(self) -> u8 {
        match self {
            Verdict::NoFindings => 0,
            Verdict::NotScanned { .. } => 1,
            Verdict::Low => 2,
            Verdict::Suspicious => 3,
            Verdict::Malicious => 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum LayerStatus {
    Scanned,
    /// Ran, but not over everything (e.g. head/tail of a big file, encrypted archive entries).
    Partial {
        note: String,
    },
    NotScanned {
        reason: NotScannedReason,
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileReport {
    pub path: PathBuf,
    pub verdict: Verdict,
    pub findings: Vec<Finding>,
    pub antivirus: LayerStatus,
    pub yara: LayerStatus,
    pub heuristics: LayerStatus,
    pub detected_type: Option<FileKind>,
    /// Computed only for Suspicious/Malicious files (it costs a full read).
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineInfo {
    /// e.g. `AMSI: Norton IAntimalwareProvider implementation`,
    /// `Windows Defender MpCmdRun 4.18.26080.4-0`; `None` when no antivirus was usable.
    pub antivirus: Option<String>,
    pub yara_x: String,
    pub rules: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityReport {
    pub torrent_name: String,
    pub verdict: Verdict,
    pub files: Vec<FileReport>,
    pub engines: EngineInfo,
    /// Unix seconds when the report was stored; `None` for a fresh, unsaved scan.
    #[serde(default)]
    pub scanned_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct ScanRequest {
    pub torrent_name: String,
    /// Absolute paths of the completed torrent's selected files.
    pub files: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct ScanOptions {
    /// Turns the whole antivirus layer (AMSI and MpCmdRun) on or off.
    pub use_antivirus: bool,
    pub defender_timeout: Duration,
    pub archive: ArchiveLimits,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            use_antivirus: true,
            defender_timeout: Duration::from_secs(300),
            archive: ArchiveLimits::default(),
        }
    }
}

enum AvEngine {
    /// Registered AMSI provider names (non-empty).
    #[cfg(windows)]
    Amsi(Vec<String>),
    Defender(Defender),
    None(LayerStatus),
}

#[cfg(windows)]
type AmsiCtx = amsi::Amsi;
/// AMSI exists only on Windows; elsewhere the antivirus layer is MpCmdRun or nothing.
#[cfg(not(windows))]
struct AmsiCtx;

pub struct Scanner {
    antivirus: AvEngine,
    opts: ScanOptions,
}

impl Scanner {
    /// Picks the antivirus engine once: AMSI if a provider is registered and AMSI starts,
    /// else Defender's MpCmdRun if its service runs, else none (reported per file).
    pub fn new(opts: ScanOptions) -> Self {
        let antivirus = if opts.use_antivirus {
            pick_antivirus()
        } else {
            AvEngine::None(LayerStatus::NotScanned {
                reason: NotScannedReason::AntivirusUnavailable,
                detail: "antivirus layer turned off in scan options".into(),
            })
        };
        Self { antivirus, opts }
    }

    pub fn antivirus_available(&self) -> bool {
        !matches!(self.antivirus, AvEngine::None(_))
    }

    /// Human-readable engine, stored with each scan (`scans.engines`).
    pub fn antivirus_engine(&self) -> Option<String> {
        match &self.antivirus {
            #[cfg(windows)]
            AvEngine::Amsi(p) => Some(format!("AMSI: {}", p.join(", "))),
            AvEngine::Defender(d) => Some(format!(
                "Windows Defender MpCmdRun {}",
                d.platform_version.as_deref().unwrap_or("(version unknown)")
            )),
            AvEngine::None(_) => None,
        }
    }

    pub fn scan(&self, req: &ScanRequest) -> SecurityReport {
        let names: Vec<String> = req.files.iter().map(|p| file_name(p)).collect();
        let media_like = heuristics::media_like(&req.torrent_name, &names);
        let ctx = self.amsi_context();
        let files: Vec<FileReport> = req
            .files
            .iter()
            .map(|p| self.scan_file_with(p, media_like, &ctx))
            .collect();
        let verdict = files
            .iter()
            .map(|f| f.verdict)
            .max_by_key(|v| v.rank())
            .unwrap_or(Verdict::NotScanned {
                reason: NotScannedReason::ScanFailed,
            });
        SecurityReport {
            torrent_name: req.torrent_name.clone(),
            verdict,
            files,
            engines: EngineInfo {
                antivirus: self.antivirus_engine(),
                yara_x: YARA_X_VERSION.into(),
                rules: RULES_VERSION.into(),
            },
            scanned_at: None,
        }
    }

    pub fn scan_file(&self, path: &Path, media_like: bool) -> FileReport {
        self.scan_file_with(path, media_like, &self.amsi_context())
    }

    /// One AMSI context per scan run (not per file). `Err` becomes the per-file layer status.
    fn amsi_context(&self) -> Result<Option<AmsiCtx>, LayerStatus> {
        match &self.antivirus {
            #[cfg(windows)]
            AvEngine::Amsi(_) => {
                amsi::Amsi::new()
                    .map(Some)
                    .map_err(|detail| LayerStatus::NotScanned {
                        reason: NotScannedReason::AntivirusError,
                        detail,
                    })
            }
            _ => Ok(None),
        }
    }

    fn scan_file_with(
        &self,
        path: &Path,
        media_like: bool,
        ctx: &Result<Option<AmsiCtx>, LayerStatus>,
    ) -> FileReport {
        let name = file_name(path);
        let mut findings = heuristics::name_findings(&name, media_like, None);
        let mut report = FileReport {
            path: path.to_path_buf(),
            verdict: Verdict::NoFindings,
            findings: Vec::new(),
            antivirus: LayerStatus::Scanned,
            yara: LayerStatus::Scanned,
            heuristics: LayerStatus::Scanned,
            detected_type: None,
            sha256: None,
        };

        match self.scan_content(path, &name, media_like, ctx, &mut report) {
            Ok(f) => findings.extend(f),
            Err((reason, detail)) => {
                let st = LayerStatus::NotScanned { reason, detail };
                report.yara = st.clone();
                report.heuristics = LayerStatus::Partial {
                    note: "only the file name was checked".into(),
                };
                report.antivirus = st;
            }
        }
        if content_ok(&report)
            && let AvEngine::Defender(d) = &self.antivirus
        {
            match self.defender_scan(d, path) {
                Ok(f) => findings.extend(f),
                Err(st) => report.antivirus = st,
            }
        }

        let worst = findings.iter().map(|f| f.severity).max();
        report.verdict = match worst {
            Some(Severity::High) => Verdict::Malicious,
            Some(Severity::Suspicious) => Verdict::Suspicious,
            Some(Severity::Low) => Verdict::Low,
            None => match &report.yara {
                LayerStatus::NotScanned { reason, .. } => Verdict::NotScanned { reason: *reason },
                _ => Verdict::NoFindings,
            },
        };
        report.findings = findings;
        if matches!(report.verdict, Verdict::Suspicious | Verdict::Malicious) {
            report.sha256 = sha256_file(path).ok(); // the file may be gone (AV); hash is optional
        }
        report
    }

    /// YARA + type heuristics + archive inspection + AMSI, over one bounded read of the file.
    /// `Err` when the content cannot be read.
    fn scan_content(
        &self,
        path: &Path,
        name: &str,
        media_like: bool,
        ctx: &Result<Option<AmsiCtx>, LayerStatus>,
        report: &mut FileReport,
    ) -> Result<Vec<Finding>, (NotScannedReason, String)> {
        let mut file = File::open(path).map_err(read_error)?;
        let len = file.metadata().map_err(read_error)?.len();
        let mut head = Vec::with_capacity(filetype::SNIFF_LEN);
        (&mut file)
            .take(filetype::SNIFF_LEN as u64)
            .read_to_end(&mut head)
            .map_err(read_error)?;
        let kind = filetype::detect(&head);
        report.detected_type = kind;
        let mut findings = heuristics::type_findings(name, kind, None);
        let mut notes = Vec::new();

        let (ranges, partial) = yara::read_ranges(&mut file, len).map_err(read_error)?;
        let partial_note = format!(
            "file is larger than {} MiB: only the first and last {} MiB were scanned",
            yara::FULL_SCAN_MAX >> 20,
            yara::PART_LEN >> 20
        );
        match yara::scan_ranges(&ranges) {
            Ok(f) => findings.extend(f),
            Err(e) => return Err((NotScannedReason::ScanFailed, format!("YARA: {e}"))),
        }
        if partial {
            notes.push(partial_note.clone());
        }

        match ctx {
            Err(st) => report.antivirus = st.clone(),
            Ok(Some(amsi)) => {
                match self.amsi_scan(amsi, path, &ranges) {
                    Ok(Some(f)) => findings.push(f),
                    Ok(None) => {}
                    Err(st) => report.antivirus = st,
                }
                if partial && report.antivirus == LayerStatus::Scanned {
                    report.antivirus = LayerStatus::Partial { note: partial_note };
                }
            }
            Ok(None) => {
                if let AvEngine::None(st) = &self.antivirus {
                    report.antivirus = st.clone();
                }
            }
        }

        if kind == Some(FileKind::Zip) {
            let a = archive::scan_zip(file, name, &self.opts.archive, media_like);
            findings.extend(a.findings);
            notes.extend(a.incomplete);
        }
        if matches!(kind, Some(FileKind::Rar | FileKind::SevenZip)) {
            notes.push("archive contents were not inspected (RAR/7z)".into());
        }
        if !notes.is_empty() {
            report.yara = LayerStatus::Partial {
                note: notes.join("; "),
            };
        }
        Ok(findings)
    }

    /// All ranges of one file go through one AMSI session, in bounded chunks.
    #[cfg(windows)]
    fn amsi_scan(
        &self,
        amsi: &amsi::Amsi,
        path: &Path,
        ranges: &[Vec<u8>],
    ) -> Result<Option<Finding>, LayerStatus> {
        let err = |reason, detail| LayerStatus::NotScanned { reason, detail };
        let gone = |detail: String| {
            let reason = if path.exists() {
                NotScannedReason::AntivirusError
            } else {
                NotScannedReason::RemovedByAv
            };
            err(reason, detail)
        };
        let session = amsi.session().map_err(gone)?;
        let content_name = path.to_string_lossy();
        let mut blocked = None;
        for r in ranges {
            match amsi::scan_chunked(r, amsi::CHUNK, amsi::CHUNK_OVERLAP, |c| {
                session.scan(c, &content_name)
            })
            .map_err(gone)?
            {
                amsi::AmsiVerdict::Detected(code) => {
                    let providers = match &self.antivirus {
                        AvEngine::Amsi(p) => p.join(", "),
                        _ => "antivirus".into(),
                    };
                    return Ok(Some(Finding {
                        layer: Layer::Antivirus,
                        severity: Severity::High,
                        id: "antivirus.amsi".into(),
                        description: format!(
                            "Your antivirus ({providers}) reported this file as malicious (AMSI result {code})."
                        ),
                        location: None,
                    }));
                }
                amsi::AmsiVerdict::BlockedByAdmin(code) => blocked = Some(code),
                amsi::AmsiVerdict::NotDetected(_) => {}
            }
        }
        match blocked {
            Some(code) => Err(err(
                NotScannedReason::BlockedByAdmin,
                format!("an administrator policy blocked the scan (AMSI result {code})"),
            )),
            None => Ok(None),
        }
    }

    #[cfg(not(windows))]
    fn amsi_scan(
        &self,
        _: &AmsiCtx,
        _: &Path,
        _: &[Vec<u8>],
    ) -> Result<Option<Finding>, LayerStatus> {
        Ok(None)
    }

    fn defender_scan(&self, d: &Defender, path: &Path) -> Result<Vec<Finding>, LayerStatus> {
        match d.scan_file(path, self.opts.defender_timeout) {
            DefenderOutcome::NoThreats => Ok(Vec::new()),
            DefenderOutcome::Threats(names) => Ok(names
                .into_iter()
                .map(|t| Finding {
                    layer: Layer::Antivirus,
                    severity: Severity::High,
                    id: "antivirus.defender".into(),
                    description: format!("Windows Defender detected {t}."),
                    location: None,
                })
                .collect()),
            DefenderOutcome::NotScanned { reason, detail } => {
                let reason = if path.exists() {
                    reason
                } else {
                    NotScannedReason::RemovedByAv
                };
                Err(LayerStatus::NotScanned { reason, detail })
            }
        }
    }
}

fn pick_antivirus() -> AvEngine {
    #[cfg(windows)]
    let amsi_why = {
        let providers = amsi::providers();
        if providers.is_empty() {
            "no AMSI provider is registered".to_string()
        } else {
            match amsi::Amsi::new() {
                Ok(_) => return AvEngine::Amsi(providers),
                Err(e) => e,
            }
        }
    };
    #[cfg(not(windows))]
    let amsi_why = "AMSI is Windows-only".to_string();
    match Defender::locate() {
        Ok(d) => AvEngine::Defender(d),
        Err(def_why) => AvEngine::None(LayerStatus::NotScanned {
            reason: NotScannedReason::AntivirusUnavailable,
            detail: format!("{amsi_why}; Defender fallback: {def_why}"),
        }),
    }
}

fn content_ok(r: &FileReport) -> bool {
    !matches!(r.yara, LayerStatus::NotScanned { .. })
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A file that vanished or was refused with ERROR_VIRUS_INFECTED is reported as removed by AV
/// (best effort, contracts.md §9); anything else is a plain scan failure.
fn read_error(e: io::Error) -> (NotScannedReason, String) {
    let reason = if e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(225) {
        NotScannedReason::RemovedByAv
    } else {
        NotScannedReason::ScanFailed
    };
    (reason, e.to_string())
}

#[cfg(test)]
mod tests;
