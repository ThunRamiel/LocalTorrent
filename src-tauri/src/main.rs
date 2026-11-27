//! Thin adapter (contracts.md §1): Tauri commands → `Engine`, engine events → `engine://event`.

// No console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Vendor patch 4 (see vendor/rqbit/VENDOR.md) only works with unwinding panics.
#[cfg(panic = "abort")]
compile_error!("LocalTorrent must be built with panic = \"unwind\"");

use std::sync::Arc;

use engine::{
    Engine,
    api::{
        AddOptions, AddSource, EngineConfig, EngineError, EngineEvent, EngineInfo, EventKind,
        FileIndex, NetInterface, NetworkStatus, PeerInfo, QuarantineEntry, QuarantineId, Settings,
        SettingsPatch, SettingsUpdate, TorrentDetails, TorrentId, TorrentOptions, TorrentSecurity,
        TorrentSummary, UiError,
    },
};
use serde::Serialize;
use tauri::{Emitter, Manager, State};
use tokio::sync::broadcast::error::RecvError;
use tracing_subscriber::{EnvFilter, fmt, layer::SubscriberExt, util::SubscriberInitExt};

const EVENT_CHANNEL: &str = "engine://event";
/// .torrent files are capped at 10 MiB by core; base64 adds a third.
const MAX_TORRENT_B64: usize = 14 * 1024 * 1024;

struct AppState {
    engine: Arc<Engine>,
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
    st.engine.settings()
}

#[tauri::command]
async fn update_settings(st: State<'_, AppState>, patch: SettingsPatch) -> Cmd<SettingsUpdate> {
    Ok(st.engine.update_settings(patch).await?)
}

#[tauri::command]
async fn set_file_selection(
    st: State<'_, AppState>,
    id: TorrentId,
    files: Vec<FileIndex>,
) -> Cmd<()> {
    Ok(st.engine.set_file_selection(&id, files).await?)
}

#[tauri::command]
async fn set_torrent_options(
    st: State<'_, AppState>,
    id: TorrentId,
    options: TorrentOptions,
) -> Cmd<()> {
    Ok(st.engine.set_torrent_options(&id, options).await?)
}

#[tauri::command]
async fn move_in_queue(st: State<'_, AppState>, id: TorrentId, position: u32) -> Cmd<()> {
    Ok(st.engine.move_in_queue(&id, position).await?)
}

#[tauri::command]
fn list_network_interfaces(st: State<'_, AppState>) -> Cmd<Vec<NetInterface>> {
    Ok(st.engine.list_network_interfaces()?)
}

#[tauri::command]
fn security_report(st: State<'_, AppState>, id: TorrentId) -> Cmd<TorrentSecurity> {
    Ok(st.engine.security_report(&id)?)
}

#[tauri::command]
fn network_status(st: State<'_, AppState>) -> NetworkStatus {
    st.engine.network_status()
}

#[tauri::command]
async fn deepguard_status(st: State<'_, AppState>) -> Cmd<EngineInfo> {
    Ok(st.engine.deepguard_status().await?)
}

#[tauri::command]
async fn rescan(st: State<'_, AppState>, id: TorrentId) -> Cmd<()> {
    Ok(st.engine.rescan(&id).await?)
}

#[tauri::command]
fn list_quarantine(st: State<'_, AppState>) -> Cmd<Vec<QuarantineEntry>> {
    Ok(st.engine.list_quarantine()?)
}

#[tauri::command]
async fn quarantine_restore(st: State<'_, AppState>, quarantine_id: QuarantineId) -> Cmd<()> {
    Ok(st.engine.quarantine_restore(quarantine_id).await?)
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

/// Tells the user a second copy cannot start (no window exists yet) and exits cleanly.
fn already_running() -> ! {
    tracing::warn!("another LocalTorrent instance holds the database; exiting");
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW};
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let text = wide(
            "LocalTorrent is already running. Use the open window.\n\nLocalTorrent już działa. Użyj otwartego okna.",
        );
        let title = wide("LocalTorrent");
        // SAFETY: both buffers are NUL-terminated UTF-16 and outlive the call; null owner is allowed.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONINFORMATION,
            )
        };
    }
    std::process::exit(0)
}

fn main() {
    let app = tauri::Builder::default()
        .setup(|app| {
            let guard = init_logging(app)?;
            // Keep the guard alive for the app's lifetime so buffered log lines are flushed.
            app.manage(guard);

            let download_dir = app.path().download_dir()?.join("LocalTorrent");
            // Defaults only: saved settings in the engine's database take precedence (E6).
            let defaults = Settings::with_download_dir(download_dir);
            let cfg = EngineConfig::new(app.path().app_local_data_dir()?, defaults);
            let engine = match tauri::async_runtime::block_on(Engine::start(cfg)) {
                Ok(engine) => engine,
                // The engine holds an exclusive DB lock, so this means another instance is running.
                Err(e) if e.code() == "storage.file_locked" => already_running(),
                Err(e) => return Err(format!("engine failed to start: {e}").into()),
            };
            tauri::async_runtime::spawn(forward_events(app.handle().clone(), engine.subscribe()));
            app.manage(AppState { engine });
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
            set_file_selection,
            set_torrent_options,
            move_in_queue,
            list_network_interfaces,
            security_report,
            rescan,
            list_quarantine,
            quarantine_restore,
            network_status,
            deepguard_status,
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
