//! ZIP inspection with hard limits. Nothing is extracted to disk; small entries are read into
//! memory (capped) for type detection and YARA. Hitting a limit is a finding, never a crash.

use std::{
    io::{Cursor, Read, Seek},
    time::{Duration, Instant},
};

use super::{Finding, Layer, Severity, filetype, heuristics, yara};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveLimits {
    /// Outermost archive is depth 1.
    pub max_depth: u32,
    /// Sum of uncompressed sizes over the archive and everything nested in it.
    pub max_total_uncompressed: u64,
    pub max_ratio: u64,
    /// Ratio is only judged for entries at least this big (small text compresses very well).
    pub ratio_min_size: u64,
    pub max_entries: usize,
    pub max_time: Duration,
    /// Entries up to this size are read into memory for type detection, YARA and nesting.
    pub max_entry_content: u64,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self {
            max_depth: 3,
            max_total_uncompressed: 4 << 30,
            max_ratio: 100,
            ratio_min_size: 1 << 20,
            max_entries: 10_000,
            max_time: Duration::from_secs(30),
            max_entry_content: 16 << 20,
        }
    }
}

pub struct ArchiveScan {
    pub findings: Vec<Finding>,
    /// Plain-text notes on what could not be inspected (not findings).
    pub incomplete: Vec<String>,
}

struct Ctx<'a> {
    limits: &'a ArchiveLimits,
    media_like: bool,
    deadline: Instant,
    total: u64,
    entries: usize,
    /// Set once a global limit is hit; stops all further work.
    stopped: bool,
    depth_reported: bool,
    out: ArchiveScan,
}

pub fn scan_zip<R: Read + Seek>(
    reader: R,
    archive_name: &str,
    limits: &ArchiveLimits,
    media_like: bool,
) -> ArchiveScan {
    let mut ctx = Ctx {
        limits,
        media_like,
        deadline: Instant::now() + limits.max_time,
        total: 0,
        entries: 0,
        stopped: false,
        depth_reported: false,
        out: ArchiveScan {
            findings: Vec::new(),
            incomplete: Vec::new(),
        },
    };
    walk(reader, archive_name, 1, &mut ctx);
    ctx.out
}

fn bomb(ctx: &mut Ctx, sev: Severity, id: &str, why: String, location: &str) {
    ctx.out.findings.push(Finding {
        layer: Layer::Heuristics,
        severity: sev,
        id: format!("archive.{id}"),
        description: why,
        location: Some(location.to_string()),
    });
}

fn walk<R: Read + Seek>(reader: R, prefix: &str, depth: u32, ctx: &mut Ctx) {
    let mut zip = match zip::ZipArchive::new(reader) {
        Ok(z) => z,
        Err(e) => {
            ctx.out
                .incomplete
                .push(format!("{prefix}: ZIP could not be read ({e})"));
            return;
        }
    };
    let (mut encrypted, mut too_big, mut unreadable) = (0usize, 0usize, 0usize);
    for i in 0..zip.len() {
        if ctx.stopped {
            return;
        }
        if Instant::now() > ctx.deadline {
            ctx.stopped = true;
            let why = format!(
                "Inspecting this archive took longer than {} s and was stopped; the rest was not checked. Very large or deeply nested archives can be a decompression bomb.",
                ctx.limits.max_time.as_secs()
            );
            bomb(ctx, Severity::Low, "time_limit", why, prefix);
            return;
        }
        ctx.entries += 1;
        if ctx.entries > ctx.limits.max_entries {
            ctx.stopped = true;
            let why = format!(
                "The archive has more than {} entries; only the first ones were checked. Huge entry counts are a known decompression-bomb trait.",
                ctx.limits.max_entries
            );
            bomb(ctx, Severity::Low, "entry_limit", why, prefix);
            return;
        }
        let (name, size, csize, is_enc) = match zip.by_index_raw(i) {
            Ok(f) if f.is_dir() => continue,
            Ok(f) => (
                f.name().map(|n| n.into_owned()).unwrap_or_default(),
                f.size(),
                f.compressed_size(),
                f.encrypted(),
            ),
            Err(_) => {
                unreadable += 1;
                continue;
            }
        };
        let location = format!("{prefix}/{name}");
        let base = name.rsplit(['/', '\\']).next().unwrap_or(&name);
        ctx.out.findings.extend(heuristics::name_findings(
            base,
            ctx.media_like,
            Some(&location),
        ));

        ctx.total = ctx.total.saturating_add(size);
        if ctx.total > ctx.limits.max_total_uncompressed {
            ctx.stopped = true;
            let why = format!(
                "The archive unpacks to more than {} GiB in total, so inspection stopped. This can be a decompression bomb, or simply a very large archive.",
                ctx.limits.max_total_uncompressed >> 30
            );
            bomb(ctx, Severity::Low, "size_limit", why, prefix);
            return;
        }
        if size >= ctx.limits.ratio_min_size && (csize == 0 || size / csize > ctx.limits.max_ratio)
        {
            let why = format!(
                "This entry is compressed more than {}:1 ({} bytes packed to {}). Extreme ratios are typical of decompression bombs; it was not unpacked.",
                ctx.limits.max_ratio, size, csize
            );
            bomb(ctx, Severity::Suspicious, "ratio_limit", why, &location);
            continue;
        }
        if is_enc {
            encrypted += 1;
            continue;
        }
        if size > ctx.limits.max_entry_content {
            too_big += 1;
            continue;
        }
        let mut buf = Vec::new();
        let cap = ctx.limits.max_entry_content;
        let read = zip.by_index(i).map_err(|e| e.to_string()).and_then(|f| {
            f.take(cap + 1)
                .read_to_end(&mut buf)
                .map_err(|e| e.to_string())
        });
        if read.is_err() {
            unreadable += 1;
            continue;
        }
        if buf.len() as u64 > size {
            let why = "This entry unpacks to more data than its header declares, a trick used to get around size checks. It was not inspected further.".to_string();
            bomb(ctx, Severity::Suspicious, "size_mismatch", why, &location);
            continue;
        }
        let kind = filetype::detect(&buf);
        ctx.out
            .findings
            .extend(heuristics::type_findings(base, kind, Some(&location)));
        match yara::scan_bytes(&buf, Some(&location)) {
            Ok(f) => ctx.out.findings.extend(f),
            Err(e) => ctx
                .out
                .incomplete
                .push(format!("{location}: YARA scan failed ({e})")),
        }
        if kind == Some(filetype::FileKind::Zip) {
            if depth >= ctx.limits.max_depth {
                if !ctx.depth_reported {
                    ctx.depth_reported = true;
                    let why = format!(
                        "Archives are nested more than {} levels deep; the inner ones were not opened. Deep nesting is a known decompression-bomb and evasion trick.",
                        ctx.limits.max_depth
                    );
                    bomb(ctx, Severity::Suspicious, "depth_limit", why, &location);
                }
            } else {
                walk(Cursor::new(buf), &location, depth + 1, ctx);
            }
        }
    }
    for (n, what) in [
        (encrypted, "password-protected"),
        (
            too_big,
            "larger than the in-memory limit, checked by name only",
        ),
        (
            unreadable,
            "unreadable (damaged or unsupported compression)",
        ),
    ] {
        if n > 0 {
            ctx.out
                .incomplete
                .push(format!("{prefix}: {n} entries {what}"));
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    /// Builds an in-memory zip from (name, bytes) pairs, deflated.
    pub fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(false);
        for (name, data) in entries {
            w.start_file(*name, opts).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn ids(s: &ArchiveScan) -> Vec<&str> {
        s.findings.iter().map(|f| f.id.as_str()).collect()
    }

    #[test]
    fn exe_inside_zip_in_media_torrent() {
        let z = make_zip(&[("extras/setup.exe", b"MZ\x90\0"), ("readme.txt", b"hi")]);
        let s = scan_zip(
            Cursor::new(z.clone()),
            "x.zip",
            &ArchiveLimits::default(),
            true,
        );
        assert!(ids(&s).contains(&"heuristic.executable_in_media"));
        assert_eq!(
            s.findings[0].location.as_deref(),
            Some("x.zip/extras/setup.exe")
        );
        // Same archive in a software torrent: an .exe is normal.
        let s = scan_zip(Cursor::new(z), "x.zip", &ArchiveLimits::default(), false);
        assert!(s.findings.is_empty(), "{:?}", ids(&s));
    }

    #[test]
    fn disguised_pe_inside_zip() {
        let z = make_zip(&[("clip.mp4", b"MZ\x90\0\x03\0\0\0")]);
        let s = scan_zip(Cursor::new(z), "x.zip", &ArchiveLimits::default(), false);
        assert_eq!(ids(&s), ["heuristic.disguised_executable"]);
    }

    #[test]
    fn high_ratio_entry_is_flagged_not_unpacked() {
        let zeros = vec![0u8; 8 << 20]; // ~8 KiB deflated, ratio ~1000:1
        let z = make_zip(&[("bomb.bin", &zeros)]);
        assert!(z.len() < 100_000);
        let s = scan_zip(Cursor::new(z), "b.zip", &ArchiveLimits::default(), false);
        assert_eq!(ids(&s), ["archive.ratio_limit"]);
        assert_eq!(s.findings[0].severity, Severity::Suspicious);
    }

    #[test]
    fn nesting_beyond_depth_limit() {
        let mut z = make_zip(&[("inner.txt", b"hello")]);
        for _ in 0..3 {
            z = make_zip(&[("nested.zip", &z)]);
        }
        // 4 levels: outer(1) > nested(2) > nested(3) > nested(4: not opened)
        let s = scan_zip(
            Cursor::new(z.clone()),
            "n.zip",
            &ArchiveLimits::default(),
            false,
        );
        assert_eq!(ids(&s), ["archive.depth_limit"]);
        // 3 levels are fine.
        let three = make_zip(&[("nested.zip", &make_zip(&[("a.txt", b"x")]))]);
        let three = make_zip(&[("nested.zip", &three)]);
        let s = scan_zip(
            Cursor::new(three),
            "n.zip",
            &ArchiveLimits::default(),
            false,
        );
        assert!(s.findings.is_empty(), "{:?}", ids(&s));
    }

    #[test]
    fn total_size_entry_count_and_time_limits() {
        let z = make_zip(&[("a.txt", &[b'a'; 4000]), ("b.txt", &[b'b'; 4000])]);
        let small = ArchiveLimits {
            max_total_uncompressed: 5000,
            ..Default::default()
        };
        let s = scan_zip(Cursor::new(z.clone()), "s.zip", &small, false);
        assert_eq!(ids(&s), ["archive.size_limit"]);

        let few = ArchiveLimits {
            max_entries: 1,
            ..Default::default()
        };
        let s = scan_zip(Cursor::new(z.clone()), "s.zip", &few, false);
        assert_eq!(ids(&s), ["archive.entry_limit"]);

        let no_time = ArchiveLimits {
            max_time: Duration::ZERO,
            ..Default::default()
        };
        let s = scan_zip(Cursor::new(z), "s.zip", &no_time, false);
        assert_eq!(ids(&s), ["archive.time_limit"]);
    }

    #[test]
    fn many_entries_hit_default_entry_limit() {
        let names: Vec<String> = (0..10_001).map(|i| format!("f{i}.txt")).collect();
        let entries: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b""[..])).collect();
        let s = scan_zip(
            Cursor::new(make_zip(&entries)),
            "m.zip",
            &ArchiveLimits::default(),
            false,
        );
        assert_eq!(ids(&s), ["archive.entry_limit"]);
    }

    #[test]
    fn garbage_is_incomplete_not_a_finding() {
        let s = scan_zip(
            Cursor::new(b"PK\x03\x04garbage".to_vec()),
            "g.zip",
            &ArchiveLimits::default(),
            false,
        );
        assert!(s.findings.is_empty());
        assert_eq!(s.incomplete.len(), 1);
    }
}
