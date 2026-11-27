//! E10 benchmark 1: LocalTorrent engine vs qBittorrent on loopback. Manual, release build:
//!
//! `LT_QB_PID=<qbittorrent pid> cargo test --release -p engine --test e10_bench_qb -- --ignored --nocapture bench_vs_qbittorrent`
//!
//! Needs the isolated qBittorrent from e10_interop.rs (WebUI 127.0.0.1:18080, no localhost auth).
//! Seeders are librqbit sessions in this process, sharing one payload folder. Our client runs in a
//! child process (this binary, `bench_lt_helper`) so its CPU time is measured apart from the
//! seeders; qBittorrent's CPU time is read before and after each run. Both through
//! `Get-Process ... TotalProcessorTime`. Wall time: from the add call to "complete" (our
//! `Seeding`, qB `progress == 1` outside checking), both hash-verified. Loopback only: no
//! latency, no loss, so this measures client overhead, not internet swarm behaviour.

mod common;

use std::{
    io::{BufRead, BufReader},
    net::{Ipv4Addr, SocketAddr},
    num::NonZeroU32,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use common::{config, data};
use engine::{
    Engine,
    api::{AddSource, TorrentState},
};
use librqbit::{
    AddTorrent, AddTorrentOptions, CreateTorrentOptions, ListenerMode, ListenerOptions, Session,
    SessionOptions, create_torrent, limits::LimitsConfig, spawn_utils::BlockingSpawner,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

const QB_API: &str = "127.0.0.1:18080";
const RUNS: usize = 5;
const CAP: u32 = 8 * 1024 * 1024;
const RUN_LIMIT: Duration = Duration::from_secs(180);
const MIB: f64 = 1024.0 * 1024.0;

fn root() -> PathBuf {
    std::env::var("LT_INTEROP_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| r"C:\ltt\interop".into())
        .join("bench")
}

// ---------- qBittorrent WebUI (same raw HTTP as e10_interop.rs) ----------

async fn http(method: &str, path: &str, ctype: Option<&str>, body: &[u8]) -> (u16, String) {
    let t_http = Instant::now();
    let mut s = TcpStream::connect(QB_API).await.expect("qBittorrent WebUI");
    let t_conn = t_http.elapsed();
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
    let t_write = t_http.elapsed();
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
    if t_http.elapsed() > Duration::from_secs(1) {
        eprintln!(
            "SLOW_HTTP {method} {path} {:.1}s conn={t_conn:?} write={t_write:?}",
            t_http.elapsed().as_secs_f32()
        );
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

/// Adds through curl.exe: with our raw client qB answered torrents/add with 409 (duplicate) for a
/// first add once we stopped waiting for its idle close; curl's multipart is reliable.
async fn qb_add_any(torrent: Option<&[u8]>, magnet: Option<&str>, save: &Path) {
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

async fn qb_add(torrent: &[u8], save: &Path) {
    qb_add_any(Some(torrent), None, save).await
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

fn cpu_secs(pid: u32) -> f64 {
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!("(Get-Process -Id {pid}).TotalProcessorTime.TotalSeconds"),
        ])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .replace(',', ".")
        .parse()
        .unwrap_or(f64::NAN)
}

// ---------- data and seeders ----------

struct Src {
    dir: PathBuf,
    torrent: Vec<u8>,
    hash: String,
    total: u64,
}

async fn make_src(name: &str, files: &[(String, usize)]) -> Src {
    let dir = root().join("src").join(name);
    let base = dir.join("payload");
    for (i, (rel, len)) in files.iter().enumerate() {
        let p = base.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, data(*len, 5000 + i as u64)).unwrap();
    }
    let created = create_torrent(
        &base,
        CreateTorrentOptions {
            piece_length: None, // librqbit's default for the size, like a typical creator
            ..Default::default()
        },
        &BlockingSpawner::new(4),
    )
    .await
    .unwrap();
    std::fs::write(dir.join("t.torrent"), created.as_bytes().unwrap()).unwrap();
    Src {
        dir,
        torrent: created.as_bytes().unwrap().to_vec(),
        hash: created.info_hash().as_string(),
        total: files.iter().map(|(_, l)| *l as u64).sum(),
    }
}

async fn seeders(src: &Src, n: usize, cap: Option<u32>) -> Vec<(Arc<Session>, SocketAddr)> {
    let mut out = vec![];
    for i in 0..n {
        let session = Session::new_with_opts(
            src.dir.join(format!("unused-{i}")),
            SessionOptions {
                dht: None,
                listen: Some(ListenerOptions {
                    mode: ListenerMode::TcpOnly,
                    listen_addr: (Ipv4Addr::LOCALHOST, 0).into(),
                    ..Default::default()
                }),
                disable_local_service_discovery: true,
                disable_trackers: true,
                ratelimits: LimitsConfig {
                    upload_bps: cap.and_then(NonZeroU32::new),
                    download_bps: None,
                },
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let h = session
            .add_torrent(
                AddTorrent::from_bytes(src.torrent.clone()),
                Some(AddTorrentOptions {
                    overwrite: true,
                    output_folder: Some(src.dir.join("payload").to_str().unwrap().to_owned()),
                    ..Default::default()
                }),
            )
            .await
            .unwrap()
            .into_handle()
            .unwrap();
        tokio::time::timeout(RUN_LIMIT, h.wait_until_completed())
            .await
            .unwrap()
            .unwrap();
        let addr = session.listen_addr().unwrap();
        out.push((session, addr));
    }
    out
}

// ---------- clients ----------

#[test]
#[ignore = "child process of bench_vs_qbittorrent"]
fn bench_lt_helper() {
    let Ok(dir) = std::env::var("BENCH_DIR") else {
        return;
    };
    let dir = PathBuf::from(dir);
    let torrent = std::fs::read(std::env::var("BENCH_TORRENT").unwrap()).unwrap();
    let peers: Vec<SocketAddr> = std::env::var("BENCH_PEERS")
        .unwrap()
        .split(',')
        .map(|p| p.parse().unwrap())
        .collect();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async move {
        let (data_dir, save) = (dir.join("data"), dir.join("out"));
        std::fs::create_dir_all(&save).unwrap();
        let e = Engine::start(config(&data_dir, &save, vec![]))
            .await
            .unwrap();
        let t0 = Instant::now();
        let id = e
            .add(AddSource::TorrentFile(torrent), common::opts(&save, peers))
            .await
            .unwrap();
        let mut last_print = Instant::now();
        loop {
            let s = common::summary(&e, &id);
            if last_print.elapsed() > Duration::from_secs(1) {
                last_print = Instant::now();
                println!(
                    "BENCH_PROGRESS {:?} {} peers={}",
                    s.state, s.progress_bytes, s.peers
                );
            }
            if s.state == TorrentState::Seeding {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        println!("BENCH_DONE {}", t0.elapsed().as_secs_f64());
        // Parent reads our CPU time, then kills us.
        std::thread::sleep(Duration::from_secs(3600));
    });
}

/// (wall seconds, client CPU seconds)
fn lt_run(src: &Src, peers: &[SocketAddr], run_dir: &Path) -> (f64, f64) {
    let _ = std::fs::remove_dir_all(run_dir); // fresh state, also after an aborted earlier run
    std::fs::create_dir_all(run_dir).unwrap();
    let tfile = run_dir.join("t.torrent");
    std::fs::write(&tfile, &src.torrent).unwrap();
    let peers = peers
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "bench_lt_helper",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("BENCH_DIR", run_dir)
        .env("BENCH_TORRENT", &tfile)
        .env("BENCH_PEERS", peers)
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(run_dir.join("child.err")).unwrap())
        .spawn()
        .unwrap();
    let out = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if l.starts_with("BENCH_PROGRESS") {
                eprintln!("{l}");
            }
            if let Some(v) = l.strip_prefix("BENCH_DONE ") {
                let _ = tx.send(v.trim().parse::<f64>().unwrap());
            }
        }
    });
    let secs = rx.recv_timeout(RUN_LIMIT);
    let cpu = cpu_secs(child.id());
    let _ = child.kill();
    let _ = child.wait();
    if secs.is_err() {
        let err = std::fs::read_to_string(run_dir.join("child.err")).unwrap_or_default();
        panic!(
            "our client did not finish; child stderr tail: {}",
            &err[err.len().saturating_sub(3000)..]
        );
    }
    let secs = secs.unwrap();
    (secs, cpu)
}

async fn qb_run(src: &Src, peers: &[SocketAddr], run_dir: &Path, qb_pid: u32) -> (f64, f64) {
    let _ = std::fs::remove_dir_all(run_dir); // fresh state, also after an aborted earlier run
    std::fs::create_dir_all(run_dir).unwrap();
    let peers = peers
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join("|");
    let cpu0 = cpu_secs(qb_pid);
    let t0 = Instant::now();
    qb_add(&src.torrent, run_dir).await;
    let mut last_add: Option<Instant> = None;
    let secs = loop {
        let i = qb_info(&src.hash).await;
        // Re-send the peers every 2 s until data flows: qB may drop them while it is still
        // checking or loading the torrent (seen once with the 2 000-file torrent).
        if i["completed"].as_u64().unwrap_or(0) == 0
            && last_add.is_none_or(|t| t.elapsed() > Duration::from_secs(2))
        {
            form(
                "/api/v2/torrents/addPeers",
                &[("hashes", &src.hash), ("peers", &peers)],
            )
            .await;
            last_add = Some(Instant::now());
        }
        if i["progress"].as_f64() == Some(1.0)
            && !i["state"].as_str().unwrap_or("").contains("checking")
        {
            break t0.elapsed().as_secs_f64();
        }
        assert!(t0.elapsed() < RUN_LIMIT, "qB did not finish: {i}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    let cpu = cpu_secs(qb_pid) - cpu0;
    form(
        "/api/v2/torrents/delete",
        &[("hashes", &src.hash), ("deleteFiles", "true")],
    )
    .await;
    while !qb_info(&src.hash).await.is_null() {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // qB removes asynchronously; re-adding the same info-hash at once can hit a stale entry (409).
    tokio::time::sleep(Duration::from_secs(3)).await;
    (secs, cpu)
}

fn stats(v: &[f64]) -> (f64, f64, f64, f64) {
    let n = v.len() as f64;
    let mean = v.iter().sum::<f64>() / n;
    let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
    let min = v.iter().copied().fold(f64::INFINITY, f64::min);
    let max = v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    (mean, sd, min, max)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "manual benchmark: needs the local qBittorrent, release build"]
async fn bench_vs_qbittorrent() {
    let qb_pid: u32 = std::env::var("LT_QB_PID")
        .expect("LT_QB_PID")
        .parse()
        .unwrap();
    let (_, ver) = http("GET", "/api/v2/app/version", None, b"").await;
    // All local seeders share 127.0.0.1; libtorrent by default allows one connection per IP, so
    // qB would use 1 of the 4 seeders. Loopback-only adjustment (BENCH_QB_ONE_PER_IP=1 keeps it).
    let multi = std::env::var("BENCH_QB_ONE_PER_IP").is_err();
    let json = format!("{{\"enable_multi_connections_from_same_ip\":{multi}}}");
    form("/api/v2/app/setPreferences", &[("json", &json)]).await;
    let (_, prefs) = http("GET", "/api/v2/app/preferences", None, b"").await;
    let prefs: serde_json::Value = serde_json::from_str(&prefs).unwrap();
    let keys = [
        "max_connec",
        "max_connec_per_torrent",
        "max_uploads",
        "max_uploads_per_torrent",
        "queueing_enabled",
        "max_active_downloads",
        "bittorrent_protocol",
        "encryption",
        "dl_limit",
        "up_limit",
        "async_io_threads",
        "hashing_threads",
        "disk_cache",
        "disk_io_type",
        "preallocate_all",
        "enable_multi_connections_from_same_ip",
    ];
    let shown: Vec<String> = keys.iter().map(|k| format!("{k}={}", prefs[k])).collect();
    println!("BENCH qBittorrent {ver}; {}", shown.join(" "));

    // 1 byte short of 512 MiB: librqbit create_torrent appends an extra empty-piece hash when the
    // size is an exact multiple of the piece length (create_torrent_file.rs ~158), which
    // libtorrent rightly rejects.
    let files_512 = vec![("big.bin".to_string(), 512 * 1024 * 1024 - 1)];
    let files_many: Vec<(String, usize)> = (0..2000)
        .map(|i| {
            (
                format!("d{:02}/f{i:04}.bin", i / 100),
                52_429 + (i * 7919) % 104_858,
            )
        })
        .collect();
    let mut table = vec![];
    for (dname, files) in [("512MiB", files_512), ("2000files", files_many)] {
        // BENCH_DATA=2000files runs one data set only.
        if std::env::var("BENCH_DATA").is_ok_and(|d| d != dname) {
            continue;
        }
        let src = make_src(dname, &files).await;
        if std::env::var("BENCH_MAKE_ONLY").is_ok() {
            continue;
        }
        println!("BENCH data {dname}: {} B, {} files", src.total, files.len());
        for (scen, n, cap) in [
            ("S1-uncapped-1seed", 1, None),
            ("S2-4seeds-8MiBps", 4, Some(CAP)),
        ] {
            let seeds = seeders(&src, n, cap).await;
            let peers: Vec<SocketAddr> = seeds.iter().map(|s| s.1).collect();
            let (mut lt, mut qb) = (vec![], vec![]);
            for run in 0..RUNS {
                let d = root().join("runs").join(format!("{dname}-{scen}-{run}"));
                // Alternate the order: LT first on even runs, qB first on odd runs.
                let order = if run % 2 == 0 {
                    ["lt", "qb"]
                } else {
                    ["qb", "lt"]
                };
                for c in order {
                    let r = if c == "lt" {
                        lt_run(&src, &peers, &d.join("lt"))
                    } else {
                        qb_run(&src, &peers, &d.join("qb"), qb_pid).await
                    };
                    println!(
                        "BENCH run {dname} {scen} #{run} {c}: {:.2}s {:.1} MiB/s cpu {:.2}s",
                        r.0,
                        src.total as f64 / MIB / r.0,
                        r.1
                    );
                    if c == "lt" {
                        lt.push(r)
                    } else {
                        qb.push(r)
                    }
                    let _ = std::fs::remove_dir_all(d.join(c));
                }
            }
            for (c, rs) in [("LocalTorrent", &lt), ("qBittorrent", &qb)] {
                let secs: Vec<f64> = rs.iter().map(|r| r.0).collect();
                let mibs: Vec<f64> = secs.iter().map(|s| src.total as f64 / MIB / s).collect();
                let cpu: Vec<f64> = rs.iter().map(|r| r.1).collect();
                let (sm, ss, smin, smax) = stats(&secs);
                let (mm, ms, _, _) = stats(&mibs);
                let (cm, cs, _, _) = stats(&cpu);
                let line = format!(
                    "| {dname} | {scen} | {c} | {sm:.2} ± {ss:.2} | {smin:.2} / {smax:.2} | {mm:.1} ± {ms:.1} | {cm:.2} ± {cs:.2} |"
                );
                println!("BENCH {line}");
                table.push(line);
            }
            for (s, _) in seeds {
                s.stop().await;
            }
        }
    }
    println!(
        "BENCH table (n={RUNS} per cell)\n| data | scenario | client | wall s mean ± sd | min / max s | MiB/s mean ± sd | CPU s mean ± sd |\n|---|---|---|---|---|---|---|\n{}",
        table.join("\n")
    );
    if std::env::var("BENCH_MAKE_ONLY").is_err() {
        let _ = std::fs::remove_dir_all(root());
    }
}

/// Diagnostic: timeline of qBittorrent connecting to one local librqbit seeder (why the first
/// bytes take ~20 s). Prints qB's torrent state and its peer list every 500 ms.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "manual diagnostic, needs the local qBittorrent"]
async fn probe_qb_connect_delay() {
    let files = vec![("p.bin".to_string(), 64 * 1024 * 1024 + 5)];
    let src = make_src("probe", &files).await;
    let seeds = seeders(&src, 1, None).await;
    let peer = seeds[0].1.to_string();
    let save = root().join("runs").join("probe-qb");
    let _ = std::fs::remove_dir_all(&save);
    std::fs::create_dir_all(&save).unwrap();
    let t0 = Instant::now();
    qb_add(&src.torrent, &save).await;
    let mut added = false;
    while t0.elapsed() < Duration::from_secs(40) {
        if !added {
            let (st, _) = form(
                "/api/v2/torrents/addPeers",
                &[("hashes", &src.hash), ("peers", &peer)],
            )
            .await;
            added = st == 200;
            if added {
                println!("PROBE {:.2}s addPeers ok", t0.elapsed().as_secs_f32());
            }
        }
        let i = qb_info(&src.hash).await;
        let (_, p) = http(
            "GET",
            &format!("/api/v2/sync/torrentPeers?hash={}&rid=0", src.hash),
            None,
            b"",
        )
        .await;
        let peers: serde_json::Value = serde_json::from_str(&p).unwrap_or_default();
        let brief: Vec<String> = peers["peers"]
            .as_object()
            .map(|m| {
                m.iter()
                    .map(|(k, v)| {
                        format!(
                            "{k} conn={} flags={} prog={} client={}",
                            v["connection"], v["flags"], v["progress"], v["client"]
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        println!(
            "PROBE {:.2}s state={} progress={} seeds={} peers={brief:?}",
            t0.elapsed().as_secs_f32(),
            i["state"],
            i["progress"],
            i["num_seeds"]
        );
        if i["progress"].as_f64() == Some(1.0) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    form(
        "/api/v2/torrents/delete",
        &[("hashes", &src.hash), ("deleteFiles", "true")],
    )
    .await;
    for (s, _) in seeds {
        s.stop().await;
    }
}
