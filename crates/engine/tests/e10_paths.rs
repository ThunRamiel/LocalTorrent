//! E10: malicious paths in .torrent files and in magnet metadata (§8.4), end to end.
//! core_e2e covers `C:`, `CON`, `con.txt`, `a:b`, `trailing.` for .torrent files; this adds the
//! rest of the matrix and the magnet route (metadata served by a fake BEP 9 peer).

mod common;

use std::{net::SocketAddr, path::Path};

use common::*;
use engine::api::{AddSource, TorrentState};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

/// Bencoded info dict: `files` is (path components, length); `pieces` is one zeroed hash.
fn info_dict(name: &str, files: &[(Vec<String>, u64)]) -> Vec<u8> {
    let bstr = |s: &str| format!("{}:{s}", s.len());
    let mut info = String::from("d5:filesl");
    for (path, len) in files {
        info += &format!("d6:lengthi{len}e4:pathl");
        for c in path {
            info += &bstr(c);
        }
        info += "ee";
    }
    info += &format!("e4:name{}12:piece lengthi16384e6:pieces20:", bstr(name));
    let mut out = info.into_bytes();
    out.extend_from_slice(&[0u8; 20]);
    out.push(b'e');
    out
}

fn torrent(info: &[u8]) -> Vec<u8> {
    [b"d4:info".as_slice(), info, b"e"].concat()
}

fn info_hash(info: &[u8]) -> String {
    librqbit::torrent_from_bytes(&torrent(info))
        .unwrap()
        .info_hash
        .as_string()
}

fn p(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

/// (label, torrent name, files). Every case also has a harmless file next to the bad one.
type Case = (&'static str, String, Vec<(Vec<String>, u64)>);

fn cases() -> Vec<Case> {
    let ok = || (p(&["ok.txt"]), 1);
    let seg = "a".repeat(200);
    let deep: Vec<String> = vec![seg.clone(); 170]; // > 32 767 UTF-16 units
    vec![
        (
            "dotdot",
            "evil".into(),
            vec![ok(), (p(&["..", "x.txt"]), 1)],
        ),
        ("dotdot-name", "..".into(), vec![(p(&["x.txt"]), 1)]),
        (
            "backslash-abs",
            "evil".into(),
            vec![ok(), (p(&["\\Windows", "x"]), 1)],
        ),
        (
            "slash-abs",
            "evil".into(),
            vec![ok(), (p(&["/etc", "x"]), 1)],
        ),
        (
            "unc",
            "evil".into(),
            vec![ok(), (p(&["\\\\srv\\share"]), 1)],
        ),
        ("drive", "evil".into(), vec![ok(), (p(&["D:", "x"]), 1)]),
        (
            "ads",
            "evil".into(),
            vec![ok(), (p(&["file.txt:stream"]), 1)],
        ),
        (
            "ads-data",
            "evil".into(),
            vec![ok(), (p(&["file.txt::$DATA"]), 1)],
        ),
        ("nul", "evil".into(), vec![ok(), (p(&["NUL"]), 1)]),
        (
            "com1-ext",
            "evil".into(),
            vec![ok(), (p(&["dir", "COM1.log"]), 1)],
        ),
        (
            "aux-dir",
            "evil".into(),
            vec![ok(), (p(&["aux", "x.txt"]), 1)],
        ),
        ("con-name", "CON".into(), vec![(p(&["x.txt"]), 1)]),
        ("trailing-space", "evil".into(), vec![ok(), (p(&["x "]), 1)]),
        (
            "trailing-dot-dir",
            "evil".into(),
            vec![ok(), (p(&["dir.", "x"]), 1)],
        ),
        ("wildcard", "evil".into(), vec![ok(), (p(&["a*b"]), 1)]),
        ("control", "evil".into(), vec![ok(), (p(&["a\u{1}b"]), 1)]),
        (
            "long-component",
            "evil".into(),
            vec![ok(), (vec!["b".repeat(256)], 1)],
        ),
        ("long-path", "evil".into(), vec![ok(), (deep, 1)]),
    ]
}

fn assert_empty(save: &Path, label: &str) {
    let left: Vec<_> = std::fs::read_dir(save)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert!(left.is_empty(), "{label}: files created: {left:?}");
}

const REJECTED: [&str; 2] = ["storage.path_invalid", "input.invalid"];

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn malicious_torrent_file_paths_are_rejected() {
    let root = TempDir::with_prefix("lt-e10p").unwrap();
    let (data_dir, save) = (root.path().join("data"), root.path().join("out"));
    std::fs::create_dir_all(&save).unwrap();
    let e = engine(&data_dir, &save, vec![]).await;
    let mut report = vec![];
    for (label, name, files) in cases() {
        let t = torrent(&info_dict(&name, &files));
        let r = e.add(AddSource::TorrentFile(t), opts(&save, vec![])).await;
        let code = r.as_ref().map(|_| "ACCEPTED").unwrap_or_else(|e| e.code());
        report.push(format!("{label}={code}"));
        assert_empty(&save, label);
    }
    println!("E10_PATHS torrent: {}", report.join(" "));
    assert!(e.list().is_empty(), "a malicious torrent was listed");
    assert!(
        report
            .iter()
            .all(|r| REJECTED.iter().any(|c| r.ends_with(c))),
        "{report:#?}"
    );
    e.shutdown().await.unwrap();
}

/// Fake peer that serves only `info` over BEP 9 (ut_metadata) to every connection.
async fn metadata_peer(info: Vec<u8>, hash: [u8; 20]) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            tokio::spawn(serve_metadata(s, info.clone(), hash));
        }
    });
    addr
}

const OUR_UT_METADATA: u8 = 3;

fn num_after(buf: &[u8], key: &[u8]) -> Option<usize> {
    let at = buf.windows(key.len()).position(|w| w == key)? + key.len();
    let digits: Vec<u8> = buf[at..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .copied()
        .collect();
    std::str::from_utf8(&digits).ok()?.parse().ok()
}

async fn send_ext(s: &mut TcpStream, ext: u8, payload: &[u8]) -> std::io::Result<()> {
    let len = (payload.len() + 2) as u32;
    s.write_all(&[&len.to_be_bytes()[..], &[20, ext], payload].concat())
        .await
}

async fn serve_metadata(mut s: TcpStream, info: Vec<u8>, hash: [u8; 20]) -> std::io::Result<()> {
    let mut hs = [0u8; 68];
    s.read_exact(&mut hs).await?;
    let mut reserved = [0u8; 8];
    reserved[5] |= 0x10; // BEP 10 extension protocol
    let ours = [
        &[19u8][..],
        b"BitTorrent protocol",
        &reserved,
        &hash,
        b"-XX0001-e10pathspeer",
    ]
    .concat();
    s.write_all(&ours).await?;
    let hs_payload = format!(
        "d1:md11:ut_metadatai{OUR_UT_METADATA}ee13:metadata_sizei{}ee",
        info.len()
    );
    send_ext(&mut s, 0, hs_payload.as_bytes()).await?;
    let mut their_id = None;
    loop {
        let len = s.read_u32().await? as usize;
        if len == 0 {
            continue;
        }
        let mut msg = vec![0u8; len];
        s.read_exact(&mut msg).await?;
        if msg[0] != 20 || msg.len() < 2 {
            continue;
        }
        match msg[1] {
            0 => their_id = num_after(&msg, b"11:ut_metadatai").map(|n| n as u8),
            OUR_UT_METADATA => {
                let (Some(id), Some(piece)) = (their_id, num_after(&msg, b"5:piecei")) else {
                    continue;
                };
                let start = piece * 16384;
                let chunk = &info[start.min(info.len())..(start + 16384).min(info.len())];
                let head = format!(
                    "d8:msg_typei1e5:piecei{piece}e10:total_sizei{}ee",
                    info.len()
                );
                send_ext(&mut s, id, &[head.as_bytes(), chunk].concat()).await?;
            }
            _ => {}
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn malicious_magnet_metadata_paths_are_rejected() {
    let root = TempDir::with_prefix("lt-e10p").unwrap();
    let (data_dir, save) = (root.path().join("data"), root.path().join("out"));
    std::fs::create_dir_all(&save).unwrap();
    let e = engine(&data_dir, &save, vec![]).await;
    // librqbit's own parser rejects `..` and separators in metadata; these get through to §8.4.
    let wanted = [
        "drive",
        "ads",
        "nul",
        "con-name",
        "trailing-space",
        "trailing-dot-dir",
        "long-path",
    ];
    let mut report = vec![];
    for (label, name, files) in cases().into_iter().filter(|c| wanted.contains(&c.0)) {
        let info = info_dict(&name, &files);
        let hex = info_hash(&info);
        let mut hash = [0u8; 20];
        for (i, b) in hash.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
        }
        let peer = metadata_peer(info, hash).await;
        let id = e
            .add(AddSource::Magnet(hex.clone()), opts(&save, vec![peer]))
            .await
            .unwrap();
        let s = wait_for(&e, &id, WAIT, |s| {
            !matches!(s.state, TorrentState::FetchingMetadata)
        })
        .await;
        report.push(format!("{label}={:?}", s.state));
        assert_eq!(
            s.state,
            TorrentState::Error {
                code: "storage.path_invalid"
            },
            "{label}"
        );
        assert_empty(&save, label);
        e.remove(&id, true).await.unwrap();
    }
    println!("E10_PATHS magnet: {}", report.join(" "));
    e.shutdown().await.unwrap();
}
