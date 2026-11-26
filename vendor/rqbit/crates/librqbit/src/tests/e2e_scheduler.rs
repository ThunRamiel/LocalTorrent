//! Scheduler spike: end-to-end tests of `PieceScheduler` decisions against local seeders.
//!
//! Correctness is checked by comparing every downloaded file byte-for-byte with its source.
#![allow(clippy::cast_possible_truncation)]

use std::{
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, bail};
use bytes::Bytes;
use tokio::time::{interval, timeout};
use tracing::info;

use crate::{
    AddTorrent, AddTorrentOptions, ManagedTorrentShared, Session, SessionOptions,
    TorrentStatsState, create_torrent,
    listen::{ListenerMode, ListenerOptions},
    scheduler::{
        DefaultScheduler, PieceScheduler, SchedulerContext, SchedulerDecision, ValidPieceIndex,
    },
    spawn_utils::BlockingSpawner,
    storage::{
        BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage,
        filesystem::FilesystemStorageFactory,
    },
    tests::test_util::{
        TestPeerMetadata, create_default_random_dir_with_torrents, setup_test_logging,
    },
    torrent_state::{
        ManagedTorrentHandle, TorrentMetadata,
        live::peer::stats::snapshot::{PeerStatsFilter, PeerStatsFilterState},
    },
};

const PIECE_LEN: u32 = 32768;
const NUM_FILES: usize = 4;
const FILE_LEN: usize = 2_000_000; // uneven: pieces cross file boundaries

// ---------------------------------------------------------------------------
// Checking storage: wraps the filesystem storage, compares every written block
// with the source data and records piece completions. Public storage API only.
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Observed {
    corrupt_writes: AtomicU64,
    writes: AtomicU64,
    first_write_at: Mutex<Option<Instant>>,
    completed: Mutex<Vec<u32>>,
    /// Fault injection: every on_piece_completed() fails (after being recorded).
    fail_completion: AtomicBool,
    /// Fault injection: the next read returns one flipped byte (one-shot).
    corrupt_next_read: AtomicBool,
    reads: AtomicU64,
}

#[derive(Clone)]
struct CheckingFactory {
    source_dir: PathBuf,
    observed: Arc<Observed>,
}

impl StorageFactory for CheckingFactory {
    type Storage = CheckingStorage;

    fn create(
        &self,
        shared: &ManagedTorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<Self::Storage> {
        let sources = metadata
            .file_infos
            .iter()
            .map(|f| std::fs::read(self.source_dir.join(&f.relative_filename)))
            .collect::<std::io::Result<Vec<_>>>()?;
        Ok(CheckingStorage {
            inner: Box::new(FilesystemStorageFactory::default().create(shared, metadata)?),
            sources: Arc::new(sources),
            observed: self.observed.clone(),
        })
    }

    fn clone_box(&self) -> crate::storage::BoxStorageFactory {
        self.clone().boxed()
    }
}

struct CheckingStorage {
    inner: Box<dyn TorrentStorage>,
    sources: Arc<Vec<Vec<u8>>>,
    observed: Arc<Observed>,
}

impl TorrentStorage for CheckingStorage {
    fn init(
        &mut self,
        shared: &ManagedTorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<()> {
        self.inner.init(shared, metadata)
    }

    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        self.observed.reads.fetch_add(1, Ordering::Relaxed);
        self.inner.pread_exact(file_id, offset, buf)?;
        if self
            .observed
            .corrupt_next_read
            .swap(false, Ordering::Relaxed)
        {
            buf[0] ^= 0xff;
        }
        Ok(())
    }

    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        let o = &self.observed;
        o.writes.fetch_add(1, Ordering::Relaxed);
        o.first_write_at
            .lock()
            .unwrap()
            .get_or_insert_with(Instant::now);
        let src = &self.sources[file_id][offset as usize..offset as usize + buf.len()];
        if src != buf {
            o.corrupt_writes.fetch_add(1, Ordering::Relaxed);
        }
        self.inner.pwrite_all(file_id, offset, buf)
    }

    fn remove_file(&self, file_id: usize, filename: &Path) -> anyhow::Result<()> {
        self.inner.remove_file(file_id, filename)
    }

    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()> {
        self.inner.remove_directory_if_empty(path)
    }

    fn ensure_file_length(&self, file_id: usize, length: u64) -> anyhow::Result<()> {
        self.inner.ensure_file_length(file_id, length)
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(CheckingStorage {
            inner: self.inner.take()?,
            sources: self.sources.clone(),
            observed: self.observed.clone(),
        }))
    }

    fn on_piece_completed(&self, piece: ValidPieceIndex) -> anyhow::Result<()> {
        self.observed.completed.lock().unwrap().push(piece.get());
        if self.observed.fail_completion.load(Ordering::Relaxed) {
            bail!("injected on_piece_completed failure");
        }
        self.inner.on_piece_completed(piece)
    }
}

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

struct Fixture {
    source: tempfile::TempDir,
    torrent: Bytes,
    peers: Vec<SocketAddr>,
    _servers: Vec<Arc<Session>>,
}

async fn fixture(server_ids: &[u8]) -> Fixture {
    setup_test_logging();
    let source = create_default_random_dir_with_torrents(NUM_FILES, FILE_LEN, Some("rqbit_sched"));
    let torrent = create_torrent(
        source.path(),
        crate::CreateTorrentOptions {
            piece_length: Some(PIECE_LEN),
            ..Default::default()
        },
        &BlockingSpawner::new(1),
    )
    .await
    .unwrap()
    .as_bytes()
    .unwrap();

    let mut peers = Vec::new();
    let mut servers = Vec::new();
    for &id in server_ids {
        let (s, addr) = start_server(torrent.clone(), source.path(), id, None)
            .await
            .unwrap();
        peers.push(addr);
        servers.push(s);
    }
    Fixture {
        source,
        torrent,
        peers,
        _servers: servers,
    }
}

/// A seeder. Odd `server_id`s inject faults (5% garbage chunks, 5% disconnects),
/// see `TestPeerMetadata`.
async fn start_server(
    torrent: Bytes,
    dir: &Path,
    server_id: u8,
    storage_factory: Option<BoxStorageFactory>,
) -> anyhow::Result<(Arc<Session>, SocketAddr)> {
    let mut peer_id = TestPeerMetadata {
        server_id,
        max_random_sleep_ms: 0,
    }
    .as_peer_id();
    // Upstream as_peer_id() overwrites its own "test" marker with random bytes, so
    // fault injection never activates. Restore the marker here (test-local fix).
    peer_id.0[15..19].copy_from_slice(b"test");
    assert_eq!(TestPeerMetadata::from_peer_id(peer_id).server_id, server_id);
    let session = Session::new_with_opts(
        std::env::temp_dir().join("does_not_exist"),
        SessionOptions {
            dht: None,
            peer_id: Some(peer_id),
            listen: Some(ListenerOptions {
                mode: ListenerMode::TcpOnly,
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
                storage_factory,
                ..Default::default()
            }),
        )
        .await?
        .into_handle()
        .context("into_handle")?;
    timeout(Duration::from_secs(30), async {
        let mut tick = interval(Duration::from_millis(50));
        loop {
            tick.tick().await;
            let live = h.with_state(|s| match s {
                crate::ManagedTorrentState::Initializing(_) => Ok(false),
                crate::ManagedTorrentState::Live(l) if l.is_finished() => Ok(true),
                crate::ManagedTorrentState::Error(e) => bail!("server error: {e:#}"),
                _ => bail!("server in unexpected state"),
            })?;
            if live {
                return Ok::<_, anyhow::Error>(());
            }
        }
    })
    .await??;
    let addr = session.listen_addr().context("listen_addr")?;
    Ok((session, addr))
}

struct Download {
    session: Arc<Session>,
    handle: ManagedTorrentHandle,
    out: tempfile::TempDir,
    observed: Arc<Observed>,
    elapsed: Duration,
}

async fn download(fx: &Fixture, scheduler: Arc<dyn PieceScheduler>) -> Download {
    let start = Instant::now();
    let d = start_download(fx, scheduler, Arc::new(Observed::default())).await;
    timeout(Duration::from_secs(120), d.handle.wait_until_completed())
        .await
        .expect("download timed out")
        .expect("download failed");
    Download {
        elapsed: start.elapsed(),
        ..d
    }
}

/// Adds the torrent to a fresh client session without waiting (`elapsed` is zero).
async fn start_download(
    fx: &Fixture,
    scheduler: Arc<dyn PieceScheduler>,
    observed: Arc<Observed>,
) -> Download {
    let out = tempfile::TempDir::with_prefix("rqbit_sched_client").unwrap();
    let session = Session::new_with_opts(
        out.path().to_owned(),
        SessionOptions {
            dht: None,
            disable_local_service_discovery: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let handle = session
        .add_torrent(
            AddTorrent::TorrentFileBytes(fx.torrent.clone()),
            Some(AddTorrentOptions {
                initial_peers: Some(fx.peers.clone()),
                output_folder: Some(out.path().to_str().unwrap().to_owned()),
                storage_factory: Some(
                    CheckingFactory {
                        source_dir: fx.source.path().to_owned(),
                        observed: observed.clone(),
                    }
                    .boxed(),
                ),
                scheduler: Some(scheduler),
                ..Default::default()
            }),
        )
        .await
        .unwrap()
        .into_handle()
        .unwrap();
    Download {
        session,
        handle,
        out,
        observed,
        elapsed: Duration::ZERO,
    }
}

impl Download {
    fn assert_identical(&self, fx: &Fixture) {
        for f in 0..NUM_FILES {
            let name = format!("{f}.data");
            let src = std::fs::read(fx.source.path().join(&name)).unwrap();
            let got = std::fs::read(self.out.path().join(&name)).unwrap();
            assert!(src == got, "{name} differs from source");
        }
    }

    fn rejected(&self) -> u64 {
        let live = self.handle.live().expect("torrent should be live");
        let g = live.lock_read("test rejected");
        g.get_pieces().unwrap().scheduler_rejected()
    }

    /// (connections, errors) summed over all peers we ever had.
    fn peer_counters(&self) -> (u32, u32) {
        let live = self.handle.live().expect("torrent should be live");
        let snap = live.per_peer_stats_snapshot(PeerStatsFilter {
            state: PeerStatsFilterState::All,
        });
        snap.peers.values().fold((0, 0), |(c, e), p| {
            (
                c + p.counters.connections + p.counters.incoming_connections,
                e + p.counters.errors,
            )
        })
    }

    /// Read through the public stats API.
    fn hash_failed(&self) -> u64 {
        let live = self.handle.stats().live.expect("torrent should be live");
        live.snapshot.hash_failed_pieces
    }

    fn completed(&self) -> Vec<u32> {
        self.observed.completed.lock().unwrap().clone()
    }
}

fn total_pieces() -> u32 {
    ((NUM_FILES * FILE_LEN) as u32).div_ceil(PIECE_LEN)
}

// ---------------------------------------------------------------------------
// Test schedulers
// ---------------------------------------------------------------------------

/// Always reserves the highest-index queued piece the peer has; records proposals.
#[derive(Default)]
struct Reverse {
    proposals: Mutex<Vec<u32>>,
}

impl PieceScheduler for Reverse {
    fn select(&self, ctx: &SchedulerContext<'_>) -> SchedulerDecision {
        match ctx
            .queued
            .iter()
            .filter(|p| (ctx.peer_has_piece)(**p))
            .max_by_key(|p| p.get())
        {
            Some(p) => {
                self.proposals.lock().unwrap().push(p.get());
                SchedulerDecision::Reserve(*p)
            }
            None => SchedulerDecision::Default,
        }
    }
}

/// Always proposes something invalid: steal a queued piece, or reserve an in-flight one.
#[derive(Default)]
struct AlwaysInvalid {
    calls: AtomicU64,
}

impl PieceScheduler for AlwaysInvalid {
    fn select(&self, ctx: &SchedulerContext<'_>) -> SchedulerDecision {
        let n = self.calls.fetch_add(1, Ordering::Relaxed);
        if let (true, Some((p, _, _))) = (n.is_multiple_of(2), ctx.inflight.iter().next()) {
            return SchedulerDecision::Reserve(p); // in flight → not queued → invalid
        }
        match ctx.queued.first() {
            Some(p) => SchedulerDecision::Steal(*p), // queued → not in flight → invalid
            None => SchedulerDecision::Default,
        }
    }
}

/// Returns Nothing for `pause` after its first call, then Default.
struct PauseThenDefault {
    pause: Duration,
    first_call: Mutex<Option<Instant>>,
    first_default: Mutex<Option<Instant>>,
    nothing_calls: AtomicU64,
}

impl PauseThenDefault {
    fn new(pause: Duration) -> Self {
        Self {
            pause,
            first_call: Mutex::new(None),
            first_default: Mutex::new(None),
            nothing_calls: AtomicU64::new(0),
        }
    }

    /// Time from the first select() to the first Default decision.
    fn resume_after(&self) -> Duration {
        let a = self.first_call.lock().unwrap().unwrap();
        let b = self.first_default.lock().unwrap().unwrap();
        b - a
    }
}

impl PieceScheduler for PauseThenDefault {
    fn select(&self, _ctx: &SchedulerContext<'_>) -> SchedulerDecision {
        let now = Instant::now();
        let first = *self.first_call.lock().unwrap().get_or_insert(now);
        if now - first < self.pause {
            self.nothing_calls.fetch_add(1, Ordering::Relaxed);
            return SchedulerDecision::Nothing;
        }
        self.first_default.lock().unwrap().get_or_insert(now);
        SchedulerDecision::Default
    }
}

// ---------------------------------------------------------------------------
// Tests (numbering follows the spike plan, section 7)
// ---------------------------------------------------------------------------

/// 10. DefaultScheduler downloads a byte-identical copy.
#[tokio::test(flavor = "multi_thread")]
async fn test_spike_e2e_default_scheduler_identical() {
    let fx = fixture(&[0, 2, 4, 6]).await;
    let d = download(&fx, Arc::new(DefaultScheduler)).await;
    d.assert_identical(&fx);
    assert_eq!(d.rejected(), 0);
    assert_eq!(d.observed.corrupt_writes.load(Ordering::Relaxed), 0);
    info!(elapsed = ?d.elapsed, "spike e2e default");
}

/// 11. A reverse scheduler really drives the reservation order.
#[tokio::test(flavor = "multi_thread")]
async fn test_spike_e2e_reverse_scheduler_drives_order() {
    let fx = fixture(&[0, 2, 4, 6]).await;
    let s = Arc::new(Reverse::default());
    let d = download(&fx, s.clone()).await;
    d.assert_identical(&fx);
    // Every proposal was accepted, so the reservation order is the proposal order.
    assert_eq!(d.rejected(), 0);
    let proposals = s.proposals.lock().unwrap().clone();
    let total = total_pieces();
    assert_eq!(proposals.first(), Some(&(total - 1)));
    assert!(
        proposals.windows(2).all(|w| w[0] > w[1]),
        "with healthy seeders, reservations must be strictly descending"
    );
    info!(proposals = proposals.len(), "spike e2e reverse");
    drop(d);

    // The effect is visible in what completes first. With one seeder this holds by
    // construction: a peer keeps at most DEFAULT_PEER_REQUEST_WINDOW (128) chunks = 64 pieces
    // in flight, so before the 10th completion only pieces >= total - 64 - 9 are reserved.
    // With 4 seeders it does not: 4 x 64 >= total, so if they connect at about the same
    // time (e.g. under load) the whole torrent is reserved in 4 descending blocks before
    // anything completes, and each block's top piece completes in parallel.
    let fx = fixture(&[0]).await;
    let d = download(&fx, Arc::new(Reverse::default())).await;
    d.assert_identical(&fx);
    let completed = d.completed();
    let first10 = &completed[..10];
    assert!(
        first10.iter().all(|&p| p >= total / 2),
        "first completed pieces should be from the top half: {first10:?}"
    );
}

/// 12. Invalid decisions are rejected and do not corrupt the download.
#[tokio::test(flavor = "multi_thread")]
async fn test_spike_e2e_invalid_decisions_harmless() {
    let fx = fixture(&[0, 2, 4, 6]).await;
    let s = Arc::new(AlwaysInvalid::default());
    let d = download(&fx, s.clone()).await;
    d.assert_identical(&fx);
    let rejected = d.rejected();
    assert!(rejected > 0);
    info!(
        rejected,
        calls = s.calls.load(Ordering::Relaxed),
        "spike e2e invalid"
    );
}

/// 13. Corrupted pieces are caught by the (unchanged) hash check and re-downloaded,
/// while a custom scheduler is active.
#[tokio::test(flavor = "multi_thread")]
async fn test_spike_e2e_hash_verification_with_scheduler() {
    // Fault injection is probabilistic and a download takes well under a second, so a
    // single attempt may see no failed hash check. Every attempt is fully verified; we stop
    // at the first attempt in which the hash-fail counter moved. The deterministic
    // counter test is test_e3_hash_fail_counter_deterministic.
    for attempt in 1..=10 {
        // Odd ids send garbage for 5% of chunks; even ids keep the download completable.
        let fx = fixture(&[1, 3, 5, 7, 0, 2]).await;
        let d = download(&fx, Arc::new(Reverse::default())).await;
        d.assert_identical(&fx);
        let completed = d.completed();
        let mut uniq = completed.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(uniq.len() as u32, total_pieces(), "every piece verified");
        assert_eq!(completed.len(), uniq.len(), "no piece completed twice");
        let corrupt = d.observed.corrupt_writes.load(Ordering::Relaxed);
        let writes = d.observed.writes.load(Ordering::Relaxed);
        let hash_failed = d.hash_failed();
        println!(
            "SPIKE_OBSERVATION hash attempt={attempt} corrupt_writes={corrupt} writes={writes} hash_failed={hash_failed}"
        );
        // A failed check needs a corrupt block in storage. The converse does not hold: a
        // corrupt block can be overwritten by a stealing peer before its piece completes.
        assert!(hash_failed == 0 || corrupt > 0);
        if hash_failed > 0 {
            return;
        }
    }
    panic!("no hash check failed in 10 attempts; the hash path was not exercised");
}

/// 14. Nothing for 3s (< 10s peer read timeout): same connection, no errors, resumes.
#[tokio::test(flavor = "multi_thread")]
async fn test_spike_e2e_nothing_3s_keeps_connection() {
    let fx = fixture(&[0]).await;
    let s = Arc::new(PauseThenDefault::new(Duration::from_secs(3)));
    let d = download(&fx, s.clone()).await;
    d.assert_identical(&fx);
    let (connections, errors) = d.peer_counters();
    let resume = s.resume_after();
    info!(
        connections,
        errors,
        ?resume,
        nothing_calls = s.nothing_calls.load(Ordering::Relaxed),
        elapsed = ?d.elapsed,
        "spike e2e nothing 3s"
    );
    assert_eq!(connections, 1, "the same single connection must be kept");
    assert_eq!(errors, 0);
    // Requester retries at most every 5s: first Default within pause + 5s + 1s margin.
    assert!(resume <= Duration::from_secs(9), "resumed after {resume:?}");
    assert!(s.nothing_calls.load(Ordering::Relaxed) >= 1);
}

/// 15. Nothing for 15s (> 10s peer read timeout): documents the timeout behavior and
/// checks that downloading still resumes and completes.
#[tokio::test(flavor = "multi_thread")]
async fn test_spike_e2e_nothing_15s_documents_timeout() {
    let fx = fixture(&[0]).await;
    let s = Arc::new(PauseThenDefault::new(Duration::from_secs(15)));
    let d = download(&fx, s.clone()).await;
    d.assert_identical(&fx);
    let (connections, errors) = d.peer_counters();
    let resume = s.resume_after();
    // Observed behavior is reported, not asserted: see the spike report.
    println!(
        "SPIKE_OBSERVATION nothing_15s: connections={connections} errors={errors} \
         resume_after={resume:?} nothing_calls={} total={:?}",
        s.nothing_calls.load(Ordering::Relaxed),
        d.elapsed
    );
    assert!(resume >= Duration::from_secs(15));
    drop(d.session);
}

// ---------------------------------------------------------------------------
// E3 engine hardening (LocalTorrent)
// ---------------------------------------------------------------------------

/// A storage error in on_piece_completed() puts the torrent into the error state, with
/// the storage message preserved, and nothing is reported as completed.
#[tokio::test(flavor = "multi_thread")]
async fn test_e3_on_piece_completed_error_is_fatal() {
    // One seeder: pieces complete one at a time on one peer task, so exactly one
    // on_piece_completed() call happens before the torrent stops.
    let fx = fixture(&[0]).await;
    let observed = Arc::new(Observed::default());
    observed.fail_completion.store(true, Ordering::Relaxed);
    let d = start_download(&fx, Arc::new(DefaultScheduler), observed.clone()).await;

    let stats = timeout(Duration::from_secs(30), async {
        loop {
            let stats = d.handle.stats();
            if matches!(stats.state, TorrentStatsState::Error) {
                return stats;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("torrent did not enter the error state");

    let error = stats.error.as_deref().unwrap_or_default();
    assert!(
        error.contains("injected on_piece_completed failure"),
        "storage error not preserved: {error}"
    );
    assert!(!stats.finished);
    assert_eq!(stats.progress_bytes, 0);
    assert!(stats.live.is_none());
    assert!(d.handle.live().is_none());
    assert!(d.handle.wait_until_completed().await.is_err());
    assert_eq!(observed.completed.lock().unwrap().len(), 1);
}

/// One corrupted block served by the only seeder: exactly one failed hash check is
/// counted in the public stats, and the piece is downloaded again.
#[tokio::test(flavor = "multi_thread")]
async fn test_e3_hash_fail_counter_deterministic() {
    let mut fx = fixture(&[]).await;
    let seeder = Arc::new(Observed::default());
    let (s, addr) = start_server(
        fx.torrent.clone(),
        fx.source.path(),
        0,
        Some(
            CheckingFactory {
                source_dir: fx.source.path().to_owned(),
                observed: seeder.clone(),
            }
            .boxed(),
        ),
    )
    .await
    .unwrap();
    fx.peers.push(addr);
    fx._servers.push(s);
    // Armed only now, so the seeder's own initial check reads clean data. With a single
    // peer no other peer can steal (and overwrite) the corrupted piece.
    seeder.corrupt_next_read.store(true, Ordering::Relaxed);

    // Includes the upstream reconnect backoff (>= 10 s) after the bogus-peer disconnect.
    let d = download(&fx, Arc::new(DefaultScheduler)).await;
    d.assert_identical(&fx);
    assert!(
        !seeder.corrupt_next_read.load(Ordering::Relaxed),
        "fault was not injected"
    );
    assert_eq!(d.hash_failed(), 1);
    assert_eq!(d.observed.corrupt_writes.load(Ordering::Relaxed), 1);
    let (_, errors) = d.peer_counters();
    assert!(errors >= 1, "the seeder should have been dropped as bogus");
}

/// Panics once in select(), on the peer task, while that peer holds an in-flight piece.
#[derive(Default)]
struct PanicOnceWithInflight {
    panicked: AtomicBool,
}

impl PieceScheduler for PanicOnceWithInflight {
    fn select(&self, ctx: &SchedulerContext<'_>) -> SchedulerDecision {
        let owns_inflight = ctx.inflight.iter().any(|(_, peer, _)| peer == ctx.peer);
        if owns_inflight && !self.panicked.swap(true, Ordering::Relaxed) {
            panic!("injected scheduler panic");
        }
        SchedulerDecision::Default
    }
}

/// A panicking peer task must not leak its reservations or its live peer entry: with a
/// single seeder the download can only finish if the peer is cleaned up and reconnected.
#[tokio::test(flavor = "multi_thread")]
async fn test_e3_peer_task_panic_cleans_up() {
    let fx = fixture(&[0]).await;
    let s = Arc::new(PanicOnceWithInflight::default());
    // Includes the upstream reconnect backoff (>= 10 s).
    let d = download(&fx, s.clone()).await;
    d.assert_identical(&fx);
    assert!(s.panicked.load(Ordering::Relaxed));
    let (connections, errors) = d.peer_counters();
    assert!(connections >= 2, "the peer should have been reconnected");
    assert!(errors >= 1, "the panic should count as a peer error");
}

// ---------------------------------------------------------------------------
// E6 fastresume without session persistence (LocalTorrent)
// ---------------------------------------------------------------------------

/// A client session with fastresume bitfields in `bitv_dir`, downloading into `out`, and
/// waits until the torrent is complete. Without `peers` only local data can complete it.
async fn resume_client(
    fx: &Fixture,
    out: &Path,
    bitv_dir: &Path,
    peers: bool,
    observed: Arc<Observed>,
) -> (Arc<Session>, ManagedTorrentHandle) {
    let session = Session::new_with_opts(
        out.to_owned(),
        SessionOptions {
            dht: None,
            disable_local_service_discovery: true,
            fastresume: true,
            bitv_factory: Some(Arc::new(
                crate::FileBitVFactory::new(bitv_dir.to_owned()).unwrap(),
            )),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let handle = session
        .add_torrent(
            AddTorrent::TorrentFileBytes(fx.torrent.clone()),
            Some(AddTorrentOptions {
                overwrite: true,
                initial_peers: peers.then(|| fx.peers.clone()),
                output_folder: Some(out.to_str().unwrap().to_owned()),
                storage_factory: Some(
                    CheckingFactory {
                        source_dir: fx.source.path().to_owned(),
                        observed,
                    }
                    .boxed(),
                ),
                ..Default::default()
            }),
        )
        .await
        .unwrap()
        .into_handle()
        .unwrap();
    timeout(Duration::from_secs(60), handle.wait_until_completed())
        .await
        .expect("download timed out")
        .expect("download failed");
    (session, handle)
}

/// Pauses (the live bitfield gets its final flush) and stops the session.
async fn stop_client(session: Arc<Session>, handle: ManagedTorrentHandle) {
    session.pause(&handle).await.unwrap();
    session.stop().await;
}

fn bitv_path(fx: &Fixture, bitv_dir: &Path) -> PathBuf {
    let info = crate::torrent_from_bytes(&fx.torrent).unwrap();
    bitv_dir.join(format!("{}.bitv", info.info_hash.as_string()))
}

/// Waits until the bitfield file claims every piece (it is flushed asynchronously).
async fn wait_bitv_complete(fx: &Fixture, bitv_dir: &Path) {
    let path = bitv_path(fx, bitv_dir);
    let n = total_pieces() as usize;
    let nbytes = n.div_ceil(8);
    timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(b) = std::fs::read(&path)
                && b.len() == nbytes + 20
                && b[..nbytes].iter().map(|x| x.count_ones()).sum::<u32>() == n as u32
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("bitfield never flushed as complete");
}

fn assert_identical_dir(fx: &Fixture, out: &Path) {
    for f in 0..NUM_FILES {
        let name = format!("{f}.data");
        let src = std::fs::read(fx.source.path().join(&name)).unwrap();
        let got = std::fs::read(out.join(&name)).unwrap();
        assert!(src == got, "{name} differs from source");
    }
}

/// A full check reads every piece at least once. A fastresume validation reads at most
/// 2 pieces per file plus 64 sampled ones, each spanning at most 2 files: fewer reads.
fn full_check_reads() -> u64 {
    total_pieces() as u64
}
const _: () =
    assert!(2 * (2 * NUM_FILES as u64 + 64) < (NUM_FILES * FILE_LEN) as u64 / PIECE_LEN as u64);

/// (a) + (d): download, stop, restart with the same bitfield folder: the torrent is
/// complete from local data without a full re-check. Every piece reached the storage's
/// on_piece_completed() (where the filesystem storage fsyncs) exactly once.
#[tokio::test(flavor = "multi_thread")]
async fn test_e6_fastresume_round_trip() {
    let fx = fixture(&[0]).await;
    let out = tempfile::TempDir::with_prefix("rqbit_e6_out").unwrap();
    let bitv = tempfile::TempDir::with_prefix("rqbit_e6_bitv").unwrap();

    let first = Arc::new(Observed::default());
    let (s, h) = resume_client(&fx, out.path(), bitv.path(), true, first.clone()).await;
    let mut completed = first.completed.lock().unwrap().clone();
    completed.sort_unstable();
    assert_eq!(completed, (0..total_pieces()).collect::<Vec<_>>());
    assert!(
        first.reads.load(Ordering::Relaxed) >= full_check_reads(),
        "first start runs a full check (nothing to resume from)"
    );
    stop_client(s, h).await;
    wait_bitv_complete(&fx, bitv.path()).await;

    let second = Arc::new(Observed::default());
    let (s, h) = resume_client(&fx, out.path(), bitv.path(), false, second.clone()).await;
    let reads = second.reads.load(Ordering::Relaxed);
    assert!(
        reads < full_check_reads(),
        "full re-check ran: {reads} reads"
    );
    assert_eq!(second.writes.load(Ordering::Relaxed), 0);
    assert!(h.stats().finished);
    assert_identical_dir(&fx, out.path());
    stop_client(s, h).await;
}

/// (b): a short, corrupt or wrong-sized bitfield is never trusted: full check, data correct.
#[tokio::test(flavor = "multi_thread")]
async fn test_e6_bad_bitfield_means_full_check() {
    use sha1w::ISha1;

    let fx = fixture(&[0]).await;
    let out = tempfile::TempDir::with_prefix("rqbit_e6_out").unwrap();
    let bitv = tempfile::TempDir::with_prefix("rqbit_e6_bitv").unwrap();
    let (s, h) = resume_client(&fx, out.path(), bitv.path(), true, Default::default()).await;
    stop_client(s, h).await;

    let nbytes = (total_pieces() as usize).div_ceil(8);
    let all_ones = vec![0xffu8; nbytes];
    let checksummed = |bits: &[u8]| {
        let mut h = sha1w::Sha1::new();
        h.update(bits);
        [bits, &h.finish()].concat()
    };
    let mut bad_sum = checksummed(&all_ones);
    *bad_sum.last_mut().unwrap() ^= 1;
    let cases: [(&str, Vec<u8>); 4] = [
        ("empty", vec![]),
        ("short", all_ones[..nbytes / 2].to_vec()),
        ("bad checksum", bad_sum),
        // A valid file for a torrent of another size: caught by the piece-count check.
        ("wrong length", checksummed(&all_ones[..nbytes - 1])),
    ];
    for (name, content) in cases {
        // A fresh folder per case: no flusher of an earlier session can rewrite the file.
        let dir = tempfile::TempDir::with_prefix("rqbit_e6_bad").unwrap();
        std::fs::write(bitv_path(&fx, dir.path()), &content).unwrap();
        let observed = Arc::new(Observed::default());
        let (s, h) = resume_client(&fx, out.path(), dir.path(), false, observed.clone()).await;
        let reads = observed.reads.load(Ordering::Relaxed);
        assert!(
            reads >= full_check_reads(),
            "{name}: bitfield trusted, {reads} reads"
        );
        assert!(h.stats().finished, "{name}");
        assert_identical_dir(&fx, out.path());
        stop_client(s, h).await;
        wait_bitv_complete(&fx, dir.path()).await; // replaced by a valid one
    }
}

/// (c): data changed while stopped is not reported as had; the client re-downloads it.
/// Truncating the last file (only its last claimed piece sees it: no other file starts
/// there), deletion (first claimed piece) and one flipped byte in a first piece (a hash
/// mismatch, which upstream ignored).
#[tokio::test(flavor = "multi_thread")]
async fn test_e6_data_changed_while_stopped() {
    let fx = fixture(&[0]).await;
    let out = tempfile::TempDir::with_prefix("rqbit_e6_out").unwrap();
    let bitv = tempfile::TempDir::with_prefix("rqbit_e6_bitv").unwrap();
    let (s, h) = resume_client(&fx, out.path(), bitv.path(), true, Default::default()).await;
    stop_client(s, h).await;

    let damage: [(_, fn(&Path)); 3] = [
        ("truncated by 1 byte", |p| {
            let f = std::fs::OpenOptions::new()
                .write(true)
                .open(p.join("3.data"))
                .unwrap();
            f.set_len(FILE_LEN as u64 - 1).unwrap();
        }),
        ("deleted", |p| {
            std::fs::remove_file(p.join("1.data")).unwrap()
        }),
        ("byte flipped in first piece", |p| {
            let path = p.join("3.data");
            let mut b = std::fs::read(&path).unwrap();
            b[10] ^= 0xff;
            std::fs::write(&path, b).unwrap();
        }),
    ];
    for (name, damage) in damage {
        wait_bitv_complete(&fx, bitv.path()).await;
        damage(out.path());
        let observed = Arc::new(Observed::default());
        let (s, h) = resume_client(&fx, out.path(), bitv.path(), true, observed.clone()).await;
        let reads = observed.reads.load(Ordering::Relaxed);
        assert!(
            reads >= full_check_reads(),
            "{name}: bitfield trusted, {reads} reads"
        );
        assert!(
            observed.writes.load(Ordering::Relaxed) > 0,
            "{name}: nothing re-downloaded"
        );
        assert_eq!(observed.corrupt_writes.load(Ordering::Relaxed), 0);
        assert_identical_dir(&fx, out.path());
        stop_client(s, h).await;
    }
}

/// LocalTorrent E6: a full check syncs every file it found data in (one
/// `on_piece_completed` per file, on its first piece) before the result is stored, and a
/// failed sync fails the torrent.
#[tokio::test(flavor = "multi_thread")]
async fn test_e6_full_check_syncs_claimed_files() {
    let fx = fixture(&[]).await;
    let seed = |fail: bool| {
        let observed = Arc::new(Observed::default());
        observed.fail_completion.store(fail, Ordering::Relaxed);
        let factory = CheckingFactory {
            source_dir: fx.source.path().to_owned(),
            observed: observed.clone(),
        };
        let fut = start_server(
            fx.torrent.clone(),
            fx.source.path(),
            0,
            Some(factory.boxed()),
        );
        async move { (fut.await, observed) }
    };

    let (res, observed) = seed(false).await;
    res.unwrap();
    let first_pieces: Vec<u32> = (0..NUM_FILES)
        .map(|f| (f * FILE_LEN / PIECE_LEN as usize) as u32)
        .collect();
    assert_eq!(*observed.completed.lock().unwrap(), first_pieces);

    let (res, _) = seed(true).await;
    let e = format!("{:#}", res.err().expect("sync failure ignored"));
    assert!(e.contains("injected on_piece_completed failure"), "{e}");
}
