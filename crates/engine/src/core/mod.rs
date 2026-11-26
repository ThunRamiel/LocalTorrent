//! BitTorrent Core: the `Engine` facade over one librqbit `Session` (contracts.md §3, §4, §6, §8.4).
//!
//! librqbit's per-session `usize` ids never leave this module. Every mutating command holds
//! `cmd`, so commands, magnet installs and shutdown never interleave. Events are emitted while
//! holding `state`, which keeps `seq` consistent with `list_with_seq`.

mod input;
mod paths;

use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ListenerMode, ListenerOptions,
    ManagedTorrent, ManagedTorrentState, Session, SessionOptions, TorrentStats, TorrentStatsState,
    api::TorrentIdOrHash, dht::DhtPersistenceConfig,
};
use tokio::{sync::broadcast, task::JoinHandle};

use crate::api::{
    AddOptions, AddSource, CoreError, EngineConfig, EngineError, EngineEvent, EventKind, FileEntry,
    NetworkError, PeerInfo, SessionRates, StatsEntry, StorageError, TorrentDetails, TorrentId,
    TorrentState, TorrentSummary,
};

use input::{ParsedTorrent, parse_magnet, parse_torrent};
use paths::Layout;

/// Events buffered per subscriber before it gets `Lagged` (the adapter then emits `resync`).
const EVENT_BUFFER: usize = 1024;
/// Every n-th stats tick carries all torrents (§6).
const FULL_TICK_EVERY: u64 = 10;

pub type EventReceiver = broadcast::Receiver<EngineEvent>;

struct Meta {
    bytes: Vec<u8>,
    layout: Layout,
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
    /// `remove(delete_files)` deletes only then, and retries may overwrite them.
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
    /// Core-detected failure (code, detail) while `rq` is `None`.
    failure: Option<(&'static str, String)>,
    last_state: TorrentState,
    last_stats: Option<StatsEntry>,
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

pub struct Engine {
    me: Weak<Engine>,
    session: Arc<Session>,
    cfg: EngineConfig,
    state: Mutex<State>,
    cmd: tokio::sync::Mutex<()>,
    events: broadcast::Sender<EngineEvent>,
    seq: AtomicU64,
    closed: AtomicBool,
    sampler: Mutex<Option<JoinHandle<()>>>,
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

fn rq_id(e: &Entry) -> Option<usize> {
    e.rq.as_ref().map(|(i, _)| *i)
}

impl Engine {
    /// Starts one librqbit session on the current Tokio runtime.
    pub async fn start(cfg: EngineConfig) -> Result<Arc<Engine>, EngineError> {
        let s = &cfg.settings;
        // The default folder is ours to create; the UI also sends it as an explicit save_path.
        // A failure (e.g. Downloads redirected to an offline drive) must not stop the app:
        // the add-time save_path check reports it to the user instead.
        if let Err(e) = std::fs::create_dir_all(&s.download_dir) {
            tracing::warn!(dir = %s.download_dir.display(), "cannot create download folder: {e}");
        }
        let dht = s.dht.then(|| librqbit::DhtSessionConfig {
            persistence: Some(DhtPersistenceConfig {
                config_filename: Some(cfg.data_dir.join("dht").join("dht.json")),
                ..Default::default()
            }),
            ..Default::default()
        });
        let session = Session::new_with_opts(
            s.download_dir.clone(),
            SessionOptions {
                dht,
                // §8: no fastresume and no librqbit persistence until E6.
                fastresume: false,
                persistence: None,
                listen: Some(ListenerOptions {
                    // Upstream default; uTP is not yet stable upstream.
                    mode: ListenerMode::TcpOnly,
                    listen_addr: (cfg.listen_ip, s.listen_port).into(),
                    enable_upnp_port_forwarding: s.upnp,
                    ..Default::default()
                }),
                disable_local_service_discovery: !cfg.local_discovery,
                ..Default::default()
            },
        )
        .await
        .map_err(|e| {
            let bind = e
                .chain()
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
        })?;
        let engine = Arc::new_cyclic(|me| Engine {
            me: me.clone(),
            session,
            cfg,
            state: Mutex::default(),
            cmd: tokio::sync::Mutex::new(()),
            events: broadcast::channel(EVENT_BUFFER).0,
            seq: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            sampler: Mutex::default(),
        });
        *lock(&engine.sampler) = Some(tokio::spawn(sampler(Arc::downgrade(&engine))));
        Ok(engine)
    }

    pub fn subscribe(&self) -> EventReceiver {
        self.events.subscribe()
    }

    /// Stops accepting commands, cancels magnet resolution, stops the session. Persists nothing (no DB before E6).
    pub async fn shutdown(&self) -> Result<(), EngineError> {
        let _cmd = self.cmd.lock().await;
        if self.closed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let tasks: Vec<_> = lock(&self.state)
            .torrents
            .values_mut()
            .filter_map(|e| e.task.take())
            .collect();
        let sampler = lock(&self.sampler).take();
        for t in tasks.into_iter().chain(sampler) {
            t.abort();
            // Cancelled is the expected result; a panic was already reported by the task.
            let _ = t.await;
        }
        self.session.stop().await;
        Ok(())
    }

    fn check_open(&self) -> Result<(), EngineError> {
        match self.closed.load(Ordering::SeqCst) {
            true => Err(CoreError::Engine("engine is shut down".into()).into()),
            false => Ok(()),
        }
    }

    fn emit(&self, _held: &mut State, kind: EventKind) {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        // Err only means nobody is subscribed right now.
        let _ = self.events.send(EngineEvent { seq, kind });
    }

    pub async fn add(&self, src: AddSource, opts: AddOptions) -> Result<TorrentId, EngineError> {
        let _cmd = self.cmd.lock().await;
        self.check_open()?;
        let save_path = self.save_path(&opts)?;
        match src {
            AddSource::Magnet(s) => {
                let m = parse_magnet(&s)?;
                let mut g = lock(&self.state);
                if g.torrents.contains_key(&m.id) {
                    return Err(EngineError::AlreadyExists(m.id));
                }
                let mut e = Entry {
                    name: m.name.clone().unwrap_or_else(|| m.id.to_string()),
                    save_path,
                    paused: opts.paused,
                    opts,
                    magnet: Some(m.uri()),
                    meta: None,
                    owns_files: false,
                    installing: false,
                    rq: None,
                    task: None,
                    failure: None,
                    last_state: TorrentState::FetchingMetadata,
                    last_stats: None,
                };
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
                let rq = self
                    .add_to_session(&t.id, &bytes, &layout, &opts, opts.use_existing_files)
                    .await?;
                let e = Entry {
                    name: t.display_name(),
                    save_path,
                    paused: opts.paused,
                    opts,
                    magnet: None,
                    meta: Some(Arc::new(Meta { bytes, layout })),
                    owns_files: true,
                    installing: false,
                    rq: Some(rq),
                    task: None,
                    failure: None,
                    last_state: TorrentState::FetchingMetadata,
                    last_stats: None,
                };
                self.insert_and_announce(&mut lock(&self.state), t.id.clone(), e);
                Ok(t.id)
            }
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
            .unwrap_or_else(|| self.cfg.settings.download_dir.clone());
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
        layout.check_links()?;
        if !overwrite && let Some(p) = layout.first_existing_file() {
            return Err(StorageError::FileExists(p.to_path_buf()).into());
        }
        let before = layout.existing();
        let res = self
            .session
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
        let res = tokio::time::timeout(
            self.cfg.metadata_timeout,
            self.session.add_torrent(
                AddTorrent::from_url(magnet),
                Some(AddTorrentOptions {
                    list_only: true,
                    initial_peers: Some(peers).filter(|p| !p.is_empty()),
                    ..Default::default()
                }),
            ),
        )
        .await;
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
                    e.meta = Some(Arc::new(Meta { bytes, layout }));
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
                e.owns_files = true;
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
            e.last_state = state.clone();
            self.emit(
                g,
                EventKind::TorrentState {
                    id: id.clone(),
                    state,
                },
            );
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
            e.paused = true;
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
                self.session.pause(&h).await.map_err(|e| map_err(&e))?;
            }
        }
        self.refresh(&mut lock(&self.state), id);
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
            e.paused = false;
            let next = match &e.rq {
                Some((_, h)) => match h.with_state(|s| s.name()) {
                    "error" => {
                        // Cleared before `forget` so the sampler never reads the dead handle;
                        // `installing` keeps the state at Checking meanwhile.
                        e.installing = true;
                        Next::Readd(e.rq.take().expect("matched Some"))
                    }
                    "paused" | "initializing" => Next::Unpause(h.clone()),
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
            Next::Unpause(h) => self.session.unpause(&h).await.map_err(|e| map_err(&e)),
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
        res
    }

    async fn forget(&self, rq: usize) -> Result<(), EngineError> {
        self.session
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
            e.task.take()
        };
        if let Some(t) = task {
            t.abort();
            let _ = t.await; // cancelled; it holds no state we need
        }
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
        // Only files a successful add created (or adopted via use_existing_files) are ours.
        let failed = match (
            delete_files,
            entry.filter(|e| e.owns_files).and_then(|e| e.meta),
        ) {
            (true, Some(meta)) => meta.layout.delete_files(),
            _ => vec![],
        };
        match failed.is_empty() {
            true => Ok(()),
            false => Err(StorageError::PartialDelete(failed).into()),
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
        Ok(TorrentDetails {
            summary: summary(id, e, &obs),
            files,
            uploaded_bytes: st.map_or(0, |s| s.uploaded_bytes),
            hash_failed_pieces: live.map_or(0, |l| l.snapshot.hash_failed_pieces),
            error_detail: obs.detail.clone(),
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

    /// One sampler tick (§6): state transitions, stats diff, desired-state reconciliation.
    async fn sample(&self, full: bool) {
        let to_unpause = {
            let mut g = lock(&self.state);
            let mut changed = Vec::new();
            let mut rates = SessionRates::default();
            let mut transitions = Vec::new();
            let mut to_unpause = Vec::new();
            for (id, e) in g.torrents.iter_mut() {
                let obs = observe(e);
                if obs.state != e.last_state {
                    e.last_state = obs.state.clone();
                    transitions.push((id.clone(), obs.state.clone()));
                }
                if obs.state == TorrentState::Paused
                    && !e.paused
                    && let Some((_, h)) = &e.rq
                {
                    to_unpause.push((id.clone(), h.clone()));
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
                };
                if full || e.last_stats.as_ref() != Some(&entry) {
                    changed.push(entry.clone());
                }
                e.last_stats = Some(entry);
            }
            for (id, state) in transitions {
                self.emit(&mut g, EventKind::TorrentState { id, state });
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
            to_unpause
        };
        // Skip when a command runs; the next tick retries.
        if !to_unpause.is_empty()
            && let Ok(_cmd) = self.cmd.try_lock()
            && !self.closed.load(Ordering::SeqCst)
        {
            for (id, h) in to_unpause {
                // A command may have run since the snapshot: only act if still wanted.
                let still_wanted = lock(&self.state).torrents.get(&id).is_some_and(|e| {
                    !e.paused && e.rq.as_ref().is_some_and(|(_, cur)| Arc::ptr_eq(cur, &h))
                });
                if !still_wanted {
                    continue;
                }
                if let Err(e) = self.session.unpause(&h).await {
                    tracing::warn!(id = h.id(), "could not resume torrent: {e:#}");
                }
            }
        }
    }
}

async fn sampler(engine: Weak<Engine>) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    for n in 1u64.. {
        tick.tick().await;
        let Some(engine) = engine.upgrade() else {
            return;
        };
        engine.sample(n % FULL_TICK_EVERY == 0).await;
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

/// Lifecycle mapping (§4). Core states (pending, failed) take precedence over librqbit's.
fn observe(e: &Entry) -> Observed {
    let Some((_, h)) = &e.rq else {
        let state = match (&e.failure, e.paused) {
            // librqbit runs a full check right after the add that is in flight.
            _ if e.installing => TorrentState::Checking { paused: e.paused },
            (Some((code, _)), _) => TorrentState::Error { code },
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
}
