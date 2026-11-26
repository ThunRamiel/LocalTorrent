//! Scanner-level tests with controlled, benign samples created at test time.

use std::fs;

use super::*;

fn no_defender() -> Scanner {
    Scanner::new(ScanOptions {
        use_defender: false,
        ..Default::default()
    })
}

/// EICAR assembled at test time from the hex patterns of our own EICAR rule. The test binary
/// must not carry its own copy: Norton 360 blocked it even with the bytes XOR-masked.
fn eicar() -> Vec<u8> {
    let src = yara::rule_source("eicar.yar").unwrap();
    let hex = |var: &str| -> Vec<u8> {
        let line = src
            .lines()
            .find(|l| l.trim_start().starts_with(var))
            .unwrap();
        let body = &line[line.find('{').unwrap() + 1..line.find('}').unwrap()];
        body.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    };
    [hex("$p1"), hex("$p2")].concat()
}

fn ids(r: &FileReport) -> Vec<&str> {
    r.findings.iter().map(|f| f.id.as_str()).collect()
}

fn pe_bytes() -> Vec<u8> {
    let mut b = b"MZ\x90\0\x03\0\0\0\x04\0\0\0\xff\xff".to_vec();
    b.resize(512, 0);
    b
}

/// Writes the EICAR file; `None` if antivirus blocked or removed it immediately.
fn write_eicar(dir: &Path) -> Option<PathBuf> {
    let p = dir.join("eicar.com");
    if let Err(e) = fs::write(&p, eicar()) {
        println!("EICAR write refused (likely real-time antivirus): {e}");
        return None;
    }
    Some(p)
}

fn accept_removed_by_av(r: &FileReport) -> bool {
    if r.verdict
        == (Verdict::NotScanned {
            reason: NotScannedReason::RemovedByAv,
        })
    {
        println!("EICAR file was removed by antivirus before the scan; accepted as removed_by_av");
        return true;
    }
    false
}

#[test]
fn eicar_in_memory_is_high() {
    let f = yara::scan_bytes(&eicar(), None).unwrap();
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(
        (f[0].id.as_str(), f[0].severity),
        ("yara.EICAR_Test_File", Severity::High)
    );
    assert!(f[0].description.contains("EICAR"));
}

/// The EICAR bytes reach disk only deflated inside a ZIP (see `eicar()` for why).
#[test]
fn eicar_inside_zip_is_malicious() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("pack.zip");
    if let Err(e) = fs::write(&p, archive::tests::make_zip(&[("t/sample.com", &eicar())])) {
        println!("write refused (likely real-time antivirus): {e}");
        return;
    }
    let report = no_defender().scan(&ScanRequest {
        torrent_name: "av test".into(),
        files: vec![p],
    });
    let r = &report.files[0];
    if accept_removed_by_av(r) {
        return;
    }
    assert_eq!(
        (r.verdict, report.verdict),
        (Verdict::Malicious, Verdict::Malicious),
        "{r:?}"
    );
    let f = r
        .findings
        .iter()
        .find(|f| f.id == "yara.EICAR_Test_File")
        .unwrap();
    assert_eq!(f.location.as_deref(), Some("pack.zip/t/sample.com"));
    assert!(r.sha256.is_some());
    assert!(matches!(r.defender, LayerStatus::NotScanned { .. }));
    assert_eq!(report.engines.rules, RULES_VERSION);
}

#[test]
#[ignore = "writes a plain EICAR file; run with --ignored where the local AV allows it"]
fn eicar_file_is_malicious_via_yara() {
    let dir = tempfile::tempdir().unwrap();
    let Some(p) = write_eicar(dir.path()) else {
        return;
    };
    let report = no_defender().scan(&ScanRequest {
        torrent_name: "av test".into(),
        files: vec![p],
    });
    let r = &report.files[0];
    if accept_removed_by_av(r) {
        return;
    }
    assert_eq!(r.verdict, Verdict::Malicious, "{r:?}");
    assert_eq!(report.verdict, Verdict::Malicious);
    let f = r
        .findings
        .iter()
        .find(|f| f.id == "yara.EICAR_Test_File")
        .unwrap();
    assert_eq!((f.layer, f.severity), (Layer::Yara, Severity::High));
    assert!(f.description.contains("EICAR"));
    assert!(r.sha256.is_some());
    assert!(matches!(r.defender, LayerStatus::NotScanned { .. }));
    assert_eq!(report.engines.rules, RULES_VERSION);
}

#[test]
#[ignore = "writes a plain EICAR file; run with --ignored where the local AV allows it"]
fn eicar_with_defender_if_available() {
    let scanner = Scanner::new(ScanOptions::default());
    if let Err(LayerStatus::NotScanned { detail, .. }) = &scanner.defender {
        println!("SKIP Defender EICAR check: Defender unavailable ({detail})");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let Some(p) = write_eicar(dir.path()) else {
        return;
    };
    let r = scanner.scan_file(&p, false);
    if accept_removed_by_av(&r) {
        return;
    }
    assert_eq!(r.verdict, Verdict::Malicious, "{r:?}");
    match &r.defender {
        LayerStatus::Scanned => assert!(
            r.findings.iter().any(|f| f.layer == Layer::Defender),
            "Defender ran but reported no threat: {r:?}"
        ),
        LayerStatus::NotScanned { reason, detail } => {
            println!("Defender did not scan the EICAR file ({reason:?}: {detail}); YARA still did")
        }
        LayerStatus::Partial { .. } => unreachable!(),
    }
}

#[test]
fn disguised_pe_named_mp4() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("clip.mp4");
    fs::write(&p, pe_bytes()).unwrap();
    let r = no_defender().scan_file(&p, true);
    assert_eq!(r.verdict, Verdict::Suspicious);
    assert_eq!(ids(&r), ["heuristic.disguised_executable"]);
    assert_eq!(r.detected_type, Some(FileKind::Pe));
    assert!(r.findings[0].description.contains(".mp4"));
}

#[test]
fn double_extension_and_rtl_names() {
    let dir = tempfile::tempdir().unwrap();
    let double = dir.path().join("movie.mp4.exe");
    let rtl = dir.path().join("holiday\u{202e}4pm.exe");
    fs::write(&double, pe_bytes()).unwrap();
    fs::write(&rtl, pe_bytes()).unwrap();
    let s = no_defender();
    let r = s.scan_file(&double, false);
    assert_eq!(
        (r.verdict, ids(&r)),
        (Verdict::Suspicious, vec!["heuristic.double_extension"])
    );
    let r = s.scan_file(&rtl, false);
    assert_eq!(r.verdict, Verdict::Suspicious);
    assert!(ids(&r).contains(&"heuristic.bidi_control"));
}

#[test]
fn media_torrent_with_exe_and_zip() {
    let dir = tempfile::tempdir().unwrap();
    let mkv = dir.path().join("movie.mkv");
    let exe = dir.path().join("codec.exe");
    let zip = dir.path().join("extras.zip");
    fs::write(&mkv, b"\x1a\x45\xdf\xa3\x93\x42\x82\x88matroska").unwrap();
    fs::write(&exe, pe_bytes()).unwrap();
    fs::write(
        &zip,
        archive::tests::make_zip(&[("setup.exe", &pe_bytes()), ("cover.txt", b"hi")]),
    )
    .unwrap();
    let report = no_defender().scan(&ScanRequest {
        torrent_name: "Some.Movie.2020.1080p.BluRay.x264".into(),
        files: vec![mkv, exe, zip],
    });
    assert_eq!(report.verdict, Verdict::Suspicious);
    assert_eq!(report.files[0].verdict, Verdict::NoFindings);
    assert_eq!(ids(&report.files[1]), ["heuristic.executable_in_media"]);
    let z = &report.files[2];
    assert_eq!(ids(z), ["heuristic.executable_in_media"]);
    assert_eq!(
        z.findings[0].location.as_deref(),
        Some("extras.zip/setup.exe")
    );
}

#[test]
fn zip_bomb_entry_via_scanner() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("data.zip");
    fs::write(
        &p,
        archive::tests::make_zip(&[("zeros.img", &vec![0u8; 4 << 20])]),
    )
    .unwrap();
    let r = no_defender().scan_file(&p, false);
    assert_eq!(r.verdict, Verdict::Suspicious);
    assert_eq!(ids(&r), ["archive.ratio_limit"]);
}

#[test]
fn unknown_blob_and_clean_files_are_not_flagged() {
    let dir = tempfile::tempdir().unwrap();
    let blob: Vec<u8> = (0..100_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let mut jpeg = b"\xff\xd8\xff\xe0\0\x10JFIF\0".to_vec();
    jpeg.resize(2048, 0x55);
    let files = [
        ("blob.xyz", blob.clone()),
        ("blob.bin", blob),
        ("readme.txt", b"Plain text release notes.\r\n".to_vec()),
        ("photo.jpg", jpeg),
        ("empty.dat", Vec::new()),
    ];
    let s = no_defender();
    for (name, data) in files {
        let p = dir.path().join(name);
        fs::write(&p, data).unwrap();
        let r = s.scan_file(&p, false);
        assert_eq!(r.verdict, Verdict::NoFindings, "{name}: {r:?}");
        assert_eq!(r.yara, LayerStatus::Scanned);
    }
}

#[test]
fn missing_file_is_not_scanned_and_outranks_no_findings() {
    let dir = tempfile::tempdir().unwrap();
    let ok = dir.path().join("ok.txt");
    fs::write(&ok, b"fine").unwrap();
    let report = no_defender().scan(&ScanRequest {
        torrent_name: "x".into(),
        files: vec![ok, dir.path().join("gone.txt")],
    });
    let gone = Verdict::NotScanned {
        reason: NotScannedReason::RemovedByAv,
    };
    assert_eq!(report.files[1].verdict, gone);
    assert_eq!(report.verdict, gone);
    let json = serde_json::to_string(&report).unwrap();
    assert!(json.contains("\"reason\":\"removed_by_av\""), "{json}");
    assert!(!json.to_lowercase().contains("safe"), "{json}");
}

#[test]
fn large_file_scans_head_and_tail() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("big.log");
    let f = File::create(&p).unwrap();
    f.set_len(yara::FULL_SCAN_MAX + (1 << 20)).unwrap();
    drop(f);
    let mut f = fs::OpenOptions::new().append(true).open(&p).unwrap();
    let line = format!("\n{}\n", yara::encoded_ps_sample());
    std::io::Write::write_all(&mut f, line.as_bytes()).unwrap();
    drop(f);
    let r = no_defender().scan_file(&p, false);
    assert_eq!(ids(&r), ["yara.PowerShell_Encoded_Command"]);
    assert!(
        matches!(r.yara, LayerStatus::Partial { .. }),
        "{:?}",
        r.yara
    );
}

#[test]
fn defender_turned_off_is_visible_per_layer() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.txt");
    fs::write(&p, b"text").unwrap();
    let r = no_defender().scan_file(&p, false);
    assert_eq!(r.verdict, Verdict::NoFindings);
    assert!(matches!(
        r.defender,
        LayerStatus::NotScanned {
            reason: NotScannedReason::DefenderUnavailable,
            ..
        }
    ));
}
