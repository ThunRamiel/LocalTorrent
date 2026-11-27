//! E10 interop with a real qBittorrent, on loopback only. Manual: needs a qBittorrent started
//! with its own profile, WebUI on 127.0.0.1:18080 without localhost auth, peer port 16881,
//! DHT/LSD/PeX/UPnP off (see docs/reports/E10-plan.md, "Interop").
//!
//! `cargo test -p engine --test e10_interop -- --ignored --nocapture interop_qbittorrent`
//!
//! Runs per mode (qBittorrent TCP-only, uTP-only, TCP with encryption required):
//! A qB seeds, we download (.torrent + direct peer); B we seed, qB downloads (.torrent + addPeers);
//! C qB seeds, we download a magnet found through the local tracker; D we seed, qB downloads a
//! magnet through the tracker. Then K: we download from qB, are killed at 50 %, restart, finish.
//! Every run compares SHA-256 of every file on the receiving side with the original.

mod common;

use std::{
    collections::{BTreeSet, HashMap},
    io::{BufRead, BufReader},
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

use common::*;
use engine::{
    Engine,
    api::{AddOptions, AddSource, TorrentId, TorrentState},
};
use librqbit::{CreateTorrentOptions, create_torrent, spawn_utils::BlockingSpawner};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

const QB_API: &str = "127.0.0.1:18080";
const QB_PEER: &str = "127.0.0.1:16881";
const OUR_PORT: u16 = 16900;
const TRACKER_PORT: u16 = 16969;
const PIECE: u32 = 256 * 1024;
const SIZES: [usize; 3] = [64 * 1024 * 1024, 1024 * 1024 + 3, 17];

fn root() -> PathBuf {
    std::env::var("LT_INTEROP_DIR")
        .unwrap_or_else(|_| r"C:\ltt\interop".into())
        .into()
}

fn qb_peer() -> SocketAddr {
    QB_PEER.parse().unwrap()
}

fn tracker_url() -> String {
    format!("http://127.0.0.1:{TRACKER_PORT}/announce")
}

// ---------- qBittorrent WebUI API (raw HTTP/1.1, no client dependency) ----------

async fn http(method: &str, path: &str, ctype: Option<&str>, body: &[u8]) -> (u16, String) {
    let mut s = TcpStream::connect(QB_API).await.expect("qBittorrent WebUI");
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {QB_API}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    if let Some(c) = ctype {
        req += &format!("Content-Type: {c}\r\n");
    }
    req += "\r\n";
    let mut all = req.into_bytes();
    all.extend_from_slice(body);
    s.write_all(&all).await.unwrap();
    // Read by Content-Length: qB keeps the socket open despite `Connection: close`, so
    // read_to_end would wait for its idle timeout (~16 s per call).
    let mut out = vec![];
    let mut buf = [0u8; 65536];
    loop {
        let n = s.read(&mut buf).await.unwrap();
        out.extend_from_slice(&buf[..n]);
        if n == 0 {
            break;
        }
        if let Some(h) = out.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&out[..h]).to_ascii_lowercase();
            let len = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok());
            if len.is_some_and(|len| out.len() >= h + 4 + len) {
                break;
            }
        }
    }
    let text = String::from_utf8_lossy(&out).into_owned();
    let status = text.get(9..12).and_then(|s| s.parse().ok()).unwrap_or(0);
    let body = text.split_once("\r\n\r\n").map_or("", |x| x.1).to_owned();
    if std::env::var("LT_HTTP_TRACE").is_ok() {
        eprintln!("HTTP {method} {path} -> {status} ({} B)", body.len());
    }
    (status, body)
}

async fn form(path: &str, pairs: &[(&str, &str)]) -> (u16, String) {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish();
    http(
        "POST",
        path,
        Some("application/x-www-form-urlencoded"),
        body.as_bytes(),
    )
    .await
}

async fn qb_prefs(json: serde_json::Value) {
    let (st, b) = form("/api/v2/app/setPreferences", &[("json", &json.to_string())]).await;
    assert_eq!(st, 200, "setPreferences: {b}");
}

/// Adds through curl.exe: with our raw client qB answered torrents/add with 409 (duplicate) for a
/// first add once we stopped waiting for its idle close; curl's multipart is reliable.
async fn qb_add(torrent: Option<&[u8]>, magnet: Option<&str>, save: &Path) {
    let mut args = vec![
        "-s".to_string(),
        "-w".into(),
        "\n%{http_code}".into(),
        "-F".into(),
        format!("savepath={}", save.display()),
        "-F".into(),
        "paused=false".into(),
        "-F".into(),
        "stopped=false".into(),
        "-F".into(),
        "autoTMM=false".into(),
    ];
    let tfile = save.join("..").join(format!(
        "add-{}.torrent",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    if let Some(m) = magnet {
        args.extend(["--form-string".into(), format!("urls={m}")]);
    }
    if let Some(t) = torrent {
        std::fs::create_dir_all(tfile.parent().unwrap()).unwrap();
        std::fs::write(&tfile, t).unwrap();
        args.extend(["-F".into(), format!("torrents=@{}", tfile.display())]);
    }
    args.push(format!("http://{QB_API}/api/v2/torrents/add"));
    let out = std::process::Command::new("curl.exe")
        .args(&args)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&tfile);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let (b, st) = text.rsplit_once('\n').unwrap_or(("", &text));
    // qB 5.3.1 sometimes answers 409 (duplicate) to the first add of a torrent right after a
    // setPreferences or delete, while it does add it (its log: "Added new torrent", then
    // "duplicate"). Accept 409; callers wait for the torrent to show up.
    if st.trim() == "409" {
        eprintln!("qB torrents/add answered 409 (accepted, see comment)");
    } else {
        assert!(
            st.trim() == "200" && !b.contains("Fails"),
            "torrents/add: {st} {b}"
        );
    }
}

async fn qb_info(hash: &str) -> serde_json::Value {
    let (_, b) = http(
        "GET",
        &format!("/api/v2/torrents/info?hashes={hash}"),
        None,
        b"",
    )
    .await;
    serde_json::from_str::<serde_json::Value>(&b)
        .ok()
        .and_then(|v| v.get(0).cloned())
        .unwrap_or(serde_json::Value::Null)
}

fn qb_done(i: &serde_json::Value) -> bool {
    i["progress"].as_f64() == Some(1.0) && !i["state"].as_str().unwrap_or("").contains("checking")
}

async fn qb_wait_done(hash: &str, within: Duration) -> Result<serde_json::Value, String> {
    let t = Instant::now();
    loop {
        let i = qb_info(hash).await;
        if qb_done(&i) {
            return Ok(i);
        }
        if t.elapsed() > within {
            return Err(format!(
                "qB not done: state={} progress={} seeds={} peers={}",
                i["state"], i["progress"], i["num_seeds"], i["num_leechs"]
            ));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

// ---------- minimal HTTP tracker (compact peers, loopback) ----------

type Swarm = Arc<Mutex<HashMap<Vec<u8>, BTreeSet<SocketAddr>>>>;

fn pct_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'?'));
            i += 3;
        } else {
            out.push(if b[i] == b'+' { b' ' } else { b[i] });
            i += 1;
        }
    }
    out
}

async fn tracker() -> Swarm {
    let swarm: Swarm = Arc::default();
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, TRACKER_PORT))
        .await
        .unwrap();
    let sw = swarm.clone();
    tokio::spawn(async move {
        while let Ok((mut s, from)) = l.accept().await {
            let sw = sw.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let mut n = 0;
                while !buf[..n].windows(4).any(|w| w == b"\r\n\r\n") && n < buf.len() {
                    match s.read(&mut buf[n..]).await {
                        Ok(0) | Err(_) => return,
                        Ok(k) => n += k,
                    }
                }
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let target = head.split(' ').nth(1).unwrap_or("");
                let query = target.split_once('?').map_or("", |x| x.1);
                let (mut ih, mut port, mut stopped) = (vec![], 0u16, false);
                for kv in query.split('&') {
                    let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
                    match k {
                        "info_hash" => ih = pct_decode(v),
                        "port" => port = v.parse().unwrap_or(0),
                        "event" => stopped = v == "stopped",
                        _ => {}
                    }
                }
                // librqbit announces port 4240 when it listens on loopback (listen.rs ~149:
                // no announce port for loopback); map it to our real port so qB can connect.
                let port = if port == 4240 { OUR_PORT } else { port };
                let me = SocketAddr::new(from.ip(), port);
                let mut peers = vec![];
                {
                    let mut g = sw.lock().unwrap();
                    let set = g.entry(ih).or_default();
                    if stopped {
                        set.remove(&me);
                    } else {
                        set.insert(me);
                    }
                    for p in set.iter().filter(|p| **p != me) {
                        if let SocketAddr::V4(v4) = p {
                            peers.extend_from_slice(&v4.ip().octets());
                            peers.extend_from_slice(&v4.port().to_be_bytes());
                        }
                    }
                }
                let mut body = format!("d8:intervali10e5:peers{}:", peers.len()).into_bytes();
                body.extend_from_slice(&peers);
                body.push(b'e');
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(&[resp.as_bytes(), &body].concat()).await;
            });
        }
    });
    swarm
}

async fn tracker_has(sw: &Swarm, hash_hex: &str, port: u16, within: Duration) -> bool {
    let ih: Vec<u8> = (0..20)
        .map(|i| u8::from_str_radix(&hash_hex[i * 2..i * 2 + 2], 16).unwrap())
        .collect();
    let t = Instant::now();
    while t.elapsed() < within {
        if sw
            .lock()
            .unwrap()
            .get(&ih)
            .is_some_and(|s| s.iter().any(|p| p.port() == port))
        {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    false
}

// ---------- payload, hashes ----------

struct Payload {
    torrent: Vec<u8>,
    hash: String,
    /// (relative path, sha256 hex)
    files: Vec<(String, String)>,
}

fn sha256(p: &Path) -> Option<String> {
    let b = std::fs::read(p).ok()?;
    Some(
        Sha256::digest(&b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect(),
    )
}

/// Writes `dir/payload/...` and creates its torrent (with the local tracker when asked).
async fn payload(dir: &Path, seed: u64, with_tracker: bool) -> Payload {
    let base = dir.join("payload");
    let names = ["big.bin", "sub/mid.bin", "tiny.txt"];
    let mut files = vec![];
    for (i, (n, len)) in names.iter().zip(SIZES).enumerate() {
        let p = base.join(n);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, data(len, seed * 10 + i as u64)).unwrap();
        files.push((n.to_string(), sha256(&p).unwrap()));
    }
    let created = create_torrent(
        &base,
        CreateTorrentOptions {
            piece_length: Some(PIECE),
            trackers: if with_tracker {
                vec![tracker_url()]
            } else {
                vec![]
            },
            ..Default::default()
        },
        &BlockingSpawner::new(1),
    )
    .await
    .unwrap();
    Payload {
        torrent: created.as_bytes().unwrap().to_vec(),
        hash: created.info_hash().as_string(),
        files,
    }
}

/// "ok" when every file under `dir/payload` has the expected SHA-256, else the mismatches.
fn check_sha(dir: &Path, p: &Payload) -> Result<(), String> {
    let bad: Vec<_> = p
        .files
        .iter()
        .filter(|(n, h)| sha256(&dir.join("payload").join(n)).as_deref() != Some(h))
        .map(|(n, _)| n.clone())
        .collect();
    if bad.is_empty() {
        Ok(())
    } else {
        Err(format!("SHA-256 mismatch: {bad:?}"))
    }
}

fn magnet(hash: &str) -> String {
    let tr: String = url::form_urlencoded::byte_serialize(tracker_url().as_bytes()).collect();
    format!("magnet:?xt=urn:btih:{hash}&tr={tr}")
}

// ---------- our side ----------

async fn our_engine(data: &Path, save: &Path, port: u16, peers: Vec<SocketAddr>) -> Arc<Engine> {
    let mut cfg = config(data, save, peers);
    cfg.settings.listen_port = port;
    // LT_INTEROP_OUR_ENC=disabled|prefer|require overrides our MSE policy (default: engine default).
    if let Ok(v) = std::env::var("LT_INTEROP_OUR_ENC") {
        cfg.settings.network.encryption =
            serde_json::from_value(serde_json::json!(v)).expect("LT_INTEROP_OUR_ENC");
    }
    println!(
        "E10_INTEROP our encryption: {:?}",
        cfg.settings.network.encryption
    );
    Engine::start(cfg).await.unwrap()
}

/// Waits for `done`, sampling our peers' connection kinds. Never panics.
async fn our_wait(
    e: &Engine,
    id: &TorrentId,
    within: Duration,
    kinds: &mut BTreeSet<String>,
    done: impl Fn(&TorrentState) -> bool,
) -> Result<(), String> {
    let t = Instant::now();
    loop {
        for p in e.peers(id).unwrap_or_default() {
            kinds.insert(p.connection.unwrap_or_default());
        }
        let s = summary(e, id);
        if done(&s.state) {
            return Ok(());
        }
        if matches!(s.state, TorrentState::Error { .. }) || t.elapsed() > within {
            return Err(format!(
                "ours: state={:?} progress={}/{} peers={}",
                s.state, s.progress_bytes, s.total_bytes, s.peers
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

// ---------- runs ----------

/// A/C: qBittorrent seeds, we download (`magnet_via_tracker` = C).
async fn qb_seeds(
    e: &Engine,
    sw: &Swarm,
    tag: &str,
    seed: u64,
    via_tracker: bool,
    within: Duration,
) -> String {
    let (qdir, ldir) = (root().join("qb").join(tag), root().join("lt").join(tag));
    std::fs::create_dir_all(&ldir).unwrap();
    let p = payload(&qdir, seed, via_tracker).await;
    qb_add(Some(&p.torrent), None, &qdir).await;
    // qB 5.3.1 skips the initial data check for the first add right after a protocol change
    // in setPreferences (the 409 case): it sits in stalledDL at 0 %. A recheck finds the data.
    let mut ready = qb_wait_done(&p.hash, Duration::from_secs(30)).await;
    if ready.is_err() {
        form("/api/v2/torrents/recheck", &[("hashes", &p.hash)]).await;
        ready = qb_wait_done(&p.hash, Duration::from_secs(60)).await;
    }
    if let Err(err) = ready {
        return format!("FAIL (qB seed setup) {err}");
    }
    let t = Instant::now();
    let (src, peers) = if via_tracker {
        if !tracker_has(sw, &p.hash, 16881, Duration::from_secs(30)).await {
            return "FAIL qB never announced to the local tracker".into();
        }
        (AddSource::Magnet(magnet(&p.hash)), vec![])
    } else {
        (AddSource::TorrentFile(p.torrent.clone()), vec![qb_peer()])
    };
    let id = e.add(src, opts(&ldir, peers)).await.unwrap();
    let mut kinds = BTreeSet::new();
    let r = our_wait(e, &id, within, &mut kinds, |s| *s == TorrentState::Seeding).await;
    let secs = t.elapsed().as_secs_f32();
    let hf = e.details(&id).map(|d| d.hash_failed_pieces).unwrap_or(0);
    let qi = qb_info(&p.hash).await;
    e.remove(&id, false).await.unwrap();
    let verdict = r.and_then(|_| check_sha(&ldir, &p));
    format!(
        "{} {secs:.1}s our_conn={kinds:?} hash_failed={hf} qb_state={}{}",
        if verdict.is_ok() {
            "PASS sha256=ok"
        } else {
            "FAIL"
        },
        qi["state"],
        verdict.err().map(|e| format!(" | {e}")).unwrap_or_default()
    )
}

/// B/D: we seed, qBittorrent downloads (`via_tracker` = D, a magnet).
async fn we_seed(
    e: &Engine,
    sw: &Swarm,
    tag: &str,
    seed: u64,
    via_tracker: bool,
    within: Duration,
) -> String {
    let (qdir, ldir) = (root().join("qb").join(tag), root().join("lt").join(tag));
    std::fs::create_dir_all(&qdir).unwrap();
    let p = payload(&ldir, seed, via_tracker).await;
    let o = AddOptions {
        use_existing_files: true,
        ..opts(&ldir, vec![])
    };
    let id = e
        .add(AddSource::TorrentFile(p.torrent.clone()), o)
        .await
        .unwrap();
    let mut kinds = BTreeSet::new();
    if let Err(err) = our_wait(e, &id, Duration::from_secs(60), &mut kinds, |s| {
        *s == TorrentState::Seeding
    })
    .await
    {
        return format!("FAIL (our seed setup) {err}");
    }
    let t = Instant::now();
    if via_tracker {
        if !tracker_has(sw, &p.hash, OUR_PORT, Duration::from_secs(30)).await {
            e.remove(&id, false).await.unwrap();
            return "FAIL we never announced to the local tracker".into();
        }
        qb_add(None, Some(&magnet(&p.hash)), &qdir).await;
    } else {
        qb_add(Some(&p.torrent), None, &qdir).await;
        let peer = format!("127.0.0.1:{OUR_PORT}");
        for _ in 0..20 {
            let (st, _) = form(
                "/api/v2/torrents/addPeers",
                &[("hashes", &p.hash), ("peers", &peer)],
            )
            .await;
            if st == 200 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
    let mut max_peers = 0;
    let (mut first_seed, mut first_byte) = (None, None);
    let r = loop {
        let ps = e.peers(&id).unwrap_or_default();
        max_peers = max_peers.max(ps.len()).max(summary(e, &id).peers as usize);
        for pi in ps {
            kinds.insert(pi.connection.unwrap_or_default());
        }
        let i = qb_info(&p.hash).await;
        if first_seed.is_none() && i["num_seeds"].as_u64().unwrap_or(0) > 0 {
            first_seed = Some(t.elapsed().as_secs_f32());
        }
        if first_byte.is_none() && i["progress"].as_f64().unwrap_or(0.0) > 0.0 {
            first_byte = Some(t.elapsed().as_secs_f32());
        }
        if qb_done(&i) {
            break Ok(());
        }
        if t.elapsed() > within {
            break Err(format!(
                "qB: state={} progress={} seeds={} | our peers={}",
                i["state"],
                i["progress"],
                i["num_seeds"],
                summary(e, &id).peers
            ));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    let secs = t.elapsed().as_secs_f32();
    let up = e.details(&id).map(|d| d.uploaded_bytes).unwrap_or(0);
    e.remove(&id, false).await.unwrap();
    let verdict = r.and_then(|_| check_sha(&qdir, &p));
    format!(
        "{} {secs:.1}s our_conn={kinds:?} max_peers_seen={max_peers} our_uploaded={up}B qb_first_seed_s={first_seed:?} qb_first_byte_s={first_byte:?}{}",
        if verdict.is_ok() {
            "PASS sha256=ok"
        } else {
            "FAIL"
        },
        verdict.err().map(|e| format!(" | {e}")).unwrap_or_default()
    )
}

#[test]
#[ignore = "child process of interop_qbittorrent (kill run)"]
fn interop_kill_helper() {
    let Ok(data) = std::env::var("LT_IK_DATA") else {
        return;
    };
    let save = PathBuf::from(std::env::var("LT_IK_SAVE").unwrap());
    let torrent = std::fs::read(std::env::var("LT_IK_TORRENT").unwrap()).unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async move {
        let e = our_engine(Path::new(&data), &save, 0, vec![qb_peer()]).await;
        if e.list().is_empty() {
            e.add(
                AddSource::TorrentFile(torrent),
                opts(&save, vec![qb_peer()]),
            )
            .await
            .unwrap();
        }
        loop {
            let t = &e.list()[0];
            if matches!(t.state, TorrentState::Downloading | TorrentState::Seeding) {
                println!("LT_PROGRESS {}", t.progress_bytes);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
}

/// K: qB seeds (throttled), our child process is killed at 50 %, the restart finishes.
async fn kill_run(seed: u64) -> String {
    let tag = "tcp-K";
    let (qdir, ldir) = (root().join("qb").join(tag), root().join("lt").join(tag));
    let data_dir = root().join("lt").join("kill-data");
    std::fs::create_dir_all(&ldir).unwrap();
    let p = payload(&qdir, seed, false).await;
    qb_add(Some(&p.torrent), None, &qdir).await;
    if let Err(err) = qb_wait_done(&p.hash, Duration::from_secs(60)).await {
        return format!("FAIL (qB seed setup) {err}");
    }
    form(
        "/api/v2/torrents/setUploadLimit",
        &[("hashes", &p.hash), ("limit", "8388608")],
    )
    .await;
    let tfile = root().join("lt").join("kill.torrent");
    std::fs::write(&tfile, &p.torrent).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "interop_kill_helper",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("LT_IK_DATA", &data_dir)
        .env("LT_IK_SAVE", &ldir)
        .env("LT_IK_TORRENT", &tfile)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let out = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(v) = l.strip_prefix("LT_PROGRESS ") {
                let _ = tx.send(v.trim().parse::<u64>().unwrap());
            }
        }
    });
    let total: u64 = SIZES.iter().map(|s| *s as u64).sum();
    let (t, mut last) = (Instant::now(), 0);
    while last < total / 2 {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(v) => last = v,
            Err(_) if t.elapsed() > Duration::from_secs(120) => {
                let _ = child.kill();
                let _ = child.wait();
                return format!("FAIL child stuck at {last} B");
            }
            Err(_) => {}
        }
    }
    child.kill().unwrap();
    child.wait().unwrap();
    form(
        "/api/v2/torrents/setUploadLimit",
        &[("hashes", &p.hash), ("limit", "0")],
    )
    .await;
    let e = our_engine(&data_dir, &ldir, 0, vec![qb_peer()]).await;
    let id = e.list()[0].id.clone();
    let mut kinds = BTreeSet::new();
    let resumed = wait_for(&e, &id, WAIT, |s| {
        !matches!(s.state, TorrentState::Checking { .. })
    })
    .await;
    let r = our_wait(&e, &id, Duration::from_secs(120), &mut kinds, |s| {
        *s == TorrentState::Seeding
    })
    .await;
    let hf = e.details(&id).map(|d| d.hash_failed_pieces).unwrap_or(0);
    e.shutdown().await.unwrap();
    let verdict = r.and_then(|_| check_sha(&ldir, &p));
    format!(
        "{} killed_at={last}B resumed_at={}B our_conn={kinds:?} hash_failed={hf}{}",
        if verdict.is_ok() {
            "PASS sha256=ok"
        } else {
            "FAIL"
        },
        resumed.progress_bytes,
        verdict.err().map(|e| format!(" | {e}")).unwrap_or_default()
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "manual: needs a local qBittorrent, see the module docs"]
async fn interop_qbittorrent() {
    let (st, ver) = http("GET", "/api/v2/app/version", None, b"").await;
    assert_eq!(st, 200, "qBittorrent WebUI not reachable");
    println!("E10_INTEROP qBittorrent {ver}");
    qb_prefs(serde_json::json!({
        "dht": false, "pex": false, "lsd": false, "upnp": false,
        "listen_port": 16881, "random_port": false,
        "queueing_enabled": false, "limit_lan_peers": true, "limit_utp_rate": true,
        "add_trackers_enabled": false, "anonymous_mode": false,
        "up_limit": 0, "dl_limit": 0,
    }))
    .await;
    let sw = tracker().await;
    let (data, dl) = (
        root().join("lt").join("data"),
        root().join("lt").join("default"),
    );
    std::fs::create_dir_all(&dl).unwrap();
    let e = our_engine(&data, &dl, OUR_PORT, vec![]).await;
    let mut lines = vec![];
    // (label, qB bittorrent_protocol: 1 = TCP, 2 = uTP; encryption: 0 = prefer, 1 = require, 2 = off)
    for (mi, (mode, proto, enc)) in [("tcp", 1, 0), ("utp", 2, 0), ("enc", 1, 1), ("plain", 1, 2)]
        .into_iter()
        .enumerate()
    {
        // LT_INTEROP_MODES=tcp,utp limits the matrix (and LT_INTEROP_SKIP_K=1 skips the kill run).
        if std::env::var("LT_INTEROP_MODES").is_ok_and(|m| !m.split(',').any(|x| x == mode)) {
            continue;
        }
        qb_prefs(serde_json::json!({"bittorrent_protocol": proto, "encryption": enc})).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        let within = Duration::from_secs(if mode == "enc" { 60 } else { 120 });
        let s = 100 + mi as u64 * 10;
        for (run, line) in [
            (
                "A qb->us .torrent",
                Box::pin(qb_seeds(&e, &sw, &format!("{mode}-A"), s, false, within)).await,
            ),
            (
                "B us->qb .torrent",
                we_seed(&e, &sw, &format!("{mode}-B"), s + 1, false, within).await,
            ),
            (
                "C qb->us magnet+tracker",
                Box::pin(qb_seeds(&e, &sw, &format!("{mode}-C"), s + 2, true, within)).await,
            ),
            (
                "D us->qb magnet+tracker",
                we_seed(&e, &sw, &format!("{mode}-D"), s + 3, true, within).await,
            ),
        ] {
            let l = format!("{mode} {run}: {line}");
            println!("E10_INTEROP {l}");
            lines.push(l);
        }
    }
    e.shutdown().await.unwrap();
    qb_prefs(serde_json::json!({"bittorrent_protocol": 1, "encryption": 0})).await;
    if std::env::var("LT_INTEROP_SKIP_K").is_err() {
        let l = format!("tcp K kill@50%+restart: {}", kill_run(200).await);
        println!("E10_INTEROP {l}");
        lines.push(l);
    }
    println!("E10_INTEROP summary:\n{}", lines.join("\n"));
    let failed: Vec<_> = lines.iter().filter(|l| !l.contains("PASS")).collect();
    assert!(failed.is_empty(), "failed runs: {failed:#?}");
}
