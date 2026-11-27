//! P2P-blocked detection (contracts.md §12.1): `network.p2p_blocked` when no tracker, DHT node or
//! peer answers while a torrent is active. Loopback only, DHT off, threshold shortened.

mod common;

use std::{
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use common::*;
use engine::{
    Engine,
    api::{AddSource, BindResolver, EventKind, TorrentState},
};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

type Notices = Arc<Mutex<Vec<(&'static str, Vec<(String, String)>, Instant)>>>;

fn dirs() -> (TempDir, PathBuf, PathBuf) {
    let root = TempDir::with_prefix("lt-p2p").unwrap();
    let (data, save) = (root.path().join("data"), root.path().join("out"));
    std::fs::create_dir_all(&save).unwrap();
    (root, data, save)
}

async fn start(data: &Path, save: &Path, after: Duration) -> Arc<Engine> {
    let mut cfg = config(data, save, vec![]);
    cfg.p2p_blocked_after = after;
    Engine::start(cfg).await.unwrap()
}

/// Collects `network.p2p_*` notices with their params and arrival time.
fn notices(e: &Engine) -> Notices {
    let out: Notices = Arc::default();
    let mut rx = e.subscribe();
    let o = out.clone();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    if let EventKind::Notice { code, params, .. } = ev.kind
                        && code.starts_with("network.p2p")
                    {
                        let p = params.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
                        o.lock().unwrap().push((code, p, Instant::now()));
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => return,
            }
        }
    });
    out
}

fn codes(n: &Notices) -> Vec<&'static str> {
    n.lock().unwrap().iter().map(|x| x.0).collect()
}

async fn wait_blocked(n: &Notices, within: Duration) {
    let start = Instant::now();
    while !codes(n).contains(&"network.p2p_blocked") {
        assert!(start.elapsed() < within, "no p2p_blocked: {:?}", codes(n));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A magnet whose trackers refuse: nothing listens on port 1 (HTTP connect refused, UDP gets
/// an ICMP port-unreachable or nothing).
fn dead_magnet(hash: &str, extra_tr: &str) -> AddSource {
    AddSource::Magnet(format!(
        "magnet:?xt=urn:btih:{hash}&tr=http%3A%2F%2F127.0.0.1%3A1%2Fannounce&tr=udp%3A%2F%2F127.0.0.1%3A1{extra_tr}"
    ))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fires_once_when_no_tracker_dht_or_peer_answers() {
    let (_root, data, save) = dirs();
    let e = start(&data, &save, Duration::from_secs(2)).await;
    let n = notices(&e);
    let added = Instant::now();
    let id = e
        .add(dead_magnet(&"ab".repeat(20), ""), opts(&save, vec![]))
        .await
        .unwrap();
    assert_eq!(e.network_status().p2p_reachable, None);
    wait_blocked(&n, Duration::from_secs(10)).await;
    let (_, params, at) = n.lock().unwrap()[0].clone();
    assert!(at - added >= Duration::from_secs(2), "fired early");
    assert_eq!(
        params,
        [
            ("bound".into(), "false".into()),
            ("seconds".into(), "2".into())
        ]
    );
    assert_eq!(e.network_status().p2p_reachable, Some(false));
    assert_eq!(summary(&e, &id).state, TorrentState::FetchingMetadata);
    // Pause and resume: still blocked, but the notice is not repeated.
    e.pause(&id).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    e.resume(&id).await.unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(codes(&n), ["network.p2p_blocked"]);
    assert_eq!(e.network_status().p2p_reachable, Some(false));
    e.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resume_after_pause_restarts_the_timer() {
    let (_root, data, save) = dirs();
    let e = start(&data, &save, Duration::from_secs(3)).await;
    let n = notices(&e);
    let id = e
        .add(dead_magnet(&"cd".repeat(20), ""), opts(&save, vec![]))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    e.pause(&id).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    // Everything paused for 1.5 s: nothing fires although 3 s passed since the add.
    assert!(codes(&n).is_empty(), "{:?}", codes(&n));
    let resumed = Instant::now();
    e.resume(&id).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(codes(&n).is_empty(), "fired before 3 s since resume");
    wait_blocked(&n, Duration::from_secs(8)).await;
    assert!(n.lock().unwrap()[0].2 - resumed >= Duration::from_secs(3));
    e.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn never_fires_with_a_reachable_seeder() {
    let s = seeder(&[("a.bin", 300_000)], 7, 16_384, None).await;
    let (_root, data, save) = dirs();
    let e = start(&data, &save, Duration::from_secs(2)).await;
    let n = notices(&e);
    let id = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    wait_for(&e, &id, WAIT, state_is(TorrentState::Seeding)).await;
    // Seeding counts as active; the window stays proven.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(codes(&n).is_empty(), "{:?}", codes(&n));
    assert_eq!(e.network_status().p2p_reachable, Some(true));
    e.shutdown().await.unwrap();
}

/// A minimal HTTP tracker: answers every request with an empty peer list.
async fn http_tracker() -> u16 {
    let l = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await; // one GET; the body is irrelevant
                let body = b"d8:intervali1800e5:peers0:e";
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(head.as_bytes()).await;
                let _ = sock.write_all(body).await;
            });
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tracker_answer_without_peers_counts_as_reachable() {
    let port = http_tracker().await;
    let (_root, data, save) = dirs();
    let e = start(&data, &save, Duration::from_secs(2)).await;
    let n = notices(&e);
    let tr = format!("&tr=http%3A%2F%2F127.0.0.1%3A{port}%2Fannounce");
    e.add(dead_magnet(&"ef".repeat(20), &tr), opts(&save, vec![]))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(codes(&n).is_empty(), "{:?}", codes(&n));
    assert_eq!(e.network_status().p2p_reachable, Some(true));
    e.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn never_fires_while_offline_by_the_kill_switch() {
    let (_root, data, save) = dirs();
    let mut cfg = config(&data, &save, vec![]);
    cfg.p2p_blocked_after = Duration::from_secs(1);
    cfg.settings.network.bind_interface = Some("vpn".into());
    cfg.bind_resolver = Some(BindResolver(Arc::new(|_| None))); // interface down
    let e = Engine::start(cfg).await.unwrap();
    let n = notices(&e);
    e.add(dead_magnet(&"12".repeat(20), ""), opts(&save, vec![]))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(codes(&n).is_empty(), "{:?}", codes(&n));
    let st = e.network_status();
    assert!(!st.online);
    assert_eq!(st.p2p_reachable, None);
    e.shutdown().await.unwrap();
}
