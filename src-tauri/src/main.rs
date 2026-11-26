//! Thin adapter (contracts.md §1): Tauri commands → `Engine`, engine events → `engine://event`.

// No console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Vendor patch 4 (see vendor/rqbit/VENDOR.md) only works with unwinding panics.
#[cfg(panic = "abort")]
compile_error!("LocalTorrent must be built with panic = \"unwind\"");

use std::sync::{Arc, Mutex};

use engine::{
    Engine,
    api::{
        AddOptions, AddSource, EngineConfig, EngineError, EngineEvent, EventKind, Language, Limits,
        PeerInfo, Settings, Theme, TorrentDetails, TorrentId, TorrentSummary, UiError,
    },
};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};
use tokio::sync::broadcast::error::RecvError;
use tracing_subscriber::{EnvFilter, fmt, layer::SubscriberExt, util::SubscriberInitExt};

const EVENT_CHANNEL: &str = "engine://event";
/// .torrent files are capped at 10 MiB by core; base64 adds a third.
const MAX_TORRENT_B64: usize = 14 * 1024 * 1024;

struct AppState {
    engine: Arc<Engine>,
    // shortcut: settings live in memory until Storage persists them (E6).
    settings: Mutex<Settings>,
}

type Cmd<T> = Result<T, UiError>;

#[tauri::command]
async fn add_magnet(st: State<'_, AppState>, uri: String, opts: AddOptions) -> Cmd<TorrentId> {
    Ok(st.engine.add(AddSource::Magnet(uri), opts).await?)
}

#[tauri::command]
async fn add_torrent_file(
    st: State<'_, AppState>,
    bytes: String,
    opts: AddOptions,
) -> Cmd<TorrentId> {
    if bytes.len() > MAX_TORRENT_B64 {
        return Err(invalid("bytes", "torrent file is larger than 10 MiB"));
    }
    let raw = data_encoding::BASE64
        .decode(bytes.as_bytes())
        .map_err(|_| invalid("bytes", "not valid base64"))?;
    Ok(st.engine.add(AddSource::TorrentFile(raw), opts).await?)
}

#[tauri::command]
async fn pause(st: State<'_, AppState>, id: TorrentId) -> Cmd<()> {
    Ok(st.engine.pause(&id).await?)
}

#[tauri::command]
async fn resume(st: State<'_, AppState>, id: TorrentId) -> Cmd<()> {
    Ok(st.engine.resume(&id).await?)
}

#[tauri::command]
async fn remove(st: State<'_, AppState>, id: TorrentId, delete_files: bool) -> Cmd<()> {
    Ok(st.engine.remove(&id, delete_files).await?)
}

#[derive(Serialize)]
struct Snapshot {
    seq: u64,
    torrents: Vec<TorrentSummary>,
}

#[tauri::command]
fn list_torrents(st: State<'_, AppState>) -> Snapshot {
    let (seq, torrents) = st.engine.list_with_seq();
    Snapshot { seq, torrents }
}

#[tauri::command]
fn torrent_details(st: State<'_, AppState>, id: TorrentId) -> Cmd<TorrentDetails> {
    Ok(st.engine.details(&id)?)
}

#[tauri::command]
fn torrent_peers(st: State<'_, AppState>, id: TorrentId) -> Cmd<Vec<PeerInfo>> {
    Ok(st.engine.peers(&id)?)
}

#[tauri::command]
fn get_settings(st: State<'_, AppState>) -> Settings {
    st.settings.lock().unwrap().clone()
}

/// The download folder is not changeable here yet: the session reads it once at start.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SettingsPatch {
    language: Option<Language>,
    theme: Option<Theme>,
    limits: Option<Limits>,
    listen_port: Option<u16>,
    dht: Option<bool>,
    upnp: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsUpdate {
    settings: Settings,
    restart_required: Vec<&'static str>,
}

#[tauri::command]
fn update_settings(st: State<'_, AppState>, patch: SettingsPatch) -> Cmd<SettingsUpdate> {
    let mut s = st.settings.lock().unwrap();
    if let Some(v) = patch.listen_port
        && v != 0
        && v < 1024
    {
        return Err(invalid(
            "listenPort",
            "use 0 (any) or a port from 1024 to 65535",
        ));
    }
    let mut restart = Vec::new();
    if let Some(v) = patch.language {
        s.language = v;
    }
    if let Some(v) = patch.theme {
        s.theme = v;
    }
    // shortcut: limits are stored but not applied to the session until E7.
    if let Some(v) = patch.limits {
        s.limits = v;
    }
    // These are read only when the session starts (contracts.md §13).
    if let Some(v) = patch.listen_port.filter(|v| *v != s.listen_port) {
        s.listen_port = v;
        restart.push("listenPort");
    }
    if let Some(v) = patch.dht.filter(|v| *v != s.dht) {
        s.dht = v;
        restart.push("dht");
    }
    if let Some(v) = patch.upnp.filter(|v| *v != s.upnp) {
        s.upnp = v;
        restart.push("upnp");
    }
    Ok(SettingsUpdate {
        settings: s.clone(),
        restart_required: restart,
    })
}

fn invalid(field: &'static str, reason: &str) -> UiError {
    EngineError::InvalidInput {
        field,
        reason: reason.into(),
    }
    .into()
}

/// Forwards engine events to the UI. If this consumer lags, events were dropped, so we emit
/// `resync` and the UI reloads (contracts.md §6); the UI handles resync regardless of seq.
async fn forward_events(app: tauri::AppHandle, mut rx: engine::EventReceiver) {
    loop {
        let ev = match rx.recv().await {
            Ok(ev) => ev,
            Err(RecvError::Lagged(n)) => {
                tracing::warn!(
                    dropped = n,
                    "UI event forwarder lagged; asking UI to resync"
                );
                EngineEvent {
                    seq: 0,
                    kind: EventKind::Resync,
                }
            }
            Err(RecvError::Closed) => break,
        };
        if let Err(e) = app.emit(EVENT_CHANNEL, ev) {
            tracing::error!("emitting engine event failed: {e}");
        }
    }
}

fn init_logging(
    app: &tauri::App,
) -> Result<tracing_appender::non_blocking::WorkerGuard, Box<dyn std::error::Error>> {
    let dir = app.path().app_log_dir()?;
    std::fs::create_dir_all(&dir)?;
    let (file, guard) = tracing_appender::non_blocking(
        tracing_appender::rolling::Builder::new()
            .rotation(tracing_appender::rolling::Rotation::DAILY)
            .filename_prefix("localtorrent")
            .filename_suffix("log")
            .max_log_files(14)
            .build(&dir)?,
    );
    let filter =
        EnvFilter::try_from_env("LOCALTORRENT_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_writer(std::io::stderr))
        .with(fmt::layer().with_ansi(false).with_writer(file))
        .try_init()?;
    tracing::info!(version = env!("CARGO_PKG_VERSION"), log_dir = %dir.display(), "LocalTorrent starting");
    Ok(guard)
}

fn main() {
    let app = tauri::Builder::default()
        .setup(|app| {
            let guard = init_logging(app)?;
            // Keep the guard alive for the app's lifetime so buffered log lines are flushed.
            app.manage(guard);

            let download_dir = app.path().download_dir()?.join("LocalTorrent");
            let settings = Settings::with_download_dir(download_dir);
            let cfg = EngineConfig::new(app.path().app_local_data_dir()?, settings.clone());
            let engine = tauri::async_runtime::block_on(Engine::start(cfg))
                .map_err(|e| format!("engine failed to start: {e}"))?;
            tauri::async_runtime::spawn(forward_events(app.handle().clone(), engine.subscribe()));
            app.manage(AppState {
                engine,
                settings: Mutex::new(settings),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            add_magnet,
            add_torrent_file,
            pause,
            resume,
            remove,
            list_torrents,
            torrent_details,
            torrent_peers,
            get_settings,
            update_settings,
        ])
        .build(tauri::generate_context!())
        .expect("error while building LocalTorrent");

    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event
            && let Some(st) = handle.try_state::<AppState>()
        {
            if let Err(e) = tauri::async_runtime::block_on(st.engine.shutdown()) {
                tracing::error!("engine shutdown failed: {e}");
            }
            tracing::info!("LocalTorrent stopped");
        }
    });
}
