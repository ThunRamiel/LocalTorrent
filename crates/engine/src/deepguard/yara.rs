//! Layer 2: bundled YARA rules via `yara-x`, compiled once and reused.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    sync::OnceLock,
    time::Duration,
};

use yara_x::MetaValue;

use super::{Finding, Layer, Severity};

/// Bump whenever a rule file changes; stored with every scan (`scans.engines`).
pub const RULES_VERSION: &str = "lt-starter-1";
pub const YARA_X_VERSION: &str = "1.25.0";

// Rule text is embedded XOR-masked (done at compile time) and unmasked at runtime. Plain
// dropper patterns inside our own executable make antivirus heuristics delete it; seen with
// Norton 360 on the unit-test binary. Same reason AV vendors obfuscate signature databases.
const MASK: u8 = 0xA5;

pub(crate) const fn mask<const N: usize>(src: &[u8]) -> [u8; N] {
    let mut out = [0u8; N];
    let mut i = 0;
    while i < N {
        out[i] = src[i] ^ MASK;
        i += 1;
    }
    out
}

pub(crate) fn unmask(src: &[u8]) -> String {
    String::from_utf8(src.iter().map(|b| b ^ MASK).collect()).expect("rule files are UTF-8")
}

macro_rules! masked {
    ($path:literal) => {{
        const RAW: &[u8] = include_bytes!($path);
        const MASKED: [u8; RAW.len()] = mask(RAW);
        &MASKED
    }};
}

const SOURCES: &[(&str, &[u8])] = &[
    ("eicar.yar", masked!("rules/eicar.yar")),
    ("scripts.yar", masked!("rules/scripts.yar")),
    ("office.yar", masked!("rules/office.yar")),
    ("shortcuts.yar", masked!("rules/shortcuts.yar")),
];

/// Files up to this size are scanned whole; bigger ones only head and tail (`PART_LEN` each).
/// Bounded memory per scan; droppers and script payloads sit in small files or at the ends.
pub const FULL_SCAN_MAX: u64 = 64 << 20;
pub const PART_LEN: u64 = 16 << 20;
const SCAN_TIMEOUT: Duration = Duration::from_secs(30);

pub fn rules() -> Result<&'static yara_x::Rules, String> {
    static RULES: OnceLock<Result<yara_x::Rules, String>> = OnceLock::new();
    RULES
        .get_or_init(|| {
            let mut c = yara_x::Compiler::new();
            for (name, src) in SOURCES {
                c.add_source(unmask(src).as_str())
                    .map_err(|e| format!("{name}: {e}"))?;
            }
            Ok(c.build())
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Scans a buffer; `location` is set for archive entries.
pub fn scan_bytes(data: &[u8], location: Option<&str>) -> Result<Vec<Finding>, String> {
    let mut scanner = yara_x::Scanner::new(rules()?);
    scanner.set_timeout(SCAN_TIMEOUT);
    let results = scanner.scan(data).map_err(|e| e.to_string())?;
    Ok(results
        .matching_rules()
        .map(|r| {
            let mut severity = Severity::Suspicious; // conservative default for a missing tag
            let mut description = format!("Matched YARA rule {}", r.identifier());
            for (key, val) in r.metadata() {
                match (key, val) {
                    ("severity", MetaValue::String(s)) => {
                        severity = match s {
                            "low" => Severity::Low,
                            "high" => Severity::High,
                            _ => Severity::Suspicious,
                        }
                    }
                    ("description", MetaValue::String(s)) => description = s.to_string(),
                    _ => {}
                }
            }
            Finding {
                layer: Layer::Yara,
                severity,
                id: format!("yara.{}", r.identifier()),
                description,
                location: location.map(str::to_string),
            }
        })
        .collect())
}

/// The bounded content both YARA and the antivirus layer see: the whole file up to
/// `FULL_SCAN_MAX`, else the first and last `PART_LEN`. Returns the ranges and whether partial.
pub fn read_ranges(file: &mut File, len: u64) -> io::Result<(Vec<Vec<u8>>, bool)> {
    let read = |file: &mut File, off: u64, n: u64| -> io::Result<Vec<u8>> {
        file.seek(SeekFrom::Start(off))?;
        let mut buf = Vec::with_capacity(n as usize);
        file.take(n).read_to_end(&mut buf)?;
        Ok(buf)
    };
    if len <= FULL_SCAN_MAX {
        return Ok((vec![read(file, 0, len)?], false));
    }
    Ok((
        vec![
            read(file, 0, PART_LEN)?,
            read(file, len - PART_LEN, PART_LEN)?,
        ],
        true,
    ))
}

/// YARA over the ranges from `read_ranges`, one finding per rule.
pub fn scan_ranges(ranges: &[Vec<u8>]) -> Result<Vec<Finding>, String> {
    let mut findings: Vec<Finding> = Vec::new();
    for r in ranges {
        for f in scan_bytes(r, None)? {
            if !findings.iter().any(|g| g.id == f.id) {
                findings.push(f);
            }
        }
    }
    Ok(findings)
}

/// Benign test line: an encoded PowerShell command whose payload is Base64 of UTF-16LE
/// "Write-Output hello". Masked like the rules so it is not plain text in the test binary.
#[cfg(test)]
pub(crate) fn encoded_ps_sample() -> String {
    const RAW: &[u8] = b"powershell -NoP -e VwByAGkAdABlAC0ATwB1AHQAcAB1AHQAIABoAGUAbABsAG8A";
    const MASKED: [u8; RAW.len()] = mask(RAW);
    unmask(&MASKED)
}

#[cfg(test)]
pub(crate) fn rule_source(name: &str) -> Option<String> {
    SOURCES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, s)| unmask(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_compile_and_have_valid_metadata() {
        let rules = rules().expect("bundled rules must compile");
        let mut n = 0;
        for r in rules.iter() {
            n += 1;
            let meta: Vec<_> = r.metadata().collect();
            let sev = meta.iter().find(|(k, _)| *k == "severity");
            assert!(
                matches!(
                    sev,
                    Some((_, MetaValue::String("low" | "suspicious" | "high")))
                ),
                "{} needs severity low|suspicious|high",
                r.identifier()
            );
            assert!(
                matches!(meta.iter().find(|(k, _)| *k == "description"), Some((_, MetaValue::String(s))) if s.len() > 20),
                "{} needs a description",
                r.identifier()
            );
        }
        assert!(n >= 8, "expected the full starter set, got {n}");
    }

    #[test]
    fn benign_text_has_no_matches() {
        let text = b"Readme: run the installer, then enjoy. PowerShell is a shell.";
        assert!(scan_bytes(text, None).unwrap().is_empty());
    }

    #[test]
    fn encoded_powershell_is_suspicious() {
        let f = scan_bytes(encoded_ps_sample().as_bytes(), None).unwrap();
        assert!(f.iter().any(
            |f| f.id == "yara.PowerShell_Encoded_Command" && f.severity == Severity::Suspicious
        ));
    }

    #[test]
    fn lnk_header_matches() {
        let mut lnk = b"L\0\0\0\x01\x14\x02\0".to_vec();
        lnk.resize(76, 0);
        let f = scan_bytes(&lnk, None).unwrap();
        assert!(f.iter().any(|f| f.id == "yara.Windows_Shortcut_LNK"));
    }
}
