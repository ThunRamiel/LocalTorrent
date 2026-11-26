//! LocalTorrent E7: `SessionOptions::bind_ip` (VPN kill switch, option A).
//!
//! The whole 127.0.0.0/8 is loopback, so a seeder on 127.0.0.1 and a client bound to
//! 127.0.0.2 show, through the seeder's observed peer addresses, where connections came from.

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Context;
use bytes::Bytes;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::timeout,
};

use crate::{
    AddTorrent, AddTorrentOptions, ConnectionOptions, Session, SessionOptions, create_torrent,
    listen::{ListenerMode, ListenerOptions},
    session::DhtSessionConfig,
    spawn_utils::BlockingSpawner,
    tests::test_util::{create_default_random_dir_with_torrents, setup_test_logging},
    torrent_state::live::peer::stats::snapshot::{PeerStatsFilter, PeerStatsFilterState},
};

const BIND: IpAddr = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
/// TEST-NET-1 (RFC 5737): never assigned to a local adapter.
const ABSENT: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));

fn bound_opts() -> SessionOptions {
    SessionOptions {
        bind_ip: Some(BIND),
        dht: Some(DhtSessionConfig {
            bootstrap_addrs: Some(vec![]),
            port: None,
            persistence: None,
        }),
        listen: Some(ListenerOptions {
            mode: ListenerMode::TcpAndUtp,
            ..Default::default()
        }),
        disable_local_service_discovery: true,
        ..Default::default()
    }
}

async fn seeder(dir: &std::path::Path, torrent: Bytes) -> anyhow::Result<Arc<Session>> {
    let session = Session::new_with_opts(
        std::env::temp_dir().join("does_not_exist"),
        SessionOptions {
            dht: None,
            listen: Some(ListenerOptions {
                mode: ListenerMode::TcpAndUtp,
                listen_addr: (Ipv4Addr::LOCALHOST, 0).into(),
                ..Default::default()
            }),
            disable_local_service_discovery: true,
            ..Default::default()
        },
    )
    .await?;
    let h = session
        .add_torrent(
            AddTorrent::TorrentFileBytes(torrent),
            Some(AddTorrentOptions {
                overwrite: true,
                output_folder: Some(dir.to_str().unwrap().to_owned()),
                ..Default::default()
            }),
        )
        .await?
        .into_handle()
        .context("into_handle")?;
    timeout(Duration::from_secs(30), h.wait_until_completed()).await??;
    Ok(session)
}

/// Downloads from a 127.0.0.1 seeder with a client bound to 127.0.0.2 and returns the peer
/// addresses the seeder saw.
async fn download_and_observe(client_opts: SessionOptions) -> Vec<String> {
    let src = create_default_random_dir_with_torrents(2, 300_000, Some("rqbit_bind_ip"));
    let torrent = create_torrent(src.path(), Default::default(), &BlockingSpawner::new(1))
        .await
        .unwrap()
        .as_bytes()
        .unwrap();
    let seed = seeder(src.path(), torrent.clone()).await.unwrap();
    let seed_addr = seed.listen_addr().unwrap();

    let out = tempfile::TempDir::with_prefix("rqbit_bind_ip_client").unwrap();
    let client = Session::new_with_opts(out.path().to_owned(), client_opts)
        .await
        .unwrap();
    let h = client
        .add_torrent(
            AddTorrent::TorrentFileBytes(torrent),
            Some(AddTorrentOptions {
                initial_peers: Some(vec![seed_addr]),
                output_folder: Some(out.path().to_str().unwrap().to_owned()),
                ..Default::default()
            }),
        )
        .await
        .unwrap()
        .into_handle()
        .unwrap();
    timeout(Duration::from_secs(60), h.wait_until_completed())
        .await
        .expect("download timed out")
        .expect("download failed");

    let seed_handle = seed.with_torrents(|t| t.next().unwrap().1.clone());
    let live = seed_handle.live().unwrap();
    let snap = live.per_peer_stats_snapshot(PeerStatsFilter {
        state: PeerStatsFilterState::All,
    });
    snap.peers.into_keys().collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_bind_ip_binds_listeners_dht_and_udp_tracker() {
    setup_test_logging();
    let s = Session::new_with_opts(std::env::temp_dir(), bound_opts())
        .await
        .unwrap();
    assert_eq!(s.listen_addr().unwrap().ip(), BIND, "TCP/uTP listen");
    assert_eq!(s.get_dht().unwrap().listen_addr().ip(), BIND, "DHT");
    assert_eq!(s.udp_tracker_local_addr().ip(), BIND, "UDP tracker");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_bind_ip_outgoing_tcp_comes_from_bind_ip() {
    setup_test_logging();
    let mut opts = bound_opts();
    opts.listen.as_mut().unwrap().mode = ListenerMode::TcpOnly;
    let peers = download_and_observe(opts).await;
    assert!(!peers.is_empty());
    for p in &peers {
        assert_eq!(p.parse::<SocketAddr>().unwrap().ip(), BIND, "peer {p}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_bind_ip_outgoing_utp_comes_from_bind_ip() {
    setup_test_logging();
    let mut opts = bound_opts();
    opts.listen.as_mut().unwrap().mode = ListenerMode::UtpOnly;
    opts.connect = Some(ConnectionOptions {
        enable_tcp: false,
        ..Default::default()
    });
    let peers = download_and_observe(opts).await;
    assert!(!peers.is_empty());
    for p in &peers {
        assert_eq!(p.parse::<SocketAddr>().unwrap().ip(), BIND, "peer {p}");
    }
}

/// HTTP(S) trackers, blocklists and torrent URLs share this client.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_bind_ip_http_client_comes_from_bind_ip() {
    setup_test_logging();
    let s = Session::new_with_opts(std::env::temp_dir(), bound_opts())
        .await
        .unwrap();

    let http = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = http.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(None));
    let server = tokio::spawn({
        let seen = seen.clone();
        async move {
            let (mut sock, peer) = http.accept().await.unwrap();
            *seen.lock().unwrap() = Some(peer);
            // The GET has no body and fits in one read.
            let _ = sock.read(&mut [0u8; 4096]).await.unwrap();
            sock.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                .await
                .unwrap();
        }
    });
    s.reqwest_client()
        .get(format!("http://127.0.0.1:{port}/announce"))
        .send()
        .await
        .unwrap();
    server.await.unwrap();
    assert_eq!(seen.lock().unwrap().unwrap().ip(), BIND);

    // An IPv6 destination must not be reached at all (it would leave unbound).
    if let Ok(v6) = TcpListener::bind("[::1]:0").await {
        let port = v6.local_addr().unwrap().port();
        let res = s
            .reqwest_client()
            .get(format!("http://[::1]:{port}/announce"))
            .send()
            .await;
        assert!(res.is_err(), "IPv6 request from an IPv4 bind_ip must fail");
        let accepted = timeout(Duration::from_millis(300), v6.accept()).await;
        assert!(accepted.is_err(), "IPv6 listener must see no connection");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_bind_ip_absent_address_fails_session_start() {
    setup_test_logging();
    let mut opts = bound_opts();
    opts.bind_ip = Some(ABSENT);
    assert!(
        Session::new_with_opts(std::env::temp_dir(), opts)
            .await
            .is_err()
    );

    // No listener and no DHT: the UDP tracker socket alone must fail closed.
    let opts = SessionOptions {
        bind_ip: Some(ABSENT),
        dht: None,
        listen: None,
        disable_local_service_discovery: true,
        ..Default::default()
    };
    let err = Session::new_with_opts(std::env::temp_dir(), opts)
        .await
        .err()
        .expect("must fail");
    assert!(format!("{err:#}").contains("UDP tracker"), "{err:#}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_bind_ip_rejects_unbindable_features() {
    setup_test_logging();
    async fn err(f: impl FnOnce(&mut SessionOptions)) -> String {
        let mut opts = bound_opts();
        f(&mut opts);
        format!(
            "{:#}",
            Session::new_with_opts(std::env::temp_dir(), opts)
                .await
                .err()
                .expect("must fail")
        )
    }
    assert!(
        err(|o| o.disable_local_service_discovery = false)
            .await
            .contains("local service discovery")
    );
    assert!(
        err(|o| o.listen.as_mut().unwrap().enable_upnp_port_forwarding = true)
            .await
            .contains("UPnP")
    );
    assert!(
        err(|o| o.connect = Some(ConnectionOptions {
            proxy_url: Some("socks5://127.0.0.1:1080".into()),
            ..Default::default()
        }))
        .await
        .contains("proxy")
    );
    assert!(
        err(|o| o.listen.as_mut().unwrap().listen_addr = (Ipv4Addr::LOCALHOST, 0).into())
            .await
            .contains("conflicts")
    );
    assert!(
        err(|o| o.bind_ip = Some(Ipv4Addr::UNSPECIFIED.into()))
            .await
            .contains("unicast")
    );
}
