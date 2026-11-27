//! LocalTorrent MSE/PE: session <-> session on loopback, plus raw handshakes against a session.

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use bytes::Bytes;
use librqbit_core::hash_id::Id20;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

use crate::{
    AddTorrent, AddTorrentOptions, ConnectionOptions, CreateTorrentOptions, Encryption, Session,
    SessionOptions, create_torrent,
    listen::{ListenerMode, ListenerOptions},
    spawn_utils::BlockingSpawner,
    tests::test_util::{create_default_random_dir_with_torrents, setup_test_logging},
    torrent_state::ManagedTorrentHandle,
    type_aliases::{BoxAsyncReadVectored, BoxAsyncWrite},
};

fn opts(encryption: Encryption, mode: ListenerMode) -> SessionOptions {
    SessionOptions {
        dht: None,
        listen: Some(ListenerOptions {
            mode,
            listen_addr: (Ipv4Addr::LOCALHOST, 0).into(),
            ..Default::default()
        }),
        connect: Some(ConnectionOptions {
            enable_tcp: mode.tcp_enabled(),
            ..Default::default()
        }),
        disable_local_service_discovery: true,
        encryption,
        ..Default::default()
    }
}

async fn make_torrent() -> (tempfile::TempDir, Bytes, Id20) {
    let dir = create_default_random_dir_with_torrents(1, 1 << 20, Some("rqbit_mse"));
    let t = create_torrent(
        dir.path(),
        CreateTorrentOptions {
            piece_length: Some(65536),
            ..Default::default()
        },
        &BlockingSpawner::new(1),
    )
    .await
    .unwrap();
    (dir, t.as_bytes().unwrap(), t.info_hash())
}

async fn add(
    s: &Arc<Session>,
    torrent: Bytes,
    folder: &std::path::Path,
    peers: Option<Vec<SocketAddr>>,
) -> ManagedTorrentHandle {
    s.add_torrent(
        AddTorrent::TorrentFileBytes(torrent),
        Some(AddTorrentOptions {
            overwrite: true,
            output_folder: Some(folder.to_str().unwrap().to_owned()),
            initial_peers: peers,
            ..Default::default()
        }),
    )
    .await
    .unwrap()
    .into_handle()
    .unwrap()
}

/// A seeding session with `enc`; returns it, its address, the torrent and the data dir.
async fn seeder(
    enc: Encryption,
    mode: ListenerMode,
) -> (Arc<Session>, SocketAddr, Bytes, Id20, tempfile::TempDir) {
    let (dir, torrent, ih) = make_torrent().await;
    let s = Session::new_with_opts(std::env::temp_dir().join("does_not_exist"), opts(enc, mode))
        .await
        .unwrap();
    let h = add(&s, torrent.clone(), dir.path(), None).await;
    timeout(Duration::from_secs(30), h.wait_until_completed())
        .await
        .unwrap()
        .unwrap();
    let addr = s.listen_addr().unwrap();
    (s, addr, torrent, ih, dir)
}

/// Whether a leecher with `leech` downloads from a seeder with `seed` within `limit`.
async fn downloads(
    seed: Encryption,
    leech: Encryption,
    mode: ListenerMode,
    limit: Duration,
) -> bool {
    let (_s, addr, torrent, _, _dir) = seeder(seed, mode).await;
    let out = tempfile::TempDir::with_prefix("rqbit_mse_leech").unwrap();
    let l = Session::new_with_opts(out.path().to_owned(), opts(leech, mode))
        .await
        .unwrap();
    let h = add(&l, torrent, out.path(), Some(vec![addr])).await;
    let ok = timeout(limit, h.wait_until_completed()).await.is_ok();
    // A failed combination must not leave anything hanging on shutdown.
    timeout(Duration::from_secs(10), l.stop())
        .await
        .expect("leecher stop hung");
    ok
}

fn split(s: TcpStream) -> (BoxAsyncReadVectored, BoxAsyncWrite) {
    let (r, w) = s.into_split();
    (Box::new(r), Box::new(w))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_mse_session_matrix_tcp() {
    setup_test_logging();
    use Encryption::*;
    // (seed, leech). Disabled<->Prefer covers prefer -> plain-only fallback (outgoing) and
    // plain incoming while prefer (incoming).
    for (seed, leech) in [
        (Prefer, Prefer),
        (Require, Require),
        (Require, Prefer),
        (Prefer, Require),
        (Disabled, Prefer),
        (Prefer, Disabled),
    ] {
        assert!(
            downloads(seed, leech, ListenerMode::TcpOnly, Duration::from_secs(60)).await,
            "seed={seed:?} leech={leech:?} did not complete"
        );
    }
    for (seed, leech) in [(Require, Disabled), (Disabled, Require)] {
        assert!(
            !downloads(seed, leech, ListenerMode::TcpOnly, Duration::from_secs(5)).await,
            "seed={seed:?} leech={leech:?} must not connect"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_mse_session_require_utp() {
    setup_test_logging();
    assert!(
        downloads(
            Encryption::Require,
            Encryption::Require,
            ListenerMode::UtpOnly,
            Duration::from_secs(60)
        )
        .await
    );
}

/// Clean, fast failures against a real session: a plain handshake to a Require seed is
/// closed; MSE to a Disabled seed fails; MSE with an unknown SKEY is rejected.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_mse_raw_rejections_are_fast() {
    setup_test_logging();
    let quick = Duration::from_secs(5);

    let (_s, addr, _, ih, _d) = seeder(Encryption::Require, ListenerMode::TcpOnly).await;
    let mut c = TcpStream::connect(addr).await.unwrap();
    let mut hs = [0u8; 68];
    let _ = peer_binary_protocol::Handshake::new(ih, Id20::new(rand::random()))
        .serialize_unchecked_len(&mut hs);
    c.write_all(&hs).await.unwrap();
    let mut buf = [0u8; 68];
    let r = timeout(quick, c.read(&mut buf)).await.expect("not closed");
    assert!(matches!(r, Ok(0) | Err(_)), "{r:?}");

    let (_s, addr, _, ih, _d) = seeder(Encryption::Disabled, ListenerMode::TcpOnly).await;
    let (r, w) = split(TcpStream::connect(addr).await.unwrap());
    let res = timeout(quick, crate::mse::initiate(r, w, ih, Encryption::Require))
        .await
        .expect("MSE to a plain seed hung");
    assert!(res.is_err());

    let (_s, addr, _, ih, _d) = seeder(Encryption::Prefer, ListenerMode::TcpOnly).await;
    let (r, w) = split(TcpStream::connect(addr).await.unwrap());
    let res = timeout(
        quick,
        crate::mse::initiate(r, w, Id20::new([0x42; 20]), Encryption::Require),
    )
    .await
    .expect("wrong SKEY hung");
    assert!(res.is_err());

    // Garbage instead of MSE: the session must drop it, and still serve a good MSE peer.
    let mut g = TcpStream::connect(addr).await.unwrap();
    let junk: Vec<u8> = (0..8192u32).map(|i| (i * 7 + 3).to_le_bytes()[0]).collect();
    let _ = g.write_all(&junk).await;
    let r = timeout(quick, g.read(&mut buf))
        .await
        .expect("garbage not closed");
    // Yb + PadB may arrive before the close; the stream must end within the window.
    if let Ok(n) = r
        && n > 0
    {
        let mut rest = Vec::new();
        let end = timeout(quick, g.read_to_end(&mut rest)).await;
        assert!(end.is_ok(), "garbage connection kept open");
        assert!(n + rest.len() <= 96 + 512);
    }
    let (r, w) = split(TcpStream::connect(addr).await.unwrap());
    timeout(quick, crate::mse::initiate(r, w, ih, Encryption::Require))
        .await
        .expect("good MSE peer hung")
        .expect("good MSE peer refused after garbage");
}
