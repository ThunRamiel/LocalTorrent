//! BitTorrent Core: the `Engine` facade over one librqbit `Session` (contracts.md §3, §4, §6, §8, §11).
//!
//! librqbit's per-session `usize` ids never leave this module. Every mutating command holds
//! `cmd`, so commands, magnet installs and shutdown never interleave. Events are emitted while
//! holding `state`, which keeps `seq` consistent with `list_with_seq`.
//!
//! Persistence (E6): SQLite (`storage::Store`) is the single source of truth for which torrents
//! exist and their desired state. Lock order is `state` -> `store`; the store is never held
//! across an `.await`. Have-bitfields live in `<data_dir>\fastresume` (vendored `FileBitVFactory`).

mod input;
mod net;
mod paths;
mod queue;
mod security;
mod settings;

use std::{
    collections::{HashMap, HashSet},
    io,
    net::IpAddr,
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, FileBitVFactory, ListenerMode,
    ListenerOptions, ManagedTorrent, ManagedTorrentState, Session, SessionOptions, TorrentStats,
    TorrentStatsState, api::TorrentIdOrHash, dht::DhtPersistenceConfig, limits::LimitsConfig,
};
use tokio::{sync::broadcast, task::JoinHandle};

use crate::{
    api::{
        AddOptions, AddSource, CoreError, EngineConfig, EngineError, EngineEvent, EventKind,
        FileEntry, FileIndex, Limits, NetInterface, NetworkError, NetworkStatus, PeerInfo,
        SessionRates, Settings, SettingsPatch, SettingsUpdate, StatsEntry, StorageError,
        TorrentDetails, TorrentId, TorrentOptions, TorrentState, TorrentSummary, Verdict,
    },
    storage::{DesiredState, Store, StoredTorrent},
};

use input::{ParsedTorrent, parse_magnet, parse_torrent};
use paths::Layout;

/// Events buffered per subscriber before it gets `Lagged` (the adapter then emits `resync`).
const EVENT_BUFFER: usize = 1024;
/// Every n-th stats tick carries all torrents (§6).
const FULL_TICK_EVERY: u64 = 10;
/// Ratio counters are written every n-th tick (30 s, §11), and on pause and shutdown.
const TRANSFER_FLUSH_EVERY: u64 = 30;
/// After the session is dropped, each torrent's bitfield flusher writes one small file
/// (bits + SHA-1, fsync, rename). librqbit offers no way to await it, so shutdown waits this
/// long. Missing it never corrupts anything: the older bitfield only claims fewer pieces, which
/// are downloaded again.
const BITFIELD_FLUSH_GRACE: Duration = Duration::from_millis(500);
/// How often the kill-switch watchdog checks the bound interface (§12).
const WATCHDOG_EVERY: Duration = Duration::from_secs(2);
const DOWN: &str = "network.interface_down";

/// Fastresume (§8 item 3) may be on only while the kill test (tests/kill.rs) passes. It was off
/// until the vendor fix for bitvec `last_one()` overflowing on an all-zero bitfield (VENDOR.md).
pub const FASTRESUME: bool = true;

pub type EventReceiver = broadcast::Receiver<EngineEvent>;

/// `notice` parameters (§6).
type Params = std::collections::BTreeMap<&'static str, String>;

fn iface(name: &str) -> Params {
    Params::from([("interface", name.to_owned())])
}

fn with_iface(e: &EngineError, name: &str) -> Params {
    let mut p = e.params();
    p.insert("interface", name.to_owned());
    p
}

struct Meta {
    bytes: Vec<u8>,
    layout: Layout,
}

/// Lifetime transfer accounting (§11). librqbit's counters restart at 0 with every live
/// session (a new `TorrentStateLive`); a new session is detected by its address and by
/// explicit `restart()` calls wherever we end one (pause, forget, shutdown).
#[derive(Default)]
struct Transfer {
    live: usize,
    up: u64,
    down: u64,
    pending_up: u64,
    pending_down: u64,
    /// Lifetime totals: the stored counters plus every delta since (§13 ratio).
    total_up: u64,
    total_down: u64,
    /// Lifetime seeding time; `pending_seed_ms` is not yet written to the DB.
    seeding_ms: u64,
    pending_seed_ms: u64,
}

impl Transfer {
    fn account(&mut self, h: &ManagedTorrent) {
        let Some(live) = h.live() else {
            self.restart();
            return;
        };
        let ptr = Arc::as_ptr(&live) as usize;
        if ptr != self.live {
            self.restart();
            self.live = ptr;
        }
        let s = live.stats_snapshot();
        let (du, dd) = (
            s.uploaded_bytes.saturating_sub(self.up),
            s.fetched_bytes.saturating_sub(self.down),
        );
        self.pending_up += du;
        self.pending_down += dd;
        self.total_up = self.total_up.saturating_add(du);
        self.total_down = self.total_down.saturating_add(dd);
        self.up = self.up.max(s.uploaded_bytes);
        self.down = self.down.max(s.fetched_bytes);
    }

    fn restart(&mut self) {
        self.live = 0;
        self.up = 0;
        self.down = 0;
    }
}

struct Entry {
    name: String,
    save_path: PathBuf,
    opts: AddOptions,
    /// Clean magnet for (re)resolution; `None` for torrent files.
    magnet: Option<String>,
    /// Known once the torrent file is parsed or the magnet resolved. `Arc` so an install can
    /// use it across an await without taking it out of the entry.
    meta: Option<Arc<Meta>>,
    /// True once a librqbit add of this layout succeeded: the files on disk are ours.
    /// `remove(delete_files)` deletes only then, and retries and restores may overwrite them.
    owns_files: bool,
    /// A (re)install into librqbit is running; shown as `Checking` instead of a stale state.
    installing: bool,
    /// The librqbit torrent; `None` while pending or after a core-detected failure.
    rq: Option<(usize, Arc<ManagedTorrent>)>,
    /// Running magnet resolution.
    task: Option<JoinHandle<()>>,
    /// Desired state. Also reconciles a librqbit quirk: resume during a paused initial
    /// check still ends in `Paused`.
    paused: bool,
    /// Seeding goal reached, or restored with `desired_state='completed'`: kept paused and
    /// shown as `Completed`.
    completed: bool,
    /// Wants to run but has no queue slot: librqbit paused, shown as `Queued` (§4).
    queued: bool,
    queue_pos: u32,
    options: TorrentOptions,
    /// Core-detected failure (code, detail) while `rq` is `None`.
    failure: Option<(&'static str, String)>,
    added_at: i64,
    completed_at: Option<i64>,
    transfer: Transfer,
    last_state: TorrentState,
    last_stats: Option<StatsEntry>,
    /// Queued or running DeepGuard scan (E8).
    scan_task: Option<JoinHandle<()>>,
    /// Verdict of the last scan; `None` = never scanned.
    verdict: Option<Verdict>,
    /// The last scan did not cover everything (`deepguard::partial_scan`).
    scan_partial: bool,
}

impl Entry {
    fn new(name: String, save_path: PathBuf, opts: AddOptions, added_at: i64) -> Self {
        Self {
            name,
            save_path,
            paused: opts.paused,
            opts,
            magnet: None,
            meta: None,
            owns_files: false,
            installing: false,
            rq: None,
            task: None,
            completed: false,
            queued: false,
            queue_pos: 0,
            options: TorrentOptions::default(),
            failure: None,
            added_at,
            completed_at: None,
            transfer: Transfer::default(),
            last_state: TorrentState::FetchingMetadata,
            last_stats: None,
            scan_task: None,
            verdict: None,
            scan_partial: false,
        }
    }

    fn desired(&self) -> DesiredState {
        match (self.completed, self.paused) {
            (true, _) => DesiredState::Completed,
            (false, true) => DesiredState::Paused,
            (false, false) => DesiredState::Running,
        }
    }

    fn stored(&self, id: &TorrentId) -> StoredTorrent {
        StoredTorrent {
            id: id.clone(),
            name: self.name.clone(),
            metainfo: self.meta.as_ref().map(|m| m.bytes.clone()),
            magnet: self.magnet.clone(),
            save_path: self.save_path.clone(),
            desired_state: self.desired(),
            only_files: self.opts.files.clone(),
            owns_files: self.owns_files,
            added_at: self.added_at,
            completed_at: self.completed_at,
            uploaded: 0,
            downloaded: 0,
            queue_pos: Some(self.queue_pos),
            seed_ratio: self.options.seed_ratio,
            seed_minutes: self.options.seed_minutes,
            seeding_secs: 0,
        }
    }
}

struct Observed {
    state: TorrentState,
    detail: Option<String>,
    stats: Option<TorrentStats>,
}

#[derive(Default)]
struct State {
    torrents: HashMap<TorrentId, Entry>,
}

impl State {
    /// End of the queue.
    fn next_queue_pos(&self) -> u32 {
        self.torrents
            .values()
            .map(|e| e.queue_pos + 1)
            .max()
            .unwrap_or(0)
    }
}

/// P2P-blocked detection state (§12.1).
#[derive(Default)]
struct P2pWatch {
    window: Option<P2pWindow>,
    /// `NetworkStatus::p2p_reachable`.
    reachable: Option<bool>,
    /// `network.p2p_blocked` was sent and no `network.p2p_ok` followed yet.
    warned: bool,
    /// (session, trackers_ok, connects_ok) at the last tick with nothing active: a new window
    /// counts from there, so a success between that tick and its first one is not lost. Another
    /// session (or none seen yet) means from 0.
    idle: (usize, u64, u64),
}

/// One watch window: from the moment a torrent became active (start or resume) on one session.
struct P2pWindow {
    since: Instant,
    /// `Arc::as_ptr` of the session the counters belong to (a new session restarts them at 0).
    session: usize,
    trackers_ok: u64,
    connects_ok: u64,
    /// Something answered in this window; nothing more to check until the window restarts.
    proven: bool,
}

/// Cumulative per-session counters: tracker announces answered, outgoing TCP/uTP connects made.
fn p2p_counters(s: &Session) -> (u64, u64) {
    let c = s.stats_snapshot().connections;
    let connects = [c.tcp, c.utp, c.socks]
        .iter()
        .map(|f| f.v4.successes + f.v6.successes)
        .sum();
    (s.tracker_announces_ok(), connects)
}

/// A DHT node answered one of our queries in the last 15 minutes (BEP 5 "good" node). Nodes
/// loaded from `dht.json` start unknown, so a stale routing table does not count.
fn dht_answered(s: &Session) -> bool {
    let now = Instant::now();
    s.get_dht().is_some_and(|d| {
        d.with_routing_tables(|v4, v6| {
            v4.iter()
                .chain(v6.iter())
                .any(|n| matches!(n.status(now), librqbit::dht::NodeStatus::Good))
        })
    })
}

pub struct Engine {
    me: Weak<Engine>,
    /// `None` after shutdown: dropping it drops librqbit's torrents and their bitfields.
    session: Mutex<Option<Arc<Session>>>,
    /// `None` after shutdown (the DB is closed).
    store: Mutex<Option<Store>>,
    cfg: EngineConfig,
    settings: Mutex<Settings>,
    state: Mutex<State>,
    cmd: tokio::sync::Mutex<()>,
    events: broadcast::Sender<EngineEvent>,
    seq: AtomicU64,
    closed: AtomicBool,
    sampler: Mutex<Option<JoinHandle<()>>>,
    watchdog: Mutex<Option<JoinHandle<()>>>,
    /// Startup notices (level, code), sent once someone subscribes (start runs before any).
    startup_notices: Mutex<Vec<(&'static str, &'static str, Params)>>,
    /// `Settings::network.bind_interface` as read at start (binding applies on next start).
    bind_interface: Option<String>,
    /// The address the current session is bound to.
    bound_ip: Mutex<Option<IpAddr>>,
    /// Bounds concurrent DeepGuard scans (`security::SCAN_SLOTS`).
    scan_slots: Arc<tokio::sync::Semaphore>,
    /// P2P-blocked detection (§12.1).
    p2p: Mutex<P2pWatch>,
}

/// Maps a librqbit error to our catalog by finding the OS error in the chain (§7).
fn map_err(e: &anyhow::Error) -> EngineError {
    match e.chain().find_map(|c| c.downcast_ref::<io::Error>()) {
        Some(io) => StorageError::from(io).into(),
        None => CoreError::Engine(format!("{e:#}")).into(),
    }
}

fn invalid(field: &'static str, reason: impl Into<String>) -> EngineError {
    EngineError::InvalidInput {
        field,
        reason: reason.into(),
    }
}

fn shut_down() -> EngineError {
    CoreError::Engine("engine is shut down".into()).into()
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn rq_id(e: &Entry) -> Option<usize> {
    e.rq.as_ref().map(|(i, _)| *i)
}

impl Engine {
    /// Opens the DB, starts one librqbit session on the current Tokio runtime and restores the
    /// stored torrents before returning, so the first `list()` already shows them.
    ///
    /// With `network.bind_interface` set and its address missing (or the bind failing) the engine
    /// starts *offline*: no librqbit session exists, so no torrent traffic is possible (fail
    /// closed, §12). Torrents show `Error(network.interface_down)` (paused ones `Paused`), and the
    /// watchdog creates the session once the address appears.
    pub async fn start(cfg: EngineConfig) -> Result<Arc<Engine>, EngineError> {
        let store = Store::open(&cfg.data_dir.join("localtorrent.db"))?;
        let s = store
            .load_settings(&cfg.settings)?
            .unwrap_or_else(|| cfg.settings.clone());
        // The default folder is ours to create; the UI also sends it as an explicit save_path.
        // A failure (e.g. Downloads redirected to an offline drive) must not stop the app:
        // the add-time save_path check reports it to the user instead.
        if let Err(e) = std::fs::create_dir_all(&s.download_dir) {
            tracing::warn!(dir = %s.download_dir.display(), "cannot create download folder: {e}");
        }
        remove_bitfield_temps(&cfg.data_dir.join("fastresume"));
        let mut notices = Vec::new();
        let bind_interface = s.network.bind_interface.clone();
        let (session, bound_ip) = match &bind_interface {
            None => (Some(new_session(&cfg, &s, None).await?), None),
            Some(name) => match resolve_bind(&cfg, name) {
                None => {
                    tracing::warn!(interface = %name, "bind interface has no address; offline");
                    notices.push(("error", DOWN, iface(name)));
                    (None, None)
                }
                Some(ip) => match new_session(&cfg, &s, Some(ip)).await {
                    Ok(session) => (Some(session), Some(ip)),
                    Err(e) => {
                        tracing::warn!(interface = %name, %ip, "binding failed; offline: {e}");
                        notices.push(("error", e.code(), with_iface(&e, name)));
                        (None, None)
                    }
                },
            },
        };
        // A broken row makes the whole list fail (Store reports instead of skipping). Starting
        // with no torrents keeps the app usable; the rows stay untouched in the DB.
        let stored = match store.torrents() {
            Ok(t) => t,
            Err(e) => {
                tracing::error!("cannot load stored torrents, starting with none: {e}");
                notices.push(("error", e.code(), e.params()));
                Vec::new()
            }
        };
        let engine = Arc::new_cyclic(|me| Engine {
            me: me.clone(),
            session: Mutex::new(session),
            store: Mutex::new(Some(store)),
            cfg,
            settings: Mutex::new(s),
            state: Mutex::default(),
            cmd: tokio::sync::Mutex::new(()),
            events: broadcast::channel(EVENT_BUFFER).0,
            seq: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            sampler: Mutex::default(),
            watchdog: Mutex::default(),
            startup_notices: Mutex::new(notices),
            bind_interface,
            bound_ip: Mutex::new(bound_ip),
            scan_slots: Arc::new(tokio::sync::Semaphore::new(security::SCAN_SLOTS)),
            p2p: Mutex::default(),
        });
        // Before any torrent is back in librqbit, which would reopen the files.
        engine.reconcile_quarantine().await;
        let mut next_pos = 0;
        for mut t in stored {
            // Rows from before E7 have no position: keep their (added_at) order.
            let pos = *t.queue_pos.get_or_insert(next_pos);
            next_pos = next_pos.max(pos + 1);
            engine.restore(t).await;
        }
        {
            let _cmd = engine.cmd.lock().await;
            engine.enforce().await;
        }
        *lock(&engine.sampler) = Some(tokio::spawn(sampler(Arc::downgrade(&engine))));
        if engine.bind_interface.is_some() {
            *lock(&engine.watchdog) = Some(tokio::spawn(watchdog(Arc::downgrade(&engine))));
        }
        Ok(engine)
    }

    /// Re-adds one stored torrent (§8 item 6, §11). Failures become an `Error` state.
    async fn restore(&self, t: StoredTorrent) {
        let opts = AddOptions {
            save_path: Some(t.save_path.clone()),
            paused: t.desired_state != DesiredState::Running,
            files: t.only_files.clone(),
            // Never adopt files we do not own; our own are reused via `owns_files` (§8 item 6).
            use_existing_files: false,
            initial_peers: self.cfg.initial_peers.clone(),
        };
        let mut e = Entry::new(t.name.clone(), t.save_path.clone(), opts, t.added_at);
        e.owns_files = t.owns_files;
        e.completed = t.desired_state == DesiredState::Completed;
        e.completed_at = t.completed_at;
        e.magnet = t.magnet.clone();
        e.queue_pos = t.queue_pos.unwrap_or(0);
        e.options = TorrentOptions {
            seed_ratio: t.seed_ratio,
            seed_minutes: t.seed_minutes,
        };
        e.transfer.total_up = t.uploaded;
        e.transfer.total_down = t.downloaded;
        e.transfer.seeding_ms = t.seeding_secs.saturating_mul(1000);
        // A scan due because the stored rows miss a selected file starts on the first finished
        // state (`on_transition`), so a stale verdict is never final.
        (e.verdict, e.scan_partial) = self.stored_verdict(&t.id);
        let id = t.id.clone();
        let mut install = false;
        match t.metainfo {
            Some(bytes) => {
                let prepared = parse_torrent(&bytes).and_then(|p| {
                    if p.id != id {
                        return Err(StorageError::Io(format!(
                            "stored metainfo of {id} has info-hash {}",
                            p.id
                        ))
                        .into());
                    }
                    prepare(&p, &t.save_path, &e.opts)
                });
                match prepared {
                    Ok(layout) => {
                        e.meta = Some(Arc::new(Meta { bytes, layout }));
                        install = true;
                    }
                    Err(err) => e.failure = Some((err.code(), err.to_string())),
                }
            }
            None if e.magnet.is_none() => {
                e.failure = Some((
                    "storage.io",
                    "stored row has neither metainfo nor magnet".into(),
                ));
            }
            None if !e.paused => {
                let task = self.spawn_resolve(id.clone(), &e);
                e.task = Some(task);
            }
            None => {}
        }
        self.insert_and_announce(&mut lock(&self.state), id.clone(), e);
        if install && let Some(err) = self.install(&id).await {
            tracing::warn!(%id, "restoring torrent failed: {err}");
        }
    }

    pub fn subscribe(&self) -> EventReceiver {
        self.events.subscribe()
    }

    /// The session, or `network.interface_down` while offline (bound interface missing).
    fn session(&self) -> Result<Arc<Session>, EngineError> {
        lock(&self.session).clone().ok_or_else(|| {
            if self.closed.load(Ordering::SeqCst) {
                shut_down()
            } else {
                NetworkError::InterfaceDown.into()
            }
        })
    }

    fn with_store<R>(
        &self,
        f: impl FnOnce(&Store) -> Result<R, EngineError>,
    ) -> Result<R, EngineError> {
        match lock(&self.store).as_ref() {
            Some(s) => f(s),
            None => Err(shut_down()),
        }
    }

    /// A store write that must not fail the caller (background work): log and tell the UI.
    fn persist_or_notice(&self, g: &mut State, what: &str, r: Result<(), EngineError>) {
        if let Err(e) = r {
            tracing::error!("persisting {what} failed: {e}");
            self.emit(
                g,
                EventKind::Notice {
                    level: "error",
                    code: e.code(),
                    params: e.params(),
                },
            );
        }
    }

    /// Writes pending ratio deltas and seeding time of one torrent; kept for the next try on
    /// failure.
    fn flush_transfer(&self, g: &mut State, id: &TorrentId) {
        let Some(e) = g.torrents.get_mut(id) else {
            return;
        };
        let (up, down) = (e.transfer.pending_up, e.transfer.pending_down);
        let secs = e.transfer.pending_seed_ms / 1000;
        if up == 0 && down == 0 && secs == 0 {
            return;
        }
        let r = self.with_store(|s| {
            s.add_transfer(id, up, down)?;
            s.add_seeding_secs(id, secs)
        });
        if r.is_ok() {
            e.transfer.pending_up = 0;
            e.transfer.pending_down = 0;
            e.transfer.pending_seed_ms -= secs * 1000;
        }
        self.persist_or_notice(g, "transfer counters", r);
    }

    /// Records the first time a torrent is seen seeding (`completed_at`, §11).
    fn note_completion(&self, g: &mut State, id: &TorrentId) {
        let Some(e) = g.torrents.get_mut(id) else {
            return;
        };
        if e.completed_at.is_some() || observe(e).state != TorrentState::Seeding {
            return;
        }
        let at = now();
        e.completed_at = Some(at);
        let r = self.with_store(|s| s.mark_completed(id, at));
        self.persist_or_notice(g, "completion", r);
    }

    /// Stops accepting commands, cancels background tasks, writes ratio counters, stops the
    /// session, lets the bitfields flush, closes the DB. Never writes `desired_state`.
    pub async fn shutdown(&self) -> Result<(), EngineError> {
        let _cmd = self.cmd.lock().await;
        if self.closed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let tasks: Vec<_> = lock(&self.state)
            .torrents
            .values_mut()
            .flat_map(|e| [e.task.take(), e.scan_task.take()])
            .flatten()
            .collect();
        let sampler = lock(&self.sampler).take();
        let watchdog = lock(&self.watchdog).take();
        for t in tasks.into_iter().chain(sampler).chain(watchdog) {
            t.abort();
            // Cancelled is the expected result; a panic was already reported by the task.
            let _ = t.await;
        }
        self.stop_session().await;
        drop(lock(&self.store).take());
        Ok(())
    }

    /// Counts and writes ratio deltas, stops the session and drops it so every bitfield is
    /// flushed. Afterwards no torrent has a librqbit handle. Caller holds `cmd`.
    async fn stop_session(&self) {
        {
            let mut g = lock(&self.state);
            let ids: Vec<_> = g.torrents.keys().cloned().collect();
            for id in ids {
                if let Some(e) = g.torrents.get_mut(&id)
                    && let Some((_, h)) = &e.rq
                {
                    e.transfer.account(h);
                }
                self.flush_transfer(&mut g, &id);
                // A torrent may have finished since the last sampler tick.
                self.note_completion(&mut g, &id);
            }
        }
        *lock(&self.bound_ip) = None;
        let Some(session) = lock(&self.session).take() else {
            return;
        };
        // Pauses every torrent (each keeps its bitfield in memory) and cancels session tasks.
        session.stop().await;
        // librqbit flushes a bitfield only every 16 MiB, on completion and when it is dropped,
        // so drop every handle and the session: that drops the torrents and queues the final
        // bitfield snapshot to each flusher.
        let mut flushing = false;
        for e in lock(&self.state).torrents.values_mut() {
            flushing |= e.rq.is_some();
            e.rq = None;
            e.queued = false;
            e.transfer.restart();
        }
        let others = Arc::strong_count(&session) - 1;
        if others > 0 {
            // Cancelled tasks release theirs shortly; their bitfields then flush a bit later.
            tracing::debug!(others, "session still referenced when stopping it");
        }
        drop(session);
        if FASTRESUME && flushing {
            tokio::time::sleep(BITFIELD_FLUSH_GRACE).await;
        }
    }

    fn check_open(&self) -> Result<(), EngineError> {
        match self.closed.load(Ordering::SeqCst) {
            true => Err(shut_down()),
            false => Ok(()),
        }
    }

    fn emit(&self, _held: &mut State, kind: EventKind) {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        // Err only means nobody is subscribed right now.
        let _ = self.events.send(EngineEvent { seq, kind });
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    /// Validates, persists, then applies (§13). Session settings apply on the next start.
    pub async fn update_settings(
        &self,
        patch: SettingsPatch,
    ) -> Result<SettingsUpdate, EngineError> {
        let _cmd = self.cmd.lock().await;
        self.check_open()?;
        let (s, restart_required) = settings::apply_patch(&self.settings(), patch)?;
        if s.download_dir != self.settings().download_dir {
            std::fs::create_dir_all(&s.download_dir)
                .map_err(|e| invalid("downloadDir", format!("cannot create folder: {e}")))?;
        }
        self.with_store(|st| st.save_settings(&s))?;
        *lock(&self.settings) = s.clone();
        if let Ok(session) = self.session() {
            apply_limits(&session, &s.limits);
        }
        self.enforce().await;
        Ok(SettingsUpdate {
            settings: s,
            restart_required,
        })
    }

    pub async fn add(&self, src: AddSource, opts: AddOptions) -> Result<TorrentId, EngineError> {
        let _cmd = self.cmd.lock().await;
        let r = self.add_locked(src, opts).await;
        if r.is_ok() {
            self.enforce().await;
        }
        r
    }

    async fn add_locked(&self, src: AddSource, opts: AddOptions) -> Result<TorrentId, EngineError> {
        self.check_open()?;
        let save_path = self.save_path(&opts)?;
        match src {
            AddSource::Magnet(s) => {
                let m = parse_magnet(&s)?;
                let mut g = lock(&self.state);
                if g.torrents.contains_key(&m.id) {
                    return Err(EngineError::AlreadyExists(m.id));
                }
                let name = m.name.clone().unwrap_or_else(|| m.id.to_string());
                let mut e = Entry::new(name, save_path, opts, now());
                e.magnet = Some(m.uri());
                e.queue_pos = g.next_queue_pos();
                self.drop_bitfield(&m.id)?;
                self.with_store(|st| st.upsert_torrent(&e.stored(&m.id)))?;
                if !e.paused {
                    let task = self.spawn_resolve(m.id.clone(), &e);
                    e.task = Some(task);
                }
                self.insert_and_announce(&mut g, m.id.clone(), e);
                Ok(m.id)
            }
            AddSource::TorrentFile(bytes) => {
                let t = parse_torrent(&bytes)?;
                if lock(&self.state).torrents.contains_key(&t.id) {
                    return Err(EngineError::AlreadyExists(t.id));
                }
                let layout = prepare(&t, &save_path, &opts)?;
                let mut e = Entry::new(t.display_name(), save_path, opts, now());
                e.meta = Some(Arc::new(Meta { bytes, layout }));
                e.queue_pos = lock(&self.state).next_queue_pos();
                self.drop_bitfield(&t.id)?;
                // Row first (owns_files=false): a crash between the two steps never leaves
                // files the DB does not know about marked as ours.
                self.with_store(|st| st.upsert_torrent(&e.stored(&t.id)))?;
                let meta = e.meta.clone().expect("set above");
                let res = self
                    .add_to_session(
                        &t.id,
                        &meta.bytes,
                        &meta.layout,
                        &e.opts,
                        e.opts.use_existing_files,
                    )
                    .await;
                let rq = match res {
                    Ok(rq) => rq,
                    Err(err) => {
                        if let Err(d) = self.with_store(|st| st.delete_torrent(&t.id)) {
                            tracing::error!(id = %t.id, "cannot delete row of a failed add: {d}");
                        }
                        return Err(err);
                    }
                };
                e.rq = Some(rq);
                e.owns_files = true;
                let mut g = lock(&self.state);
                let r = self.with_store(|st| st.set_owns_files(&t.id, true));
                self.persist_or_notice(&mut g, "owns_files", r);
                self.insert_and_announce(&mut g, t.id.clone(), e);
                Ok(t.id)
            }
        }
    }

    /// A new add (not a restore) never trusts a stored bitfield: one left by an earlier remove would
    /// let `use_existing_files` skip the full check (§3, QA E6 F1).
    fn drop_bitfield(&self, id: &TorrentId) -> Result<(), EngineError> {
        let p = self
            .cfg
            .data_dir
            .join("fastresume")
            .join(format!("{id}.bitv"));
        match std::fs::remove_file(&p) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(StorageError::from(&e).into()),
            _ => Ok(()),
        }
    }

    fn insert_and_announce(&self, g: &mut State, id: TorrentId, mut e: Entry) {
        let obs = observe(&e);
        e.last_state = obs.state.clone();
        let summary = summary(&id, &e, &obs);
        g.torrents.insert(id, e);
        self.emit(g, EventKind::TorrentAdded(summary));
    }

    fn save_path(&self, opts: &AddOptions) -> Result<PathBuf, EngineError> {
        // A user-chosen folder must already exist; the default one is created by `start`.
        let p = opts
            .save_path
            .clone()
            .unwrap_or_else(|| self.settings().download_dir);
        if !p.is_absolute() {
            return Err(invalid("savePath", "must be an absolute path"));
        }
        if !p.is_dir() {
            return Err(invalid("savePath", "folder does not exist"));
        }
        if p.to_str().is_none() {
            return Err(invalid("savePath", "path is not valid Unicode"));
        }
        let probe = p.join(format!(
            ".localtorrent-write-test-{}-{}",
            std::process::id(),
            self.seq.load(Ordering::Relaxed)
        ));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
            .map_err(|e| invalid("savePath", format!("folder is not writable: {e}")))?;
        if let Err(e) = std::fs::remove_file(&probe) {
            tracing::warn!(path = %probe.display(), "could not remove write-test file: {e}");
        }
        Ok(p)
    }

    /// librqbit `add_torrent` with our layout. On failure removes only the files this add created.
    async fn add_to_session(
        &self,
        id: &TorrentId,
        bytes: &[u8],
        layout: &Layout,
        opts: &AddOptions,
        overwrite: bool,
    ) -> Result<(usize, Arc<ManagedTorrent>), EngineError> {
        let session = self.session()?;
        layout.check_links()?;
        if !overwrite && let Some(p) = layout.first_existing_file() {
            return Err(StorageError::FileExists(p.to_path_buf()).into());
        }
        let before = layout.existing();
        let res = session
            .add_torrent(
                AddTorrent::from_bytes(bytes.to_vec()),
                Some(AddTorrentOptions {
                    paused: opts.paused,
                    only_files: opts
                        .files
                        .as_ref()
                        .map(|f| f.iter().map(|&i| i as usize).collect()),
                    overwrite,
                    // `Layout` checked it is valid Unicode (save_path) plus checked components.
                    output_folder: layout.output_folder.to_str().map(str::to_owned),
                    initial_peers: Some(opts.initial_peers.clone()).filter(|p| !p.is_empty()),
                    ..Default::default()
                }),
            )
            .await;
        match res {
            Ok(AddTorrentResponse::Added(rq, h)) => Ok((rq, h)),
            Ok(_) => Err(EngineError::AlreadyExists(id.clone())),
            Err(e) => {
                layout.remove_created(&before);
                let exists = e
                    .chain()
                    .filter_map(|c| c.downcast_ref::<io::Error>())
                    .any(|io| io.kind() == io::ErrorKind::AlreadyExists);
                Err(match exists {
                    true => StorageError::FileExists(layout.output_folder.clone()).into(),
                    false => map_err(&e),
                })
            }
        }
    }

    fn spawn_resolve(&self, id: TorrentId, e: &Entry) -> JoinHandle<()> {
        let me = self
            .me
            .upgrade()
            .expect("engine is alive while it runs commands");
        let magnet = e.magnet.clone().expect("only magnets are resolved");
        let peers = e.opts.initial_peers.clone();
        tokio::spawn(async move { me.resolve(id, magnet, peers).await })
    }

    /// Background part of a magnet add (§3): list_only, validate paths, add with the bytes.
    async fn resolve(&self, id: TorrentId, magnet: String, peers: Vec<std::net::SocketAddr>) {
        let session = match self.session() {
            Ok(s) => s,
            Err(err) => {
                // Offline (bound interface missing): show it; bring-up resolves again.
                let _cmd = self.cmd.lock().await;
                let mut g = lock(&self.state);
                if let Some(e) = g.torrents.get_mut(&id) {
                    e.task = None;
                    e.failure = Some((err.code(), err.to_string()));
                }
                self.refresh(&mut g, &id);
                return;
            }
        };
        let res = tokio::time::timeout(
            self.cfg.metadata_timeout,
            session.add_torrent(
                AddTorrent::from_url(magnet),
                Some(AddTorrentOptions {
                    list_only: true,
                    initial_peers: Some(peers).filter(|p| !p.is_empty()),
                    ..Default::default()
                }),
            ),
        )
        .await;
        drop(session);
        let _cmd = self.cmd.lock().await;
        let bytes = match res {
            Err(_) => Err((
                EngineError::from(CoreError::MetadataTimeout),
                "metadata timeout".to_string(),
            )),
            Ok(Err(e)) => Err((map_err(&e), format!("{e:#}"))),
            Ok(Ok(AddTorrentResponse::ListOnly(r))) => Ok(r.torrent_bytes.to_vec()),
            Ok(Ok(_)) => Err((
                EngineError::Internal("list_only add returned a torrent".into()),
                String::new(),
            )),
        };
        let prepared = {
            let mut g = lock(&self.state);
            let Some(e) = g.torrents.get_mut(&id) else {
                return; // removed meanwhile
            };
            e.task = None;
            let prepared = bytes.and_then(|b| {
                let t = parse_torrent(&b).map_err(|e| (e, String::new()))?;
                let layout =
                    prepare(&t, &e.save_path, &e.opts).map_err(|err| (err, String::new()))?;
                Ok((t, b, layout))
            });
            match prepared {
                Ok((t, bytes, layout)) => {
                    e.name = t.display_name();
                    let files = layout.files.iter().map(|f| f.rel.clone()).collect();
                    let name = e.name.clone();
                    let r = self.with_store(|s| s.set_metainfo(&id, &name, &bytes));
                    e.meta = Some(Arc::new(Meta { bytes, layout }));
                    self.persist_or_notice(&mut g, "magnet metadata", r);
                    self.emit(
                        &mut g,
                        EventKind::MetadataReady {
                            id: id.clone(),
                            name,
                            files,
                        },
                    );
                    true
                }
                Err((err, detail)) => {
                    e.failure = Some((err.code(), detail_or(detail, &err)));
                    self.refresh(&mut g, &id);
                    false
                }
            }
        };
        if prepared {
            self.install(&id).await;
        }
    }

    /// Adds an entry's known metadata to librqbit and records the outcome. Holds `cmd` (caller).
    async fn install(&self, id: &TorrentId) -> Option<EngineError> {
        let (meta, opts, overwrite) = {
            let mut g = lock(&self.state);
            let e = g.torrents.get_mut(id)?;
            let meta = e.meta.clone()?;
            // A vanished folder (drive unplugged or its letter reassigned) is not recreated:
            // librqbit would create it and download onto whatever volume has that path now.
            // Resume retries (QA E6 F4).
            if !e.save_path.is_dir() {
                let err = EngineError::from(StorageError::PathMissing(e.save_path.clone()));
                e.failure = Some((err.code(), err.to_string()));
                self.refresh(&mut g, id);
                return Some(err);
            }
            e.installing = true;
            e.failure = None;
            let overwrite = install_overwrite(e.owns_files, &e.opts);
            (meta, e.opts.clone(), overwrite)
        };
        let res = self
            .add_to_session(id, &meta.bytes, &meta.layout, &opts, overwrite)
            .await;
        let mut g = lock(&self.state);
        let e = g.torrents.get_mut(id)?;
        e.installing = false;
        let err = match res {
            Ok(rq) => {
                e.rq = Some(rq);
                e.transfer.restart();
                if !e.owns_files {
                    e.owns_files = true;
                    let r = self.with_store(|s| s.set_owns_files(id, true));
                    self.persist_or_notice(&mut g, "owns_files", r);
                }
                None
            }
            Err(err) => {
                e.failure = Some((err.code(), err.to_string()));
                Some(err)
            }
        };
        self.refresh(&mut g, id);
        err
    }

    /// Emits `torrentState` if the observed state changed (command-caused transitions, §6).
    fn refresh(&self, g: &mut State, id: &TorrentId) {
        let Some(e) = g.torrents.get_mut(id) else {
            return;
        };
        let state = observe(e).state;
        if state != e.last_state {
            let prev = std::mem::replace(&mut e.last_state, state.clone());
            self.emit(
                g,
                EventKind::TorrentState {
                    id: id.clone(),
                    state: state.clone(),
                },
            );
            self.on_transition(g, id, &prev, &state);
        }
    }

    /// Idempotent. On a pending magnet: cancels resolution and remembers `paused`.
    pub async fn pause(&self, id: &TorrentId) -> Result<(), EngineError> {
        let _cmd = self.cmd.lock().await;
        self.check_open()?;
        let (task, handle) = {
            let mut g = lock(&self.state);
            let e = g
                .torrents
                .get_mut(id)
                .ok_or_else(|| EngineError::NotFound(id.clone()))?;
            if !e.paused {
                self.with_store(|s| s.set_desired_state(id, DesiredState::Paused))?;
                e.paused = true;
            }
            e.queued = false;
            (e.task.take(), e.rq.as_ref().map(|(_, h)| h.clone()))
        };
        if let Some(t) = task {
            t.abort();
            let _ = t.await; // cancelled; it holds no state we need
        }
        if let Some(h) = handle {
            // librqbit fails on pause in Paused or Error; both are no-ops for us (§4).
            let pausable = h.with_state(|s| {
                matches!(
                    s,
                    ManagedTorrentState::Live(_) | ManagedTorrentState::Initializing(_)
                )
            });
            if pausable {
                // Count what the ending live session moved before its counters are gone.
                if let Some(e) = lock(&self.state).torrents.get_mut(id) {
                    e.transfer.account(&h);
                }
                self.session()?.pause(&h).await.map_err(|e| map_err(&e))?;
            }
        }
        {
            let mut g = lock(&self.state);
            if let Some(e) = g.torrents.get_mut(id) {
                e.transfer.restart();
            }
            self.flush_transfer(&mut g, id);
            self.refresh(&mut g, id);
        }
        // A freed slot may start a queued torrent.
        self.enforce().await;
        Ok(())
    }

    /// Idempotent; retries a torrent in `Error` (re-adds it with `overwrite=true`, full re-check).
    pub async fn resume(&self, id: &TorrentId) -> Result<(), EngineError> {
        let _cmd = self.cmd.lock().await;
        self.check_open()?;
        enum Next {
            Nothing,
            Unpause(Arc<ManagedTorrent>),
            Readd((usize, Arc<ManagedTorrent>)),
            Install,
            Resolve,
        }
        let next = {
            let mut g = lock(&self.state);
            let e = g
                .torrents
                .get_mut(id)
                .ok_or_else(|| EngineError::NotFound(id.clone()))?;
            // Only quarantine empties the selection (`set_file_selection` refuses it); running
            // it would "seed" nothing.
            if e.opts.files.as_ref().is_some_and(|s| s.is_empty()) {
                return Err(invalid(
                    "files",
                    "all files are quarantined; restore one first",
                ));
            }
            if e.paused || e.completed {
                self.with_store(|s| s.set_desired_state(id, DesiredState::Running))?;
                e.paused = false;
                e.completed = false;
            }
            let next = match &e.rq {
                Some((_, h)) => match h.with_state(|s| s.name()) {
                    "error" => {
                        // Cleared before `forget` so the sampler never reads the dead handle;
                        // `installing` keeps the state at Checking meanwhile.
                        e.installing = true;
                        e.transfer.restart();
                        Next::Readd(e.rq.take().expect("matched Some"))
                    }
                    // A paused torrent runs or queues as `enforce` decides (queue slots).
                    "initializing" => Next::Unpause(h.clone()),
                    _ => Next::Nothing,
                },
                None if e.task.is_some() => Next::Nothing,
                None => {
                    e.failure = None;
                    if e.meta.is_some() {
                        Next::Install
                    } else {
                        Next::Resolve
                    }
                }
            };
            if matches!(next, Next::Resolve) {
                let task = self.spawn_resolve(id.clone(), e);
                e.task = Some(task);
            }
            next
        };
        let res = match next {
            Next::Nothing | Next::Resolve => Ok(()),
            Next::Unpause(h) => match self.session() {
                Ok(s) => s.unpause(&h).await.map_err(|e| map_err(&e)),
                Err(e) => Err(e),
            },
            Next::Readd(rq) => match self.forget(rq.0).await {
                Err(err) => {
                    if let Some(e) = lock(&self.state).torrents.get_mut(id) {
                        e.installing = false;
                        e.rq = Some(rq);
                    }
                    Err(err)
                }
                // `owns_files` is set, so the files are reused (overwrite) and re-checked.
                Ok(()) => self.install(id).await.map_or(Ok(()), Err),
            },
            Next::Install => self.install(id).await.map_or(Ok(()), Err),
        };
        self.refresh(&mut lock(&self.state), id);
        self.enforce().await;
        res
    }

    /// Removes the torrent from librqbit. With fastresume this also deletes its bitfield.
    async fn forget(&self, rq: usize) -> Result<(), EngineError> {
        self.session()?
            .delete(TorrentIdOrHash::Id(rq), false)
            .await
            .map_err(|e| map_err(&e))
    }

    /// Forgets the torrent; with `delete_files` deletes only its own files under `save_path`.
    pub async fn remove(&self, id: &TorrentId, delete_files: bool) -> Result<(), EngineError> {
        let _cmd = self.cmd.lock().await;
        self.check_open()?;
        let task = {
            let mut g = lock(&self.state);
            let e = g
                .torrents
                .get_mut(id)
                .ok_or_else(|| EngineError::NotFound(id.clone()))?;
            [e.task.take(), e.scan_task.take()]
        };
        for t in task.into_iter().flatten() {
            t.abort();
            let _ = t.await; // cancelled; it holds no state we need
        }
        // DB first: if this fails nothing changed. Ratio counters go with the row, so there is
        // nothing to flush.
        self.with_store(|s| s.delete_torrent(id))?;
        let rq = lock(&self.state).torrents.get(id).and_then(rq_id);
        if let Some(rq) = rq {
            self.forget(rq).await?;
        }
        let entry = {
            let mut g = lock(&self.state);
            let e = g.torrents.remove(id);
            self.emit(&mut g, EventKind::TorrentRemoved { id: id.clone() });
            e
        };
        if !delete_files && let Some(e) = &entry {
            self.drop_quarantine_placeholders(id, e);
        }
        // Only files a successful add created (or adopted via use_existing_files) are ours.
        let failed = match (
            delete_files,
            entry.filter(|e| e.owns_files).and_then(|e| e.meta),
        ) {
            (true, Some(meta)) => meta.layout.delete_files(),
            _ => vec![],
        };
        self.enforce().await;
        match failed.is_empty() {
            true => Ok(()),
            false => Err(StorageError::PartialDelete(failed).into()),
        }
    }

    /// Chooses the files to download (§3). An empty list is rejected: pausing is the way to stop
    /// a torrent, and librqbit would otherwise treat it as finished. Indices must be in range;
    /// the metadata must be known. Persisted, so restored torrents keep it.
    pub async fn set_file_selection(
        &self,
        id: &TorrentId,
        files: Vec<FileIndex>,
    ) -> Result<(), EngineError> {
        let _cmd = self.cmd.lock().await;
        self.check_open()?;
        if files.is_empty() {
            return Err(invalid(
                "files",
                "select at least one file; pause the torrent to stop it",
            ));
        }
        let mut files = files;
        files.sort_unstable();
        files.dedup();
        let handle = {
            let g = lock(&self.state);
            let e = g
                .torrents
                .get(id)
                .ok_or_else(|| EngineError::NotFound(id.clone()))?;
            let meta = e
                .meta
                .as_ref()
                .ok_or_else(|| invalid("files", "the torrent's file list is not known yet"))?;
            let count = meta.layout.files.len();
            if let Some(bad) = files.iter().find(|&&i| i as usize >= count) {
                return Err(invalid(
                    "files",
                    format!("file index {bad} is out of range"),
                ));
            }
            e.rq.as_ref().map(|(_, h)| h.clone())
        };
        if let Some(h) = handle {
            if h.with_state(|s| s.name()) == "initializing" {
                return Err(invalid(
                    "files",
                    "the torrent is being checked; try again when the check is done",
                ));
            }
            let set: HashSet<usize> = files.iter().map(|&i| i as usize).collect();
            self.session()?
                .update_only_files(&h, &set)
                .await
                .map_err(|e| map_err(&e))?;
        }
        self.with_store(|s| s.set_only_files(id, Some(&files)))?;
        if let Some(e) = lock(&self.state).torrents.get_mut(id) {
            e.opts.files = Some(files);
        }
        // Finished/unfinished may have changed, and with it the queue class.
        self.enforce().await;
        Ok(())
    }

    /// Per-torrent seeding goals (§3); `None` fields fall back to the global setting.
    pub async fn set_torrent_options(
        &self,
        id: &TorrentId,
        o: TorrentOptions,
    ) -> Result<(), EngineError> {
        let _cmd = self.cmd.lock().await;
        self.check_open()?;
        if let Some(r) = o.seed_ratio
            && !(r.is_finite() && r >= 0.0)
        {
            return Err(invalid("seedRatio", "must be a number of at least 0"));
        }
        if !lock(&self.state).torrents.contains_key(id) {
            return Err(EngineError::NotFound(id.clone()));
        }
        self.with_store(|s| s.set_seed_options(id, o.seed_ratio, o.seed_minutes))?;
        if let Some(e) = lock(&self.state).torrents.get_mut(id) {
            e.options = o;
        }
        self.enforce().await;
        Ok(())
    }

    /// Moves a torrent to 0-based `pos` in the queue (clamped to the end); the others keep their
    /// order (§4 Queued, FIFO by position).
    pub async fn move_in_queue(&self, id: &TorrentId, pos: u32) -> Result<(), EngineError> {
        let _cmd = self.cmd.lock().await;
        self.check_open()?;
        let changed = {
            let mut g = lock(&self.state);
            if !g.torrents.contains_key(id) {
                return Err(EngineError::NotFound(id.clone()));
            }
            let mut order: Vec<(u32, i64, TorrentId)> = g
                .torrents
                .iter()
                .filter(|(t, _)| *t != id)
                .map(|(t, e)| (e.queue_pos, e.added_at, t.clone()))
                .collect();
            order.sort();
            let mut ids: Vec<TorrentId> = order.into_iter().map(|(_, _, t)| t).collect();
            ids.insert((pos as usize).min(ids.len()), id.clone());
            let mut changed = Vec::new();
            for (i, t) in ids.into_iter().enumerate() {
                let i = u32::try_from(i).unwrap_or(u32::MAX);
                let e = g.torrents.get_mut(&t).expect("listed above");
                if e.queue_pos != i {
                    e.queue_pos = i;
                    changed.push((t, i));
                }
            }
            changed
        };
        for (t, i) in &changed {
            self.with_store(|s| s.set_queue_pos(t, Some(*i)))?;
        }
        self.enforce().await;
        Ok(())
    }

    /// Adapters for `Settings::network.bind_interface` (§5 `list_network_interfaces`).
    pub fn list_network_interfaces(&self) -> Result<Vec<NetInterface>, EngineError> {
        net::list()
    }

    /// Current interface binding (§5 `network_status`, §12).
    pub fn network_status(&self) -> NetworkStatus {
        NetworkStatus {
            bind_interface: self.bind_interface.clone(),
            bound_address: lock(&self.bound_ip).map(|ip| ip.to_string()),
            online: lock(&self.session).is_some(),
            p2p_reachable: lock(&self.p2p).reachable,
        }
    }

    pub fn list(&self) -> Vec<TorrentSummary> {
        self.list_with_seq().1
    }

    /// The list plus the `seq` of the last event it already reflects (`list_torrents`, §5-§6).
    pub fn list_with_seq(&self) -> (u64, Vec<TorrentSummary>) {
        let g = lock(&self.state);
        let seq = self.seq.load(Ordering::SeqCst);
        let mut list: Vec<_> = g
            .torrents
            .iter()
            .map(|(id, e)| summary(id, e, &observe(e)))
            .collect();
        list.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        (seq, list)
    }

    pub fn details(&self, id: &TorrentId) -> Result<TorrentDetails, EngineError> {
        let g = lock(&self.state);
        let e = g
            .torrents
            .get(id)
            .ok_or_else(|| EngineError::NotFound(id.clone()))?;
        let obs = observe(e);
        let st = obs.stats.as_ref();
        let live = st.and_then(|s| s.live.as_ref());
        let selected = e.rq.as_ref().and_then(|(_, h)| h.only_files()).or_else(|| {
            e.opts
                .files
                .as_ref()
                .map(|f| f.iter().map(|&i| i as usize).collect())
        });
        let files = e.meta.as_ref().map(|m| {
            m.layout
                .files
                .iter()
                .enumerate()
                .filter(|(_, f)| !f.padding)
                .map(|(i, f)| FileEntry {
                    index: i as u32,
                    path: f.rel.clone(),
                    length_bytes: f.len,
                    progress_bytes: st
                        .and_then(|s| s.file_progress.get(i).copied())
                        .unwrap_or(0),
                    selected: selected.as_ref().is_none_or(|s| s.contains(&i)),
                })
                .collect()
        });
        let summary = summary(id, e, &obs);
        let t = &e.transfer;
        Ok(TorrentDetails {
            ratio: queue::ratio(t.total_up, t.total_down, summary.total_bytes),
            summary,
            files,
            uploaded_bytes: st.map_or(0, |s| s.uploaded_bytes),
            hash_failed_pieces: live.map_or(0, |l| l.snapshot.hash_failed_pieces),
            error_detail: obs.detail.clone(),
            options: e.options,
            queue_position: e.queue_pos,
            uploaded_total: t.total_up,
            downloaded_total: t.total_down,
            seeding_secs: t.seeding_ms / 1000,
        })
    }

    pub fn peers(&self, id: &TorrentId) -> Result<Vec<PeerInfo>, EngineError> {
        let g = lock(&self.state);
        let e = g
            .torrents
            .get(id)
            .ok_or_else(|| EngineError::NotFound(id.clone()))?;
        let Some(live) = e.rq.as_ref().and_then(|(_, h)| h.live()) else {
            return Ok(vec![]);
        };
        let mut peers: Vec<_> = live
            .per_peer_stats_snapshot(Default::default())
            .peers
            .into_iter()
            .map(|(addr, p)| PeerInfo {
                addr,
                client: p.client_name,
                connection: p.conn_kind.map(|k| format!("{k:?}").to_lowercase()),
                downloaded_bytes: p.counters.fetched_bytes,
                uploaded_bytes: p.counters.uploaded_bytes,
            })
            .collect();
        peers.sort_by(|a, b| a.addr.cmp(&b.addr));
        Ok(peers)
    }

    /// One sampler tick (§6): state transitions, stats diff, ratio, seeding time and completion
    /// bookkeeping, then `enforce` (goals, queue, reconciliation) unless a command is running.
    async fn sample(&self, n: u64, elapsed_ms: u64) {
        let full = n.is_multiple_of(FULL_TICK_EVERY);
        {
            let mut g = lock(&self.state);
            if self.events.receiver_count() > 0 {
                let notices = std::mem::take(&mut *lock(&self.startup_notices));
                for (level, code, params) in notices {
                    self.emit(
                        &mut g,
                        EventKind::Notice {
                            level,
                            code,
                            params,
                        },
                    );
                }
            }
            let mut changed = Vec::new();
            let mut rates = SessionRates::default();
            let mut transitions = Vec::new();
            for (id, e) in g.torrents.iter_mut() {
                if let Some((_, h)) = &e.rq {
                    e.transfer.account(h);
                }
                let obs = observe(e);
                if obs.state == TorrentState::Seeding {
                    e.transfer.seeding_ms += elapsed_ms;
                    e.transfer.pending_seed_ms += elapsed_ms;
                }
                if obs.state != e.last_state {
                    let prev = std::mem::replace(&mut e.last_state, obs.state.clone());
                    transitions.push((id.clone(), prev, obs.state.clone()));
                }
                let s = summary(id, e, &obs);
                rates.down_bps += s.down_bps;
                rates.up_bps += s.up_bps;
                let entry = StatsEntry {
                    id: id.clone(),
                    total_bytes: s.total_bytes,
                    progress_bytes: s.progress_bytes,
                    down_bps: s.down_bps,
                    up_bps: s.up_bps,
                    peers: s.peers,
                    eta_secs: s.eta_secs,
                    ratio: s.ratio,
                };
                if full || e.last_stats.as_ref() != Some(&entry) {
                    changed.push(entry.clone());
                }
                e.last_stats = Some(entry);
            }
            let ids: Vec<_> = g.torrents.keys().cloned().collect();
            for id in &ids {
                self.note_completion(&mut g, id);
            }
            self.watch_p2p(&mut g);
            if n.is_multiple_of(TRANSFER_FLUSH_EVERY) {
                for id in &ids {
                    self.flush_transfer(&mut g, id);
                }
            }
            for (id, prev, state) in transitions {
                self.emit(
                    &mut g,
                    EventKind::TorrentState {
                        id: id.clone(),
                        state: state.clone(),
                    },
                );
                self.on_transition(&mut g, &id, &prev, &state);
            }
            if full || !changed.is_empty() {
                self.emit(
                    &mut g,
                    EventKind::StatsTick {
                        full,
                        torrents: changed,
                        session: rates,
                    },
                );
            }
        }
        // Skip when a command runs (it enforces itself); the next tick retries.
        if let Ok(_cmd) = self.cmd.try_lock()
            && !self.closed.load(Ordering::SeqCst)
        {
            self.enforce().await;
        }
    }

    /// P2P-blocked detection (§12.1), once per sampler tick. A window opens when some torrent is
    /// active (fetching metadata, downloading or seeding) on a live session. A tracker answer, an
    /// outgoing peer connect, a live peer (in or out) or a DHT node answering proves the network
    /// works. Nothing of that for `p2p_blocked_after` sends `network.p2p_blocked` once; the next
    /// success sends `network.p2p_ok`. Offline (kill switch) and all-paused close the window.
    fn watch_p2p(&self, g: &mut State) {
        let session = lock(&self.session).clone();
        let mut w = lock(&self.p2p);
        let Some(session) = session else {
            // Offline: `network.interface_down` already tells the user.
            w.window = None;
            w.reachable = None;
            return;
        };
        let active = g.torrents.values().any(|e| {
            matches!(
                e.last_state,
                TorrentState::FetchingMetadata | TorrentState::Downloading | TorrentState::Seeding
            )
        });
        let key = Arc::as_ptr(&session) as usize;
        let (trackers_ok, connects_ok) = p2p_counters(&session);
        if !active {
            w.window = None;
            w.idle = (key, trackers_ok, connects_ok);
            return;
        }
        let base = match w.idle {
            (k, t, c) if k == key => (t, c),
            _ => (0, 0),
        };
        let win = match &mut w.window {
            Some(win) if win.session == key => win,
            slot => slot.insert(P2pWindow {
                since: Instant::now(),
                session: key,
                trackers_ok: base.0,
                connects_ok: base.1,
                proven: false,
            }),
        };
        if win.proven {
            return;
        }
        let ok = trackers_ok > win.trackers_ok
            || connects_ok > win.connects_ok
            || session.stats_snapshot().peers.live > 0
            || dht_answered(&session);
        let blocked = !ok && win.since.elapsed() >= self.cfg.p2p_blocked_after;
        win.proven = ok;
        let (level, code, params) = if ok {
            w.reachable = Some(true);
            if !std::mem::take(&mut w.warned) {
                return;
            }
            ("info", "network.p2p_ok", Params::new())
        } else if blocked && w.reachable != Some(false) {
            w.reachable = Some(false);
            if std::mem::replace(&mut w.warned, true) {
                return;
            }
            let secs = self.cfg.p2p_blocked_after.as_secs().to_string();
            let mut p = Params::from([("seconds", secs)]);
            p.insert("bound", self.bind_interface.is_some().to_string());
            if let Some(name) = &self.bind_interface {
                p.insert("interface", name.clone());
            }
            tracing::warn!(
                ?p,
                "no tracker, DHT or peer answered; the network blocks BitTorrent"
            );
            ("warn", "network.p2p_blocked", p)
        } else {
            return;
        };
        drop(w);
        self.emit(
            g,
            EventKind::Notice {
                level,
                code,
                params,
            },
        );
    }

    /// Seeding goals, queue slots and desired-state reconciliation (§4, §13). Caller holds `cmd`.
    ///
    /// - A seeding torrent that reached its goal becomes `Completed` (desired state persisted)
    ///   and is paused.
    /// - Torrents that want to run take slots in queue order (downloads and seeds separately);
    ///   the rest are paused in librqbit and shown as `Queued`. Checking torrents take no slot.
    /// - A torrent that wants to run and has a slot is resumed (this also covers librqbit ending
    ///   a paused initial check in `Paused` after a resume).
    async fn enforce(&self) {
        let Ok(session) = self.session() else {
            return;
        };
        let s = self.settings();
        // (id, handle, run)
        let mut actions: Vec<(TorrentId, Arc<ManagedTorrent>, bool)> = Vec::new();
        {
            let mut g = lock(&self.state);
            let ids: Vec<_> = g.torrents.keys().cloned().collect();
            for id in &ids {
                let e = g.torrents.get_mut(id).expect("listed above");
                if e.completed || e.paused || e.rq.is_none() {
                    continue;
                }
                let obs = observe(e);
                if obs.state != TorrentState::Seeding {
                    continue;
                }
                let total = obs.stats.as_ref().map_or(0, |st| st.total_bytes);
                let t = &e.transfer;
                let ratio = queue::ratio(t.total_up, t.total_down, total);
                if queue::goal_reached(&e.options, &s.seeding, ratio, t.seeding_ms / 1000) {
                    e.completed = true;
                    let r = self.with_store(|st| st.set_desired_state(id, DesiredState::Completed));
                    self.persist_or_notice(&mut g, "seeding goal", r);
                }
            }
            let mut cands: Vec<(u32, i64, TorrentId, bool, bool, Arc<ManagedTorrent>)> = Vec::new();
            for (id, e) in g.torrents.iter_mut() {
                let Some((_, h)) = &e.rq else {
                    continue;
                };
                let st = h.stats();
                let live = matches!(st.state, TorrentStatsState::Live);
                if e.paused || e.completed {
                    e.queued = false;
                    // e.g. a goal reached just now; a user pause already paused it.
                    if live {
                        actions.push((id.clone(), h.clone(), false));
                    }
                    continue;
                }
                if !matches!(
                    st.state,
                    TorrentStatsState::Live | TorrentStatsState::Paused
                ) {
                    continue; // checking or error: no slot
                }
                cands.push((
                    e.queue_pos,
                    e.added_at,
                    id.clone(),
                    st.finished,
                    live,
                    h.clone(),
                ));
            }
            cands.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
            let plan = queue::plan(
                &cands
                    .iter()
                    .map(|c| queue::Candidate { finished: c.3 })
                    .collect::<Vec<_>>(),
                &s.queue,
            );
            for ((_, _, id, _, live, h), run) in cands.into_iter().zip(plan) {
                if let Some(e) = g.torrents.get_mut(&id) {
                    e.queued = !run;
                }
                if run != live {
                    actions.push((id, h, run));
                }
            }
        }
        for (id, h, run) in actions {
            // Commands hold `cmd`, so the handle cannot have been replaced meanwhile; check anyway.
            let current = lock(&self.state)
                .torrents
                .get(&id)
                .is_some_and(|e| e.rq.as_ref().is_some_and(|(_, cur)| Arc::ptr_eq(cur, &h)));
            if !current {
                continue;
            }
            let r = if run {
                session.unpause(&h).await
            } else {
                if let Some(e) = lock(&self.state).torrents.get_mut(&id) {
                    e.transfer.account(&h);
                }
                let r = session.pause(&h).await;
                let mut g = lock(&self.state);
                if let Some(e) = g.torrents.get_mut(&id) {
                    e.transfer.restart();
                }
                self.flush_transfer(&mut g, &id);
                r
            };
            if let Err(e) = r {
                tracing::warn!(%id, run, "queue/goal action failed: {e:#}");
            }
        }
        let mut g = lock(&self.state);
        let ids: Vec<_> = g.torrents.keys().cloned().collect();
        for id in ids {
            self.refresh(&mut g, &id);
        }
    }

    /// Kill-switch watchdog tick (§12): compares the bound address with the interface's current
    /// one. Gone or changed: stop the session (no traffic is possible), keep desired states,
    /// notice `network.interface_down`. Back: new session bound to the new address, torrents
    /// re-added from memory (fastresume makes it cheap), notice `network.interface_up`.
    async fn watch_interface(&self) {
        let Some(name) = self.bind_interface.clone() else {
            return;
        };
        let now_ip = resolve_bind(&self.cfg, &name);
        let bound = *lock(&self.bound_ip);
        if now_ip == bound {
            return;
        }
        let _cmd = self.cmd.lock().await;
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        if bound.is_some() {
            tracing::warn!(interface = %name, ?now_ip, "bound address gone or changed; stopping");
            self.go_offline().await;
        }
        if let Some(ip) = now_ip {
            self.go_online(ip).await;
        }
    }

    /// Stops all transfers because the bound interface is gone. Caller holds `cmd`.
    async fn go_offline(&self) {
        let tasks: Vec<_> = lock(&self.state)
            .torrents
            .values_mut()
            .filter_map(|e| e.task.take())
            .collect();
        let had_task = !tasks.is_empty();
        for t in tasks {
            t.abort();
            let _ = t.await; // cancelled; resolution restarts when the interface is back
        }
        // Who had a librqbit torrent or a pending resolution comes back online later.
        let back: Vec<TorrentId> = lock(&self.state)
            .torrents
            .iter()
            .filter(|(_, e)| {
                let pending = e.meta.is_none() && e.magnet.is_some() && e.failure.is_none();
                e.rq.is_some() || (pending && (had_task || !e.paused))
            })
            .map(|(id, _)| id.clone())
            .collect();
        self.stop_session().await;
        let mut g = lock(&self.state);
        for id in &back {
            if let Some(e) = g.torrents.get_mut(id) {
                e.failure = Some((DOWN, "the bound network interface is down".into()));
            }
        }
        let ids: Vec<_> = g.torrents.keys().cloned().collect();
        for id in ids {
            self.refresh(&mut g, &id);
        }
        self.emit(
            &mut g,
            EventKind::Notice {
                level: "error",
                code: DOWN,
                params: iface(&self.bind_interface.clone().unwrap_or_default()),
            },
        );
    }

    /// Creates a session bound to `ip` and re-adds every torrent that was stopped by the
    /// interface going down (or could not start at launch). Caller holds `cmd`.
    async fn go_online(&self, ip: IpAddr) {
        let s = self.settings();
        let session = match new_session(&self.cfg, &s, Some(ip)).await {
            Ok(session) => session,
            Err(e) => {
                // Stay offline; the next watchdog tick retries.
                tracing::warn!(%ip, "binding failed: {e}");
                let mut g = lock(&self.state);
                self.emit(
                    &mut g,
                    EventKind::Notice {
                        level: "error",
                        code: e.code(),
                        params: with_iface(&e, &self.bind_interface.clone().unwrap_or_default()),
                    },
                );
                return;
            }
        };
        *lock(&self.session) = Some(session);
        *lock(&self.bound_ip) = Some(ip);
        let mut install = Vec::new();
        {
            let mut g = lock(&self.state);
            for (id, e) in g.torrents.iter_mut() {
                if !e.failure.as_ref().is_some_and(|(code, _)| *code == DOWN) {
                    continue;
                }
                e.failure = None;
                // Without auto-resume, transfers come back paused (runtime only: the stored
                // desired state stays, so the next app start resumes them as before).
                if !s.network.kill_switch {
                    e.paused = true;
                }
                if e.meta.is_some() {
                    install.push(id.clone());
                } else if e.magnet.is_some() && !e.paused {
                    let task = self.spawn_resolve(id.clone(), e);
                    e.task = Some(task);
                }
            }
        }
        for id in install {
            if let Some(err) = self.install(&id).await {
                tracing::warn!(%id, "re-adding after the interface came back failed: {err}");
            }
        }
        {
            let mut g = lock(&self.state);
            let ids: Vec<_> = g.torrents.keys().cloned().collect();
            for id in ids {
                self.refresh(&mut g, &id);
            }
            self.emit(
                &mut g,
                EventKind::Notice {
                    level: "info",
                    code: "network.interface_up",
                    params: iface(&self.bind_interface.clone().unwrap_or_default()),
                },
            );
        }
        self.enforce().await;
    }
}

async fn sampler(engine: Weak<Engine>) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last = Instant::now();
    for n in 1u64.. {
        tick.tick().await;
        let Some(engine) = engine.upgrade() else {
            return;
        };
        let elapsed = u64::try_from(last.elapsed().as_millis()).unwrap_or(u64::MAX);
        last = Instant::now();
        engine.sample(n, elapsed).await;
    }
}

async fn watchdog(engine: Weak<Engine>) {
    let mut tick = tokio::time::interval(WATCHDOG_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let Some(engine) = engine.upgrade() else {
            return;
        };
        engine.watch_interface().await;
    }
}

/// The address to bind for `Settings::network.bind_interface` (injectable for tests).
fn resolve_bind(cfg: &EngineConfig, name: &str) -> Option<IpAddr> {
    match &cfg.bind_resolver {
        Some(r) => (r.0)(name),
        None => net::resolve(name),
    }
}

/// `Limits` in KiB/s to librqbit bytes/s. `None` or 0 = unlimited.
fn limits_config(l: &Limits) -> LimitsConfig {
    let bps = |k: Option<u32>| k.and_then(|k| NonZeroU32::new(k.saturating_mul(1024)));
    LimitsConfig {
        upload_bps: bps(l.up_kibps),
        download_bps: bps(l.down_kibps),
    }
}

/// librqbit's limits change at runtime (§13 "immediately").
fn apply_limits(session: &Session, l: &Limits) {
    let c = limits_config(l);
    session.ratelimits.set_upload_bps(c.upload_bps);
    session.ratelimits.set_download_bps(c.download_bps);
}

/// One librqbit session for `s`. With `bind_ip` every socket is bound to it, and LAN discovery
/// and UPnP are off (they cannot be bound; vendor patch 11 rejects them).
async fn new_session(
    cfg: &EngineConfig,
    s: &Settings,
    bind_ip: Option<IpAddr>,
) -> Result<Arc<Session>, EngineError> {
    let dht = s.dht.then(|| librqbit::DhtSessionConfig {
        persistence: Some(DhtPersistenceConfig {
            config_filename: Some(cfg.data_dir.join("dht").join("dht.json")),
            ..Default::default()
        }),
        ..Default::default()
    });
    let bitv = FileBitVFactory::new(cfg.data_dir.join("fastresume")).map_err(|e| map_err(&e))?;
    let bound = bind_ip.is_some();
    Session::new_with_opts(
        s.download_dir.clone(),
        SessionOptions {
            dht,
            // §8: bitfields in our data dir when fastresume is on; SQLite holds the rest.
            fastresume: FASTRESUME,
            persistence: None,
            bitv_factory: Some(Arc::new(bitv)),
            bind_ip,
            listen: Some(ListenerOptions {
                mode: ListenerMode::TcpAndUtp,
                // With bind_ip the listener takes that address (vendor patch 11 rejects another).
                listen_addr: (bind_ip.unwrap_or(cfg.listen_ip), s.listen_port).into(),
                enable_upnp_port_forwarding: s.upnp && !bound,
                ..Default::default()
            }),
            disable_local_service_discovery: !cfg.local_discovery || bound,
            ratelimits: limits_config(&s.limits),
            encryption: match s.network.encryption {
                crate::api::Encryption::Disabled => librqbit::Encryption::Disabled,
                crate::api::Encryption::Prefer => librqbit::Encryption::Prefer,
                crate::api::Encryption::Require => librqbit::Encryption::Require,
            },
            ..Default::default()
        },
    )
    .await
    .map_err(|e| {
        let bind = bound
            || e.chain()
                .filter_map(|c| c.downcast_ref::<io::Error>())
                .any(|io| {
                    matches!(
                        io.kind(),
                        io::ErrorKind::AddrInUse
                            | io::ErrorKind::AddrNotAvailable
                            | io::ErrorKind::PermissionDenied
                    )
                });
        match bind {
            true => NetworkError::BindFailed(format!("{e:#}")).into(),
            false => map_err(&e),
        }
    })
}

/// Deletes `<hash>.bitv.<rand>.tmp` files left by a bitfield write interrupted by exit or a
/// crash. Only at start: no flusher runs yet, and the DB lock keeps other instances out.
fn remove_bitfield_temps(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return; // no folder yet
    };
    for p in entries.flatten().map(|e| e.path()) {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if name.contains(".bitv.")
            && name.ends_with(".tmp")
            && let Err(e) = std::fs::remove_file(&p)
        {
            tracing::warn!(path = %p.display(), "cannot remove leftover bitfield temp file: {e}");
        }
    }
}

/// Validates file indices and the path policy; nothing touches the disk before this passes.
fn prepare(t: &ParsedTorrent, save_path: &Path, opts: &AddOptions) -> Result<Layout, EngineError> {
    if let Some(bad) = opts
        .files
        .iter()
        .flatten()
        .find(|&&i| i as usize >= t.files.len())
    {
        return Err(invalid(
            "files",
            format!("file index {bad} is out of range"),
        ));
    }
    Layout::new(save_path, t, &t.id)
}

fn detail_or(detail: String, err: &EngineError) -> String {
    if detail.is_empty() {
        err.to_string()
    } else {
        detail
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A poisoned lock means a panic elsewhere already; the data is still consistent enough to read.
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Lifecycle mapping (§4). Core states (pending, failed, completed) take precedence over librqbit's.
fn observe(e: &Entry) -> Observed {
    let Some((_, h)) = &e.rq else {
        let state = match (&e.failure, e.paused) {
            // librqbit runs a full check right after the add that is in flight.
            _ if e.installing => TorrentState::Checking { paused: e.paused },
            // Offline: a paused torrent is simply paused.
            (Some((DOWN, _)), true) if e.completed => TorrentState::Completed,
            (Some((DOWN, _)), true) => TorrentState::Paused,
            (Some((code, _)), _) => TorrentState::Error { code },
            (None, true) if e.completed => TorrentState::Completed,
            (None, true) => TorrentState::Paused,
            (None, false) => TorrentState::FetchingMetadata,
        };
        return Observed {
            state,
            detail: e.failure.as_ref().map(|(_, d)| d.clone()),
            stats: None,
        };
    };
    let st = h.stats();
    let (state, detail) = match st.state {
        TorrentStatsState::Initializing { paused } => (TorrentState::Checking { paused }, None),
        TorrentStatsState::Paused if e.completed => (TorrentState::Completed, None),
        TorrentStatsState::Paused if e.queued => (TorrentState::Queued, None),
        TorrentStatsState::Paused => (TorrentState::Paused, None),
        TorrentStatsState::Live if st.finished => (TorrentState::Seeding, None),
        TorrentStatsState::Live => (TorrentState::Downloading, None),
        TorrentStatsState::Error => h.with_state(|s| match s {
            ManagedTorrentState::Error(err) => (
                TorrentState::Error {
                    code: map_err(err).code(),
                },
                Some(format!("{err:#}")),
            ),
            // Changed since `stats()`; the next sample sees the new state.
            _ => (
                TorrentState::Error {
                    code: "core.engine",
                },
                st.error.clone(),
            ),
        }),
    };
    Observed {
        state,
        detail,
        stats: Some(st),
    }
}

fn summary(id: &TorrentId, e: &Entry, obs: &Observed) -> TorrentSummary {
    let st = obs.stats.as_ref();
    let live = st.and_then(|s| s.live.as_ref());
    let total_bytes = st.map_or_else(
        || {
            e.meta
                .as_ref()
                .map_or(0, |m| m.layout.files.iter().map(|f| f.len).sum())
        },
        |s| s.total_bytes,
    );
    let progress_bytes = st.map_or(0, |s| s.progress_bytes);
    let down_bps = live.map_or(0, |l| l.download_speed.as_bytes());
    let remaining = total_bytes.saturating_sub(progress_bytes);
    TorrentSummary {
        id: id.clone(),
        name: e.name.clone(),
        state: obs.state.clone(),
        save_path: e.save_path.clone(),
        total_bytes,
        progress_bytes,
        down_bps,
        up_bps: live.map_or(0, |l| l.upload_speed.as_bytes()),
        peers: live.map_or(0, |l| l.snapshot.peer_stats.live),
        scanning: e.scan_task.is_some(),
        verdict: e.verdict,
        scan_partial: e.scan_partial,
        queue_position: e.queue_pos,
        ratio: queue::ratio(e.transfer.total_up, e.transfer.total_down, total_bytes),
        eta_secs: (obs.state == TorrentState::Downloading && down_bps > 0)
            .then(|| remaining.div_ceil(down_bps)),
    }
}

/// Overwrite policy for an install (§3): our own files from an earlier successful add are
/// reused and re-checked; otherwise only an explicit `use_existing_files` allows it.
fn install_overwrite(owns_files: bool, opts: &AddOptions) -> bool {
    owns_files || opts.use_existing_files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_overwrites_only_own_or_adopted_files() {
        let adopt = AddOptions {
            use_existing_files: true,
            ..Default::default()
        };
        assert!(!install_overwrite(false, &AddOptions::default()));
        assert!(install_overwrite(true, &AddOptions::default()));
        assert!(install_overwrite(false, &adopt));
    }

    #[test]
    fn leftover_bitfield_temps_are_removed_and_bitfields_kept() {
        let d = tempfile::TempDir::new().unwrap();
        let keep = ["aa.bitv", "notes.tmp"];
        for n in keep.iter().chain(&["aa.bitv.00ff00ff00ff00ff.tmp"]) {
            std::fs::write(d.path().join(n), b"x").unwrap();
        }
        remove_bitfield_temps(d.path());
        let mut left: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, keep);
        remove_bitfield_temps(&d.path().join("missing")); // no folder: no panic
    }
}
