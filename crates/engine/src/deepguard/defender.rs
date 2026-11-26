//! Layer 1: on-demand Windows Defender scan through `MpCmdRun.exe` (contracts.md §9).
//! We only read state and run custom scans with `-DisableRemediation`; we never update,
//! configure, disable or bypass Defender.

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use super::NotScannedReason;

#[derive(Debug, Clone)]
pub struct Defender {
    pub exe: PathBuf,
    /// Platform folder name, e.g. `4.18.26080.4-0`. `None` for the Program Files fallback.
    pub platform_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefenderOutcome {
    NoThreats,
    /// Threat names from the `Threat : <name>` lines.
    Threats(Vec<String>),
    NotScanned {
        reason: NotScannedReason,
        detail: String,
    },
}

impl Defender {
    /// Finds `MpCmdRun.exe` and checks the `WinDefend` service. `Err` carries a human reason
    /// (reported as `defender_unavailable`).
    pub fn locate() -> Result<Defender, String> {
        let defender = find_binary().ok_or("MpCmdRun.exe not found")?;
        match service_state() {
            // 4 = SERVICE_RUNNING. Numeric code, so it does not depend on the UI language.
            Some(4) | None => Ok(defender),
            Some(s) => Err(format!(
                "Windows Defender antivirus service is not running (state {s}); another antivirus may be active"
            )),
        }
    }

    pub fn scan_file(&self, path: &Path, timeout: Duration) -> DefenderOutcome {
        let mut cmd = Command::new(&self.exe);
        cmd.args(["-Scan", "-ScanType", "3", "-File"])
            .arg(path)
            .args(["-DisableRemediation", "-ReturnHR"]);
        match run(cmd, timeout) {
            Ok((code, out)) => parse_output(code, &out),
            Err(e) => DefenderOutcome::NotScanned {
                reason: NotScannedReason::DefenderError,
                detail: e,
            },
        }
    }
}

fn find_binary() -> Option<Defender> {
    if let Some(pd) = std::env::var_os("ProgramData") {
        let platform = Path::new(&pd).join(r"Microsoft\Windows Defender\Platform");
        let newest = std::fs::read_dir(platform)
            .ok()?
            .flatten()
            .filter(|e| e.path().join("MpCmdRun.exe").is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .max_by_key(|n| version_key(n));
        if let Some(v) = newest {
            return Some(Defender {
                exe: Path::new(&pd)
                    .join(r"Microsoft\Windows Defender\Platform")
                    .join(&v)
                    .join("MpCmdRun.exe"),
                platform_version: Some(v),
            });
        }
    }
    let pf = std::env::var_os("ProgramFiles")?;
    let exe = Path::new(&pf).join(r"Windows Defender\MpCmdRun.exe");
    exe.is_file().then_some(Defender {
        exe,
        platform_version: None,
    })
}

/// `4.18.26080.4-0` -> [4, 18, 26080, 4, 0], compared numerically.
fn version_key(name: &str) -> Vec<u64> {
    name.split(|c: char| !c.is_ascii_digit())
        .filter_map(|p| p.parse().ok())
        .collect()
}

/// Numeric `STATE` of the WinDefend service via `sc.exe query`; `None` if it cannot be read
/// (then we just try the scan and let its output decide).
fn service_state() -> Option<u32> {
    let sc = Path::new(&std::env::var_os("SystemRoot")?).join(r"System32\sc.exe");
    let mut cmd = Command::new(sc);
    cmd.args(["query", "WinDefend"]);
    let (_, out) = run(cmd, Duration::from_secs(10)).ok()?;
    out.lines()
        .find(|l| l.trim_start().starts_with("STATE"))?
        .split(':')
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// Runs a console tool hidden, with a timeout; returns (exit code, stdout + stderr).
fn run(mut cmd: Command, timeout: Duration) -> Result<(Option<i32>, String), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not start {:?}: {e}", cmd.get_program()))?;
    // Drain pipes on threads so a chatty child cannot block on a full pipe.
    let drain = |mut r: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = r.read_to_end(&mut buf); // a read error just truncates diagnostic text
            buf
        })
    };
    let out = drain(Box::new(child.stdout.take().expect("piped")));
    let err = drain(Box::new(child.stderr.take().expect("piped")));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill(); // best effort; we report the timeout either way
                let _ = child.wait();
                return Err(format!("timed out after {} s", timeout.as_secs()));
            }
            Err(e) => return Err(format!("wait failed: {e}")),
        }
    };
    let mut text = String::from_utf8_lossy(&out.join().unwrap_or_default()).into_owned();
    text.push_str(&String::from_utf8_lossy(&err.join().unwrap_or_default()));
    Ok((status.code(), text))
}

/// Exit code 2 means "threat found OR scan error", so detections come only from threat lines.
pub(crate) fn parse_output(code: Option<i32>, out: &str) -> DefenderOutcome {
    let threats: Vec<String> = out
        .lines()
        .filter_map(|l| {
            let (key, val) = l.split_once(':')?;
            (key.trim() == "Threat" && !val.trim().is_empty()).then(|| val.trim().to_string())
        })
        .collect();
    if !threats.is_empty() {
        return DefenderOutcome::Threats(threats);
    }
    if code == Some(0) && out.contains("found no threats") {
        return DefenderOutcome::NoThreats;
    }
    let tail: String = out.lines().rev().take(4).collect::<Vec<_>>().join(" | ");
    let detail = format!("exit code {code:?}: {tail}");
    // 0x800106ba: the Defender service is not running (disabled or replaced by another AV).
    let reason = if out.contains("0x800106ba") || out.contains("0x800106BA") {
        NotScannedReason::DefenderUnavailable
    } else {
        NotScannedReason::DefenderError
    };
    DefenderOutcome::NotScanned { reason, detail }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DETECTED: &str = "Scan starting...\r\nScan finished.\r\nScanning C:\\t\\x.com found 1 threats.\r\n\r\n<===========================LIST OF DETECTED THREATS==========================>\r\n----------------------------- Threat information ------------------------------\r\nThreat                  : Virus:DOS/EICAR_Test_File\r\nResources               : 1 total\r\n    file                : C:\\t\\x.com\r\n-------------------------------------------------------------------------------\r\n";

    #[test]
    fn threat_lines_are_detections_regardless_of_exit_code() {
        let want = DefenderOutcome::Threats(vec!["Virus:DOS/EICAR_Test_File".into()]);
        assert_eq!(parse_output(Some(2), DETECTED), want);
        assert_eq!(parse_output(Some(0), DETECTED), want);
    }

    #[test]
    fn clean_output() {
        let out =
            "Scan starting...\r\nScan finished.\r\nScanning C:\\t\\a.txt found no threats.\r\n";
        assert_eq!(parse_output(Some(0), out), DefenderOutcome::NoThreats);
    }

    #[test]
    fn exit_2_without_threat_lines_is_an_error_not_a_detection() {
        let out = "Scan starting...\r\nCmdTool: Failed with hr = 0x80508023.\r\n";
        assert!(matches!(
            parse_output(Some(2), out),
            DefenderOutcome::NotScanned {
                reason: NotScannedReason::DefenderError,
                ..
            }
        ));
    }

    #[test]
    fn unclear_or_localized_output_is_an_error() {
        // Real output from a machine where Defender is disabled (Polish UI).
        let out =
            "[Failed][0x80004005] Nieokreślony błąd.\r\nCmdTool: Failed with hr = 0x80004005.\r\n";
        assert!(matches!(
            parse_output(Some(5), out),
            DefenderOutcome::NotScanned {
                reason: NotScannedReason::DefenderError,
                ..
            }
        ));
        // Exit 0 without the clean marker is unclear too.
        assert!(matches!(
            parse_output(Some(0), "something else"),
            DefenderOutcome::NotScanned { .. }
        ));
        assert!(matches!(
            parse_output(Some(0), "hr = 0x800106ba"),
            DefenderOutcome::NotScanned {
                reason: NotScannedReason::DefenderUnavailable,
                ..
            }
        ));
    }

    #[test]
    fn newest_platform_folder_wins() {
        let mut v = ["4.18.2205.7-0", "4.18.26080.4-0", "4.18.9999.1-0"];
        v.sort_by_key(|n| version_key(n));
        assert_eq!(v.last(), Some(&"4.18.26080.4-0"));
    }
}
