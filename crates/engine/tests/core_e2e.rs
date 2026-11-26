//! E4 integration tests: the `Engine` facade against a local librqbit seeder on 127.0.0.1.
//! No internet: DHT, trackers, UPnP and LSD are off; peers come from `AddOptions::initial_peers`.

use std::{
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use engine::{
    Engine, EventReceiver,
    api::{
        AddOptions, AddSource, EngineConfig, EngineError, EngineEvent, EventKind, Settings,
        TorrentId, TorrentState,
    },
};
use librqbit::{
    AddTorrent, AddTorrentOptions, CreateTorrentOptions, ListenerMode, ListenerOptions, Session,
    SessionOptions, create_torrent, spawn_utils::BlockingSpawner,
};
use tempfile::TempDir;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(60);

/// (relative path, length). Lengths are uneven so pieces cross file boundaries.
const FILES: &[(&str, usize)] = &[
    ("a.bin", 100_003),
    ("sub/b.bin", 70_001),
    ("sub/deeper/c.txt", 1_234),
];

struct Seeder {
    _session: Arc<Session>,
    _dir: TempDir,
    payload: PathBuf,
    addr: SocketAddr,
    torrent: Vec<u8>,
    id: TorrentId,
}

async fn seeder() -> Seeder {
    let dir = TempDir::with_prefix("lt-seed").unwrap();
    let payload = dir.path().join("payload");
    for (i, (rel, len)) in FILES.iter().enumerate() {
        let p = payload.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let data: Vec<u8> = (0..*len)
            .map(|n| (n.wrapping_mul(31) ^ (i * 7 + n / 251)) as u8)
            .collect();
        std::fs::write(p, data).unwrap();
    }
    let created = create_torrent(
        &payload,
        CreateTorrentOptions {
            piece_length: Some(16_384),
            ..Default::default()
        },
        &BlockingSpawner::new(1),
    )
    .await
    .unwrap();
    let torrent = created.as_bytes().unwrap().to_vec();
    let id = TorrentId::parse(&created.info_hash().as_string()).unwrap();
    let session = Session::new_with_opts(
        dir.path().join("unused"),
        SessionOptions {
            dht: None,
            listen: Some(ListenerOptions {
                mode: ListenerMode::TcpOnly,
                listen_addr: (Ipv4Addr::LOCALHOST, 0).into(),
                ..Default::default()
            }),
            disable_local_service_discovery: true,
            disable_trackers: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let h = session
        .add_torrent(
            AddTorrent::from_bytes(torrent.clone()),
            Some(AddTorrentOptions {
                overwrite: true,
                output_folder: Some(payload.to_str().unwrap().to_owned()),
                ..Default::default()
            }),
        )
        .await
        .unwrap()
        .into_handle()
        .unwrap();
    timeout(WAIT, h.wait_until_completed())
        .await
        .unwrap()
        .unwrap();
    let addr = session.listen_addr().unwrap();
    Seeder {
        _session: session,
        _dir: dir,
        payload,
        addr,
        torrent,
        id,
    }
}

async fn engine(root: &Path, metadata_timeout: Duration) -> Arc<Engine> {
    let mut settings = Settings::with_download_dir(root.join("downloads"));
    settings.listen_port = 0;
    settings.dht = false;
    settings.upnp = false;
    let mut cfg = EngineConfig::new(root.join("data"), settings);
    cfg.listen_ip = Ipv4Addr::LOCALHOST.into();
    cfg.local_discovery = false;
    cfg.metadata_timeout = metadata_timeout;
    Engine::start(cfg).await.unwrap()
}

/// Reads events until `done` matches one; returns everything read. Panics on timeout.
async fn until(
    rx: &mut EventReceiver,
    seen: &mut Vec<EngineEvent>,
    done: impl Fn(&EventKind) -> bool,
) {
    let res = timeout(WAIT, async {
        loop {
            let ev = rx.recv().await.expect("event channel");
            let hit = done(&ev.kind);
            seen.push(ev);
            if hit {
                return;
            }
        }
    })
    .await;
    if res.is_err() {
        panic!("timed out; events so far: {seen:#?}");
    }
}

fn is_state(id: &TorrentId, want: TorrentState) -> impl Fn(&EventKind) -> bool {
    let id = id.clone();
    move |k| matches!(k, EventKind::TorrentState { id: i, state } if *i == id && *state == want)
}

fn assert_seq_strictly_increasing(seen: &[EngineEvent]) {
    for w in seen.windows(2) {
        assert_eq!(w[1].seq, w[0].seq + 1, "seq gap or reorder: {seen:#?}");
    }
}

fn assert_same_files(src: &Path, dst: &Path) {
    for (rel, _) in FILES {
        let a = std::fs::read(src.join(rel)).unwrap();
        let b = std::fs::read(dst.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert!(a == b, "{rel} differs");
    }
}

fn opts(save: &Path, peers: Vec<SocketAddr>) -> AddOptions {
    AddOptions {
        save_path: Some(save.to_path_buf()),
        initial_peers: peers,
        ..Default::default()
    }
}

fn code(r: Result<impl std::fmt::Debug, EngineError>) -> &'static str {
    r.expect_err("expected an error").code()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn torrent_file_download_pause_resume_remove() {
    let s = seeder().await;
    let root = TempDir::with_prefix("lt-client").unwrap();
    let save = root.path().join("out");
    std::fs::create_dir_all(&save).unwrap();
    let keep = save.join("unrelated.txt");
    std::fs::write(&keep, b"not ours").unwrap();

    let e = engine(root.path(), WAIT).await;
    let mut rx = e.subscribe();
    let mut seen = vec![];

    let id = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    assert_eq!(id, s.id);
    until(&mut rx, &mut seen, is_state(&id, TorrentState::Seeding)).await;
    assert!(
        matches!(&seen[0].kind, EventKind::TorrentAdded(t) if t.id == id),
        "first event must be torrentAdded: {seen:#?}"
    );
    assert_same_files(&s.payload, &save.join("payload"));

    let d = e.details(&id).unwrap();
    let files = d.files.as_ref().unwrap();
    assert_eq!(files.len(), FILES.len());
    assert!(
        files
            .iter()
            .all(|f| f.selected && f.progress_bytes == f.length_bytes)
    );
    assert_eq!(d.hash_failed_pieces, 0);
    assert_eq!(d.summary.progress_bytes, d.summary.total_bytes);

    // Duplicate add, both kinds of source.
    let dup = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![]),
        )
        .await;
    assert_eq!(code(dup), "torrent.already_exists");
    let dup = e
        .add(AddSource::Magnet(id.to_string()), opts(&save, vec![]))
        .await;
    assert_eq!(code(dup), "torrent.already_exists");

    // pause / resume are idempotent; transitions are emitted right away.
    e.pause(&id).await.unwrap();
    e.pause(&id).await.unwrap();
    until(&mut rx, &mut seen, is_state(&id, TorrentState::Paused)).await;
    assert_eq!(e.list()[0].state, TorrentState::Paused);
    e.resume(&id).await.unwrap();
    e.resume(&id).await.unwrap();
    until(&mut rx, &mut seen, is_state(&id, TorrentState::Seeding)).await;

    // Unknown ids.
    let other = TorrentId::parse(&"0".repeat(40)).unwrap();
    assert_eq!(code(e.pause(&other).await), "torrent.not_found");
    assert_eq!(code(e.details(&other)), "torrent.not_found");

    e.remove(&id, true).await.unwrap();
    until(
        &mut rx,
        &mut seen,
        |k| matches!(k, EventKind::TorrentRemoved { id: i } if *i == id),
    )
    .await;
    assert!(!save.join("payload").exists(), "torrent files must be gone");
    assert_eq!(std::fs::read(&keep).unwrap(), b"not ours");
    assert!(e.list().is_empty());
    assert_seq_strictly_increasing(&seen);

    e.shutdown().await.unwrap();
    assert_eq!(
        code(
            e.add(AddSource::TorrentFile(s.torrent), opts(&save, vec![]))
                .await
        ),
        "core.engine"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn magnet_download_ignores_select_only() {
    let s = seeder().await;
    let root = TempDir::with_prefix("lt-client").unwrap();
    let save = root.path().join("out");
    std::fs::create_dir_all(&save).unwrap();

    let e = engine(root.path(), WAIT).await;
    let mut rx = e.subscribe();
    let mut seen = vec![];

    let magnet = format!("magnet:?xt=urn:btih:{}&dn=shown&so=0", s.id);
    let id = e
        .add(AddSource::Magnet(magnet.clone()), opts(&save, vec![s.addr]))
        .await
        .unwrap();
    assert_eq!(id, s.id);
    assert_eq!(
        code(e.add(AddSource::Magnet(magnet), opts(&save, vec![])).await),
        "torrent.already_exists"
    );
    until(&mut rx, &mut seen, is_state(&id, TorrentState::Seeding)).await;
    assert!(
        matches!(&seen[0].kind, EventKind::TorrentAdded(t)
            if t.id == id && t.state == TorrentState::FetchingMetadata && t.name == "shown"),
        "{seen:#?}"
    );
    let ready = seen
        .iter()
        .find_map(|ev| match &ev.kind {
            EventKind::MetadataReady { id: i, name, files } if *i == id => Some((name, files)),
            _ => None,
        })
        .expect("metadataReady");
    assert_eq!(ready.0, "payload");
    assert_eq!(ready.1.len(), FILES.len());
    // `so=0` was ignored: every file is there.
    assert_same_files(&s.payload, &save.join("payload"));
    // M2: stats ticks carry the magnet's size once metadata is known.
    let total: u64 = FILES.iter().map(|(_, l)| *l as u64).sum();
    let sized = |k: &EventKind| {
        matches!(k, EventKind::StatsTick { torrents, .. }
            if torrents.iter().any(|t| t.id == s.id && t.total_bytes == total))
    };
    if !seen.iter().any(|ev| sized(&ev.kind)) {
        until(&mut rx, &mut seen, sized).await;
    }
    assert_eq!(e.list()[0].total_bytes, total);
    assert_seq_strictly_increasing(&seen);
    e.shutdown().await.unwrap();
}

/// A peer that accepts connections and never answers, so metadata never arrives.
async fn silent_peer() -> (tokio::task::JoinHandle<()>, SocketAddr) {
    let l = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = l.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let mut held = vec![];
        while let Ok((sock, _)) = l.accept().await {
            held.push(sock);
        }
    });
    (task, addr)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pending_magnet_timeout_pause_remove() {
    let (peer, addr) = silent_peer().await;
    let root = TempDir::with_prefix("lt-client").unwrap();
    let save = root.path().join("out");
    std::fs::create_dir_all(&save).unwrap();
    let e = engine(root.path(), Duration::from_secs(2)).await;
    let mut rx = e.subscribe();
    let mut seen = vec![];
    let hash = "d016d558f3b9944505ae2a2ea87ec12749f3add9";

    let id = e
        .add(AddSource::Magnet(hash.into()), opts(&save, vec![addr]))
        .await
        .unwrap();
    assert!(e.peers(&id).unwrap().is_empty());
    assert!(e.details(&id).unwrap().files.is_none());
    until(
        &mut rx,
        &mut seen,
        is_state(
            &id,
            TorrentState::Error {
                code: "core.metadata_timeout",
            },
        ),
    )
    .await;

    // resume retries; pause cancels the pending resolution.
    e.resume(&id).await.unwrap();
    until(
        &mut rx,
        &mut seen,
        is_state(&id, TorrentState::FetchingMetadata),
    )
    .await;
    e.pause(&id).await.unwrap();
    e.pause(&id).await.unwrap();
    until(&mut rx, &mut seen, is_state(&id, TorrentState::Paused)).await;
    e.remove(&id, true).await.unwrap();
    until(
        &mut rx,
        &mut seen,
        |k| matches!(k, EventKind::TorrentRemoved { id: i } if *i == id),
    )
    .await;
    assert!(e.list().is_empty());
    assert_eq!(std::fs::read_dir(&save).unwrap().count(), 0);
    assert_seq_strictly_increasing(&seen);
    e.shutdown().await.unwrap();
    peer.abort();
}

/// A minimal v1 torrent: `files` is (path components, length); one zeroed piece hash.
fn handmade_torrent(name: &str, files: &[(&[&str], u64)]) -> Vec<u8> {
    let bstr = |s: &str| format!("{}:{s}", s.len());
    let mut info = String::from("d5:filesl");
    for (path, len) in files {
        info += &format!("d6:lengthi{len}e4:pathl");
        for c in *path {
            info += &bstr(c);
        }
        info += "ee";
    }
    info += &format!("e4:name{}12:piece lengthi16384e6:pieces20:", bstr(name));
    let mut out = b"d4:info".to_vec();
    out.extend_from_slice(info.as_bytes());
    out.extend_from_slice(&[0u8; 20]);
    out.extend_from_slice(b"ee");
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unsafe_paths_are_rejected_before_any_file_is_created() {
    let root = TempDir::with_prefix("lt-client").unwrap();
    let save = root.path().join("out");
    std::fs::create_dir_all(&save).unwrap();
    let e = engine(root.path(), WAIT).await;

    let cases = [
        handmade_torrent("evil", &[(&["ok.txt"], 1), (&["C:", "x.txt"], 1)]),
        handmade_torrent("evil", &[(&["ok.txt"], 1), (&["CON"], 1)]),
        handmade_torrent("evil", &[(&["dir", "con.txt"], 1)]),
        handmade_torrent("C:", &[(&["x.txt"], 1)]),
        handmade_torrent("evil", &[(&["a:b"], 1)]),
        handmade_torrent("evil", &[(&["trailing."], 1)]),
    ];
    for t in cases {
        let r = e.add(AddSource::TorrentFile(t), opts(&save, vec![])).await;
        assert_eq!(code(r), "storage.path_invalid");
    }
    assert_eq!(
        std::fs::read_dir(&save).unwrap().count(),
        0,
        "no files may be created"
    );
    assert!(e.list().is_empty());
    e.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn existing_file_is_not_overwritten_and_nothing_is_left_behind() {
    let s = seeder().await;
    let root = TempDir::with_prefix("lt-client").unwrap();
    let save = root.path().join("out");
    let existing = save.join("payload").join("sub").join("b.bin");
    std::fs::create_dir_all(existing.parent().unwrap()).unwrap();
    std::fs::write(&existing, b"user data").unwrap();
    let e = engine(root.path(), WAIT).await;

    let r = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![]),
        )
        .await;
    assert_eq!(code(r), "storage.file_exists");
    assert_eq!(std::fs::read(&existing).unwrap(), b"user data");
    assert!(!save.join("payload").join("a.bin").exists());
    assert!(e.list().is_empty());

    // Bad input never reaches librqbit.
    for bad in [
        "https://example.com/x.torrent",
        "magnet:?dn=x",
        "C:\\x.torrent",
    ] {
        let r = e
            .add(AddSource::Magnet(bad.into()), opts(&save, vec![]))
            .await;
        assert_eq!(code(r), "input.invalid", "{bad}");
    }
    let rel = AddOptions {
        save_path: Some("relative".into()),
        ..Default::default()
    };
    let r = e.add(AddSource::TorrentFile(s.torrent.clone()), rel).await;
    assert_eq!(code(r), "input.invalid");
    let bad_index = AddOptions {
        files: Some(vec![99]),
        ..opts(&save, vec![])
    };
    let r = e.add(AddSource::TorrentFile(s.torrent), bad_index).await;
    assert_eq!(code(r), "input.invalid");
    e.shutdown().await.unwrap();
}

/// QA-1 / B1: a magnet whose install fails with `storage.file_exists` (the user already has a
/// file at a torrent path) must never delete that file on `remove(delete_files)`. A retry after
/// the user moved the file away must work (not stay stuck).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_magnet_install_never_deletes_user_files() {
    let s = seeder().await;
    let root = TempDir::with_prefix("lt-client").unwrap();
    let save = root.path().join("out");
    let user = save.join("payload").join("a.bin");
    std::fs::create_dir_all(user.parent().unwrap()).unwrap();
    std::fs::write(&user, b"precious user data").unwrap();
    let e = engine(root.path(), WAIT).await;
    let mut rx = e.subscribe();
    let mut seen = vec![];
    let exists = TorrentState::Error {
        code: "storage.file_exists",
    };

    let id = e
        .add(
            AddSource::Magnet(s.id.to_string()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    until(&mut rx, &mut seen, is_state(&id, exists.clone())).await;
    e.remove(&id, true).await.unwrap();
    assert_eq!(std::fs::read(&user).unwrap(), b"precious user data");

    // Same failure again, then the user moves the file away and retries.
    let id = e
        .add(
            AddSource::Magnet(s.id.to_string()),
            opts(&save, vec![s.addr]),
        )
        .await
        .unwrap();
    until(&mut rx, &mut seen, is_state(&id, exists)).await;
    std::fs::rename(&user, root.path().join("moved.bin")).unwrap();
    e.resume(&id).await.unwrap();
    until(&mut rx, &mut seen, is_state(&id, TorrentState::Seeding)).await;
    assert_same_files(&s.payload, &save.join("payload"));
    assert_seq_strictly_increasing(&seen);
    e.shutdown().await.unwrap();
}

/// M1: the UI always sends the default folder as an explicit save_path; on a fresh install it
/// does not exist yet. `Engine::start` creates it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn explicit_default_download_dir_is_created_at_start() {
    let root = TempDir::with_prefix("lt-client").unwrap();
    let downloads = root.path().join("downloads");
    assert!(!downloads.exists());
    let e = engine(root.path(), WAIT).await;
    assert!(downloads.is_dir());
    let paused = AddOptions {
        paused: true,
        ..opts(&downloads, vec![])
    };
    let id = e
        .add(
            AddSource::Magnet("d016d558f3b9944505ae2a2ea87ec12749f3add9".into()),
            paused,
        )
        .await
        .unwrap();
    assert_eq!(e.details(&id).unwrap().summary.state, TorrentState::Paused);
    // A user-chosen folder still has to exist.
    let r = e
        .add(
            AddSource::Magnet("0".repeat(40)),
            opts(&root.path().join("missing"), vec![]),
        )
        .await;
    assert_eq!(code(r), "input.invalid");
    e.shutdown().await.unwrap();
}

/// QA-2 / m6: names that collide on a case-insensitive filesystem, or a file that is also
/// another file's folder, are rejected before anything is created.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn colliding_paths_are_rejected() {
    let root = TempDir::with_prefix("lt-client").unwrap();
    let save = root.path().join("out");
    std::fs::create_dir_all(&save).unwrap();
    let e = engine(root.path(), WAIT).await;
    let cases = [
        handmade_torrent("cc", &[(&["a.txt"], 1), (&["A.txt"], 1)]),
        handmade_torrent("cc", &[(&["Dir", "f"], 1), (&["dir", "F"], 1)]),
        handmade_torrent("cc", &[(&["x"], 1), (&["x", "y"], 1)]),
        handmade_torrent("cc", &[(&["x", "y"], 1), (&["X"], 1)]),
    ];
    for t in cases {
        let r = e.add(AddSource::TorrentFile(t), opts(&save, vec![])).await;
        assert_eq!(code(r), "storage.path_invalid");
    }
    assert_eq!(std::fs::read_dir(&save).unwrap().count(), 0);
    e.shutdown().await.unwrap();
}

/// QA-3 / m1: an existing junction inside save_path would redirect writes outside it.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn junction_inside_save_path_is_rejected() {
    let s = seeder().await;
    let root = TempDir::with_prefix("lt-client").unwrap();
    let save = root.path().join("out");
    let outside = root.path().join("outside");
    std::fs::create_dir_all(&save).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let st = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(save.join("payload"))
        .arg(&outside)
        .output()
        .unwrap();
    assert!(st.status.success(), "mklink failed: {st:?}");
    let e = engine(root.path(), WAIT).await;
    let r = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        )
        .await;
    assert_eq!(code(r), "storage.path_invalid");
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    assert!(e.list().is_empty());
    e.shutdown().await.unwrap();
}

/// QA-4: a resolving magnet does not block other commands, and shutdown stays prompt.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pending_magnet_does_not_block_commands_or_shutdown() {
    let (peer, addr) = silent_peer().await;
    let s = seeder().await;
    let root = TempDir::with_prefix("lt-client").unwrap();
    let save = root.path().join("out");
    std::fs::create_dir_all(&save).unwrap();
    let e = engine(root.path(), Duration::from_secs(600)).await;
    let m = e
        .add(
            AddSource::Magnet("d016d558f3b9944505ae2a2ea87ec12749f3add9".into()),
            opts(&save, vec![addr]),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let id = timeout(
        Duration::from_secs(5),
        e.add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![s.addr]),
        ),
    )
    .await
    .expect("add blocked by pending magnet")
    .unwrap();
    timeout(Duration::from_secs(5), e.pause(&id))
        .await
        .expect("pause blocked")
        .unwrap();
    assert_eq!(
        e.details(&m).unwrap().summary.state,
        TorrentState::FetchingMetadata
    );
    timeout(Duration::from_secs(10), e.shutdown())
        .await
        .expect("shutdown hung")
        .unwrap();
    e.shutdown().await.unwrap();
    peer.abort();
}
