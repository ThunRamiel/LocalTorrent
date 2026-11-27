//! E10: download from a seeder that speaks only uTP (BEP 29), on loopback.

mod common;

use std::net::Ipv4Addr;

use common::*;
use engine::api::{AddSource, TorrentState};
use librqbit::{
    AddTorrent, AddTorrentOptions, ListenerMode, ListenerOptions, Session, SessionOptions,
};
use tempfile::TempDir;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloads_from_utp_only_seeder() {
    // The TCP seeder only prepares the payload and torrent; the engine never gets its address.
    let s = seeder(&[("a.bin", 3 * 1024 * 1024 + 17)], 5, 64 * 1024, None).await;
    let utp = Session::new_with_opts(
        s.dir.path().join("unused-utp"),
        SessionOptions {
            dht: None,
            listen: Some(ListenerOptions {
                mode: ListenerMode::UtpOnly,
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
    let h = utp
        .add_torrent(
            AddTorrent::from_bytes(s.torrent.clone()),
            Some(AddTorrentOptions {
                overwrite: true,
                output_folder: Some(s.payload.to_str().unwrap().to_owned()),
                ..Default::default()
            }),
        )
        .await
        .unwrap()
        .into_handle()
        .unwrap();
    tokio::time::timeout(WAIT, h.wait_until_completed())
        .await
        .unwrap()
        .unwrap();
    let addr = utp.listen_addr().unwrap();

    let root = TempDir::with_prefix("lt-e10u").unwrap();
    let (data_dir, save) = (root.path().join("data"), root.path().join("out"));
    std::fs::create_dir_all(&save).unwrap();
    let e = engine(&data_dir, &save, vec![addr]).await;
    let id = e
        .add(
            AddSource::TorrentFile(s.torrent.clone()),
            opts(&save, vec![addr]),
        )
        .await
        .unwrap();
    let kinds = std::sync::Mutex::new(std::collections::BTreeSet::new());
    wait_for(&e, &id, WAIT, |t| {
        for p in e.peers(&id).unwrap_or_default() {
            kinds
                .lock()
                .unwrap()
                .insert(p.connection.unwrap_or_default());
        }
        t.state == TorrentState::Seeding
    })
    .await;
    let kinds = kinds.into_inner().unwrap();
    println!("E10_UTP peer connection kinds seen: {kinds:?}");
    assert!(kinds.iter().all(|k| k == "utp"), "{kinds:?}");
    s.assert_same_files(&save);
    e.shutdown().await.unwrap();
}
