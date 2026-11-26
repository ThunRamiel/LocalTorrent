//! Real-network smoke test (internet, DHT, public trackers). Ignored by default; run manually:
//!
//! ```text
//! LT_REAL_TORRENT=<path to .torrent> LT_REAL_OUT=<empty dir> \
//!   cargo test -p engine --test real_network -- --ignored --nocapture
//! ```
//! Use legal content only (e.g. a Debian netinst ISO) and verify the result against the
//! publisher's SHA256SUMS afterwards.

use std::{path::PathBuf, time::Duration};

use engine::{
    Engine,
    api::{AddOptions, AddSource, EngineConfig, EventKind, Settings, TorrentState},
};
use tokio::time::{Instant, timeout};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs internet and LT_REAL_TORRENT / LT_REAL_OUT"]
async fn downloads_real_torrent_from_public_swarm() {
    let torrent = std::fs::read(std::env::var("LT_REAL_TORRENT").unwrap()).unwrap();
    let out = PathBuf::from(std::env::var("LT_REAL_OUT").unwrap());
    std::fs::create_dir_all(&out).unwrap();

    let mut settings = Settings::with_download_dir(out.clone());
    settings.listen_port = 0; // any free port
    settings.upnp = false; // do not touch the router from a test
    let engine = Engine::start(EngineConfig::new(out.join(".engine-data"), settings))
        .await
        .unwrap();
    let mut rx = engine.subscribe();

    let started = Instant::now();
    let id = engine
        .add(AddSource::TorrentFile(torrent), AddOptions::default())
        .await
        .unwrap();
    println!("added {id}");

    let mut last_print = Instant::now();
    let done = timeout(Duration::from_secs(30 * 60), async {
        loop {
            let ev = rx.recv().await.unwrap();
            match ev.kind {
                EventKind::TorrentState {
                    id: ref ev_id,
                    ref state,
                } if *ev_id == id => {
                    println!(
                        "[{:>5.0}s] state {state:?}",
                        started.elapsed().as_secs_f64()
                    );
                    if *state == TorrentState::Seeding {
                        return;
                    }
                    assert!(
                        !matches!(state, TorrentState::Error { .. }),
                        "torrent failed"
                    );
                }
                EventKind::StatsTick { ref torrents, .. }
                    if last_print.elapsed() > Duration::from_secs(10) =>
                {
                    if let Some(t) = torrents.iter().find(|t| t.id == id) {
                        println!(
                            "[{:>5.0}s] {} MiB, {} KiB/s, {} peers",
                            started.elapsed().as_secs_f64(),
                            t.progress_bytes >> 20,
                            t.down_bps >> 10,
                            t.peers
                        );
                        last_print = Instant::now();
                    }
                }
                _ => {}
            }
        }
    })
    .await;

    let details = engine.details(&id).unwrap();
    println!(
        "finished={} in {:.0}s, hash_failed_pieces={}",
        done.is_ok(),
        started.elapsed().as_secs_f64(),
        details.hash_failed_pieces
    );
    engine.shutdown().await.unwrap();
    assert!(done.is_ok(), "did not finish within 30 minutes");
}
