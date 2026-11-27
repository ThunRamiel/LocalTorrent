//! LocalTorrent E9: choker and BEP 6 on the wire. A real session on loopback talks to a
//! minimal hand-written peer (`WirePeer`), so every message can be checked.

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use anyhow::Context;
use byteorder::{BE, ByteOrder};
use bytes::Bytes;
use librqbit_core::hash_id::Id20;
use peer_binary_protocol::{Handshake, Message, Request};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

use crate::{
    AddTorrent, AddTorrentOptions, ChokerOptions, CreateTorrentOptions, PeerConnectionOptions,
    Session, SessionOptions, create_torrent,
    listen::{ListenerMode, ListenerOptions},
    spawn_utils::BlockingSpawner,
    tests::test_util::{create_default_random_dir_with_torrents, setup_test_logging},
    torrent_state::live::peer::stats::snapshot::{PeerStatsFilter, PeerStatsFilterState},
};

const ID_UNCHOKE: u8 = 1;
const ID_INTERESTED: u8 = 2;
const ID_BITFIELD: u8 = 5;
const ID_REQUEST: u8 = 6;
const ID_PIECE: u8 = 7;
const ID_EXTENDED: u8 = 20;
const ID_HAVE_ALL: u8 = 0x0E;
const ID_REJECT: u8 = 0x10;
const PIECE_LEN: u32 = 65536;
const BLOCK: u32 = 16384;

fn wire_opts(choker: Option<ChokerOptions>, fast: bool) -> SessionOptions {
    SessionOptions {
        dht: None,
        listen: Some(ListenerOptions {
            mode: ListenerMode::TcpOnly,
            listen_addr: (Ipv4Addr::LOCALHOST, 0).into(),
            ..Default::default()
        }),
        disable_local_service_discovery: true,
        choker,
        fast_extension: fast,
        respect_peer_choke: true,
        ..Default::default()
    }
}

/// 1 MiB in one file, 64 KiB pieces: 16 pieces of 4 blocks.
async fn make_torrent() -> (tempfile::TempDir, Bytes, Id20, Vec<u8>) {
    let dir = create_default_random_dir_with_torrents(1, 1 << 20, Some("rqbit_e9_wire"));
    let t = create_torrent(
        dir.path(),
        CreateTorrentOptions {
            piece_length: Some(PIECE_LEN),
            ..Default::default()
        },
        &BlockingSpawner::new(1),
    )
    .await
    .unwrap();
    let data = std::fs::read(dir.path().join("0.data")).unwrap();
    (dir, t.as_bytes().unwrap(), t.info_hash(), data)
}

async fn add(
    session: &Arc<Session>,
    torrent: Bytes,
    folder: &std::path::Path,
    peers: Option<Vec<SocketAddr>>,
    rw_timeout: Option<Duration>,
) -> crate::torrent_state::ManagedTorrentHandle {
    session
        .add_torrent(
            AddTorrent::TorrentFileBytes(torrent),
            Some(AddTorrentOptions {
                overwrite: true,
                output_folder: Some(folder.to_str().unwrap().to_owned()),
                initial_peers: peers,
                peer_opts: Some(PeerConnectionOptions {
                    read_write_timeout: rw_timeout,
                    ..Default::default()
                }),
                ..Default::default()
            }),
        )
        .await
        .unwrap()
        .into_handle()
        .unwrap()
}

async fn seeder(
    opts: SessionOptions,
    torrent: Bytes,
    dir: &std::path::Path,
    rw_timeout: Option<Duration>,
) -> (Arc<Session>, SocketAddr) {
    let s = Session::new_with_opts(std::env::temp_dir().join("does_not_exist"), opts)
        .await
        .unwrap();
    let h = add(&s, torrent, dir, None, rw_timeout).await;
    timeout(Duration::from_secs(30), h.wait_until_completed())
        .await
        .unwrap()
        .unwrap();
    let addr = s.listen_addr().unwrap();
    (s, addr)
}

/// A hand-written peer. Messages are (id, payload); keep-alives are skipped.
struct WirePeer {
    s: TcpStream,
}

impl WirePeer {
    fn handshake(info_hash: Id20, fast: bool) -> [u8; 68] {
        let mut h = Handshake::new(info_hash, Id20::new(rand::random()));
        h.set_supports_fast(fast);
        let mut buf = [0u8; 68];
        let _ = h.serialize_unchecked_len(&mut buf);
        buf
    }

    /// Connects and handshakes. Returns the peer and whether the session set the fast bit.
    async fn connect(addr: SocketAddr, info_hash: Id20, fast: bool) -> (Self, bool) {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(&Self::handshake(info_hash, fast))
            .await
            .unwrap();
        let mut buf = [0u8; 68];
        s.read_exact(&mut buf).await.unwrap();
        let (h, _) = Handshake::deserialize(&buf).unwrap();
        (Self { s }, h.supports_fast())
    }

    /// Accepts one connection on `l` (we are the "seeder").
    async fn accept(l: &TcpListener, info_hash: Id20, fast: bool) -> (Self, bool) {
        let (mut s, _) = l.accept().await.unwrap();
        let mut buf = [0u8; 68];
        s.read_exact(&mut buf).await.unwrap();
        let (h, _) = Handshake::deserialize(&buf).unwrap();
        s.write_all(&Self::handshake(info_hash, fast))
            .await
            .unwrap();
        (Self { s }, h.supports_fast())
    }

    async fn send(&mut self, msg: Message<'_>) {
        let mut buf = vec![0u8; 32 * 1024];
        let len = msg.serialize(&mut buf, &Default::default).unwrap();
        self.s.write_all(&buf[..len]).await.unwrap();
    }

    /// Next non-keepalive message, or None if the connection closed.
    async fn recv(&mut self) -> Option<(u8, Vec<u8>)> {
        loop {
            let mut len = [0u8; 4];
            self.s.read_exact(&mut len).await.ok()?;
            let len = u32::from_be_bytes(len) as usize;
            if len == 0 {
                continue;
            }
            let mut body = vec![0u8; len];
            self.s.read_exact(&mut body).await.ok()?;
            return Some((body[0], body[1..].to_vec()));
        }
    }

    /// Next message that is not an extended one, within `t`.
    async fn recv_core(&mut self, t: Duration) -> Option<(u8, Vec<u8>)> {
        timeout(t, async {
            loop {
                match self.recv().await {
                    Some((ID_EXTENDED, _)) => continue,
                    other => return other,
                }
            }
        })
        .await
        .ok()
        .flatten()
    }

    /// Waits for a message with this id, skipping others. Panics on close or timeout.
    async fn expect(&mut self, id: u8, t: Duration) -> Vec<u8> {
        timeout(t, async {
            loop {
                match self.recv().await {
                    Some((i, p)) if i == id => return p,
                    Some(_) => continue,
                    None => panic!("connection closed while waiting for message {id}"),
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for message {id}"))
    }

    /// True if no message with this id arrives within `t` and the connection stays open.
    async fn none_of(&mut self, id: u8, t: Duration) -> bool {
        let r = timeout(t, async {
            loop {
                match self.recv().await {
                    Some((i, _)) if i == id => return false,
                    Some(_) => continue,
                    None => panic!("connection closed"),
                }
            }
        })
        .await;
        r.is_err()
    }
}

fn req(index: u32, begin: u32) -> Request {
    Request::new(index, begin, BLOCK)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_e9_fast_first_message_have_all_vs_bitfield_for_plain_peer() {
    setup_test_logging();
    let (dir, torrent, ih, _) = make_torrent().await;
    let (_s, addr) = seeder(wire_opts(None, true), torrent, dir.path(), None).await;

    let (mut fast_peer, session_fast) = WirePeer::connect(addr, ih, true).await;
    assert!(session_fast, "session advertises BEP 6");
    let first = fast_peer.recv_core(Duration::from_secs(5)).await.unwrap();
    assert_eq!(
        first.0, ID_HAVE_ALL,
        "a seed opens with HaveAll on a fast connection"
    );

    // A peer without the bit gets the classic bitfield and never a fast message.
    let (mut plain, _) = WirePeer::connect(addr, ih, false).await;
    let first = plain.recv_core(Duration::from_secs(5)).await.unwrap();
    assert_eq!(first.0, ID_BITFIELD);
    plain.send(Message::Interested).await;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(800);
    while let Ok(Some((id, _))) = tokio::time::timeout_at(deadline, plain.recv()).await {
        assert!(
            !(0x0D..=0x11).contains(&id),
            "fast message {id} to a plain peer"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_e9_fast_message_from_plain_peer_closes_connection() {
    setup_test_logging();
    let (dir, torrent, ih, _) = make_torrent().await;
    let (_s, addr) = seeder(wire_opts(None, true), torrent, dir.path(), None).await;
    let (mut plain, _) = WirePeer::connect(addr, ih, false).await;
    plain.send(Message::HaveNone).await;
    let closed = timeout(Duration::from_secs(5), async {
        while plain.recv().await.is_some() {}
    })
    .await;
    assert!(
        closed.is_ok(),
        "BEP 6: a fast message without negotiation closes the link"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_e9_choker_slots_reject_silence_and_handoff() {
    setup_test_logging();
    let (dir, torrent, ih, _) = make_torrent().await;
    // 1 regular + 1 optimistic slot; a 1 s read timeout makes silence visible quickly.
    let rw = Some(Duration::from_secs(1));
    let (_s, addr) = seeder(
        wire_opts(Some(ChokerOptions { upload_slots: 1 }), true),
        torrent,
        dir.path(),
        rw,
    )
    .await;
    let s = Duration::from_secs(3);

    // Connections start choked; nobody is unchoked before saying Interested.
    let (mut a, _) = WirePeer::connect(addr, ih, true).await;
    assert!(a.none_of(ID_UNCHOKE, Duration::from_millis(700)).await);
    a.send(Message::Interested).await;
    a.expect(ID_UNCHOKE, s).await;

    let (mut b, _) = WirePeer::connect(addr, ih, true).await;
    b.send(Message::Interested).await;
    b.expect(ID_UNCHOKE, s).await;

    // Both slots are taken: c waits choked.
    let (mut c, _) = WirePeer::connect(addr, ih, true).await;
    c.send(Message::Interested).await;
    assert!(c.none_of(ID_UNCHOKE, Duration::from_millis(1500)).await);
    // BEP 6: a choked peer's request is answered with RejectRequest, not ignored.
    c.send(Message::Request(req(3, BLOCK))).await;
    let rej = c.expect(ID_REJECT, s).await;
    assert_eq!(
        (BE::read_u32(&rej[0..4]), BE::read_u32(&rej[4..8])),
        (3, BLOCK)
    );

    // A plain (non-fast) choked peer's request is ignored (BEP 3), the link stays up.
    let (mut d, _) = WirePeer::connect(addr, ih, false).await;
    d.send(Message::Interested).await;
    d.send(Message::Request(req(0, 0))).await;
    assert!(d.none_of(ID_PIECE, Duration::from_millis(1500)).await);

    // c has been silent for > 3 read timeouts and is still connected; when a leaves,
    // c (waiting longer than d) gets the slot at once, without waiting for a rechoke.
    drop(a);
    c.expect(ID_UNCHOKE, s).await;
    c.send(Message::Request(req(3, BLOCK))).await;
    let piece = c.expect(ID_PIECE, s).await;
    assert_eq!(BE::read_u32(&piece[0..4]), 3);
    assert!(d.none_of(ID_UNCHOKE, Duration::from_millis(300)).await);
}

/// A fake seeder serves the session, chokes it mid-download with requests outstanding,
/// stays silent for longer than the session's read timeout, then unchokes. The session
/// must keep the connection, ask for the dropped blocks again and finish.
async fn choke_midway(fast: bool) {
    setup_test_logging();
    let (_src, torrent, ih, data) = make_torrent().await;
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let fake_addr = l.local_addr().unwrap();

    let out = tempfile::TempDir::with_prefix("rqbit_e9_leech").unwrap();
    let leecher = Session::new_with_opts(out.path().to_owned(), wire_opts(None, true))
        .await
        .unwrap();
    let h = add(
        &leecher,
        torrent,
        out.path(),
        Some(vec![fake_addr]),
        Some(Duration::from_secs(1)),
    )
    .await;

    let server = tokio::spawn(async move {
        let (mut p, leecher_fast) = WirePeer::accept(&l, ih, fast).await;
        assert!(leecher_fast);
        if fast {
            p.send(Message::HaveAll).await;
        } else {
            p.send(Message::Bitfield(buffers::ByteBuf(&[0xFF, 0xFF])))
                .await;
        }
        p.expect(ID_INTERESTED, Duration::from_secs(5)).await;
        p.send(Message::Unchoke).await;
        let mut served = 0;
        let mut choked_once = false;
        loop {
            let (id, payload) = p.recv().await.context("leecher hung up")?;
            if id != ID_REQUEST {
                continue;
            }
            let (index, begin, len) = (
                BE::read_u32(&payload[0..4]),
                BE::read_u32(&payload[4..8]),
                BE::read_u32(&payload[8..12]),
            );
            if served == 8 && !choked_once {
                choked_once = true;
                p.send(Message::Choke).await;
                // Drain what was already in flight: reject (BEP 6) or drop (BEP 3).
                let drain_until = tokio::time::Instant::now() + Duration::from_millis(2500);
                if fast {
                    p.send(Message::RejectRequest(Request::new(index, begin, len)))
                        .await;
                }
                while let Ok(m) = tokio::time::timeout_at(drain_until, p.recv()).await {
                    let (id, payload) = m.context("leecher hung up while choked")?;
                    // Requests sent before the leecher saw the choke are still in transit
                    // for a moment; after that a plain (BEP 3) leecher must not ask.
                    let late =
                        drain_until - tokio::time::Instant::now() < Duration::from_millis(2000);
                    anyhow::ensure!(id != ID_REQUEST || fast || !late, "request while choked");
                    if fast && id == ID_REQUEST {
                        p.send(Message::RejectRequest(Request::new(
                            BE::read_u32(&payload[0..4]),
                            BE::read_u32(&payload[4..8]),
                            BE::read_u32(&payload[8..12]),
                        )))
                        .await;
                    }
                }
                p.send(Message::Unchoke).await;
                continue;
            }
            let off = (index * PIECE_LEN + begin) as usize;
            p.send(Message::Piece(peer_binary_protocol::Piece::from_data(
                index,
                begin,
                &data[off..off + len as usize],
            )))
            .await;
            served += 1;
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    });

    let done = timeout(Duration::from_secs(30), h.wait_until_completed()).await;
    // A finished leecher hangs up on the (now useless) fake seed, which then ends with
    // "leecher hung up": only a server error from an unfinished download is a failure. A
    // "request while choked" stops the fake, so the download cannot finish and it surfaces.
    if !matches!(done, Ok(Ok(()))) && server.is_finished() {
        server.await.unwrap().unwrap();
    }
    done.expect("download did not finish after choke/unchoke")
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_e9_choked_midway_plain_peer_rerequests_and_completes() {
    choke_midway(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_e9_choked_midway_fast_peer_rejects_and_completes() {
    choke_midway(true).await;
}

/// Real sessions, each side with fast on or off, choker on the seed: interop.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_e9_interop_fast_on_off_with_choker() {
    setup_test_logging();
    for (seed_fast, leech_fast) in [(true, true), (true, false), (false, true)] {
        let (dir, torrent, _, _) = make_torrent().await;
        let (_s, addr) = seeder(
            wire_opts(Some(ChokerOptions { upload_slots: 1 }), seed_fast),
            torrent.clone(),
            dir.path(),
            None,
        )
        .await;
        let mut handles = Vec::new();
        let mut keep = Vec::new();
        for _ in 0..3 {
            let out = tempfile::TempDir::with_prefix("rqbit_e9_interop").unwrap();
            let l = Session::new_with_opts(out.path().to_owned(), wire_opts(None, leech_fast))
                .await
                .unwrap();
            handles.push(add(&l, torrent.clone(), out.path(), Some(vec![addr]), None).await);
            keep.push((l, out));
        }
        for h in handles {
            timeout(Duration::from_secs(60), h.wait_until_completed())
                .await
                .unwrap_or_else(|_| panic!("seed_fast={seed_fast} leech_fast={leech_fast}"))
                .unwrap();
        }
    }
}

/// E9 QA F1: rqbit-family peers (upstream librqbit) drop a peer silent for their read timeout.
/// An E9 seed (choker 1+1, capped upload) keeps the third leecher choked; its keep-alives
/// (every rw timeout / 2) must keep upstream-configured leechers (no choker, choke ignored)
/// from hanging up on it. Before the fix (60 s keep-alives) each choked leecher dropped the
/// seed after one read timeout and reconnected with backoff.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_e9_choked_upstream_leechers_keep_seed_connection() {
    setup_test_logging();
    // Read timeout scaled down from the 10 s default so the test stays short. Leechers know
    // only the seed, so the run is paced by the seed's slots, not by upstream leecher-to-leecher
    // drops and backoff: two slot holders take ~8 s (1 MiB each at 128 KiB/s), the third
    // leecher waits choked for that long (several read timeouts), then gets a freed slot.
    let rw = Some(Duration::from_secs(3));
    let (dir, torrent, _, _) = make_torrent().await;
    let mut seed_opts = wire_opts(Some(ChokerOptions { upload_slots: 1 }), false);
    seed_opts.ratelimits.upload_bps = std::num::NonZeroU32::new(256 * 1024);
    let (_s, seed_addr) = seeder(seed_opts, torrent.clone(), dir.path(), rw).await;

    let mut keep = Vec::new();
    let mut handles = Vec::new();
    for _ in 0..3 {
        let out = tempfile::TempDir::with_prefix("rqbit_e9_mixed").unwrap();
        let mut o = wire_opts(None, false);
        o.respect_peer_choke = false; // upstream librqbit
        let l = Session::new_with_opts(out.path().to_owned(), o)
            .await
            .unwrap();
        handles.push(add(&l, torrent.clone(), out.path(), Some(vec![seed_addr]), rw).await);
        keep.push((l, out));
    }
    for h in &handles {
        timeout(Duration::from_secs(45), h.wait_until_completed())
            .await
            .expect("leecher stalled")
            .unwrap();
    }
    for (i, h) in handles.iter().enumerate() {
        let snap = h.live().unwrap().per_peer_stats_snapshot(PeerStatsFilter {
            state: PeerStatsFilterState::All,
        });
        let seed = &snap.peers[&seed_addr.to_string()].counters;
        assert_eq!(
            (seed.errors, seed.connections),
            (0, 1),
            "leecher {i} lost its seed connection"
        );
    }
}

/// LocalTorrent: a failed incoming check (unknown info hash) must not stall another pending
/// one. Upstream's `Some(Ok(..))` select pattern stopped polling the checks until the next
/// accept, so B never got its handshake answered, and a dropped session leaked through the
/// `Arc<Session>` each pending check holds (`test_e2e_download_tcp` task-count failures).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_failed_incoming_check_does_not_stall_others() {
    setup_test_logging();
    let (dir, torrent, ih, _) = make_torrent().await;
    let (_s, addr) = seeder(wire_opts(None, false), torrent, dir.path(), None).await;
    let mut b = TcpStream::connect(addr).await.unwrap();
    // B must be accepted (its check pending) before A fails; accept on loopback is immediate.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut a = TcpStream::connect(addr).await.unwrap();
    a.write_all(&WirePeer::handshake(Id20::new([7; 20]), false))
        .await
        .unwrap();
    let mut buf = [0u8; 68];
    let refused = timeout(Duration::from_secs(5), a.read(&mut buf))
        .await
        .expect("A's check should fail at once");
    assert!(refused.map_or(true, |n| n == 0), "A is closed unanswered");
    b.write_all(&WirePeer::handshake(ih, false)).await.unwrap();
    timeout(Duration::from_secs(5), b.read_exact(&mut buf))
        .await
        .expect("B's handshake was not answered: pending checks stalled")
        .unwrap();
}
