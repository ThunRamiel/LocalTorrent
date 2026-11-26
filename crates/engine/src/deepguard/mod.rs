//! DeepGuard: multi-layer scan of a completed torrent (contracts.md §9).
//!
//! Layers: Windows Defender (`MpCmdRun`), bundled YARA rules (`yara-x`), and heuristics
//! (real type vs extension, name tricks, ZIP inspection with limits). Files are only read:
//! never executed, opened with an associated program, or modified.
//!
//! The scan is synchronous and can take minutes on big torrents; call it from
//! `spawn_blocking`. `NoFindings` means "no known threats found", never "safe".
//!
//! Types here are provisional and move to `api` during integration.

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

/// Why a layer or a whole file was not scanned. Serialized as the contract's snake_case names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotScannedReason {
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
    /// Only Defender detections and `severity = "high"` YARA rules. Makes the file Malicious.
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Layer {
    Defender,
    Yara,
    Heuristics,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub layer: Layer,
    pub severity: Severity,
    /// Stable id, e.g. `yara.EICAR_Test_File`, `heuristic.double_extension`, `defender`.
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

impl Verdict {
    /// Torrent verdict = worst file verdict. NotScanned ranks above NoFindings so an
    /// unscanned file is never hidden behind "no known threats found".
    fn rank(self) -> u8 {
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
    pub defender: LayerStatus,
    pub yara: LayerStatus,
    pub heuristics: LayerStatus,
    pub detected_type: Option<FileKind>,
    /// Computed only for Suspicious/Malicious files (it costs a full read).
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineInfo {
    pub defender_platform: Option<String>,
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
}

#[derive(Debug, Clone)]
pub struct ScanRequest {
    pub torrent_name: String,
    /// Absolute paths of the completed torrent's selected files.
    pub files: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub use_defender: bool,
    pub defender_timeout: Duration,
    pub archive: ArchiveLimits,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            use_defender: true,
            defender_timeout: Duration::from_secs(300),
            archive: ArchiveLimits::default(),
        }
    }
}

pub struct Scanner {
    defender: Result<Defender, LayerStatus>,
    opts: ScanOptions,
}

impl Scanner {
    /// Locates Defender once (if enabled in `opts`).
    pub fn new(opts: ScanOptions) -> Self {
        let defender = if opts.use_defender {
            Defender::locate().map_err(|detail| LayerStatus::NotScanned {
                reason: NotScannedReason::DefenderUnavailable,
                detail,
            })
        } else {
            Err(LayerStatus::NotScanned {
                reason: NotScannedReason::DefenderUnavailable,
                detail: "Defender layer turned off in scan options".into(),
            })
        };
        Self { defender, opts }
    }

    pub fn defender_available(&self) -> bool {
        self.defender.is_ok()
    }

    pub fn scan(&self, req: &ScanRequest) -> SecurityReport {
        let names: Vec<String> = req.files.iter().map(|p| file_name(p)).collect();
        let media_like = heuristics::media_like(&req.torrent_name, &names);
        let files: Vec<FileReport> = req
            .files
            .iter()
            .map(|p| self.scan_file(p, media_like))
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
                defender_platform: self
                    .defender
                    .as_ref()
                    .ok()
                    .and_then(|d| d.platform_version.clone()),
                yara_x: YARA_X_VERSION.into(),
                rules: RULES_VERSION.into(),
            },
        }
    }

    pub fn scan_file(&self, path: &Path, media_like: bool) -> FileReport {
        let name = file_name(path);
        let mut findings = heuristics::name_findings(&name, media_like, None);
        let mut report = FileReport {
            path: path.to_path_buf(),
            verdict: Verdict::NoFindings,
            findings: Vec::new(),
            defender: LayerStatus::Scanned,
            yara: LayerStatus::Scanned,
            heuristics: LayerStatus::Scanned,
            detected_type: None,
            sha256: None,
        };

        let content = self.scan_content(path, &name, media_like, &mut report);
        match content {
            Ok(f) => findings.extend(f),
            Err((reason, detail)) => {
                let st = LayerStatus::NotScanned { reason, detail };
                report.yara = st.clone();
                report.heuristics = LayerStatus::Partial {
                    note: "only the file name was checked".into(),
                };
                report.defender = st;
            }
        }
        if content_ok(&report) {
            match self.defender_scan(path) {
                Ok(f) => findings.extend(f),
                Err(st) => report.defender = st,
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

    /// YARA + type heuristics + archive inspection. `Err` when the content cannot be read.
    fn scan_content(
        &self,
        path: &Path,
        name: &str,
        media_like: bool,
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

        match yara::scan_file(&mut file, len) {
            Ok((f, partial)) => {
                findings.extend(f);
                if partial {
                    notes.push(format!(
                        "file is larger than {} MiB: only the first and last {} MiB were scanned",
                        yara::FULL_SCAN_MAX >> 20,
                        yara::PART_LEN >> 20
                    ));
                }
            }
            Err(e) => return Err((NotScannedReason::ScanFailed, format!("YARA: {e}"))),
        }
        if kind == Some(FileKind::Zip) {
            let a = archive::scan_zip(file, name, &self.opts.archive, media_like);
            findings.extend(a.findings);
            notes.extend(a.incomplete);
        }
        if !notes.is_empty() {
            report.yara = LayerStatus::Partial {
                note: notes.join("; "),
            };
        }
        Ok(findings)
    }

    fn defender_scan(&self, path: &Path) -> Result<Vec<Finding>, LayerStatus> {
        let d = self.defender.as_ref().map_err(Clone::clone)?;
        match d.scan_file(path, self.opts.defender_timeout) {
            DefenderOutcome::NoThreats => Ok(Vec::new()),
            DefenderOutcome::Threats(names) => Ok(names
                .into_iter()
                .map(|t| Finding {
                    layer: Layer::Defender,
                    severity: Severity::High,
                    id: "defender".into(),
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
