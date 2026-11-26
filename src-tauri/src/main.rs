// No console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Vendor patch 4 (see vendor/rqbit/VENDOR.md) only works with unwinding panics.
#[cfg(panic = "abort")]
compile_error!("LocalTorrent must be built with panic = \"unwind\"");

use engine::api::{Settings, UiError};
use tauri::Manager;
use tracing_subscriber::{EnvFilter, fmt, layer::SubscriberExt, util::SubscriberInitExt};

/// shortcut: returns defaults until settings persistence exists (E6).
#[tauri::command]
fn get_settings(app: tauri::AppHandle) -> Result<Settings, UiError> {
    tracing::debug!("ipc get_settings");
    let dir = app
        .path()
        .download_dir()
        .map(|d| d.join("LocalTorrent"))
        .map_err(|e| engine::api::EngineError::Internal(format!("no download dir: {e}")))?;
    Ok(Settings::with_download_dir(dir))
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
    tauri::Builder::default()
        .setup(|app| {
            let guard = init_logging(app)?;
            // Keep the guard alive for the app's lifetime so buffered log lines are flushed.
            app.manage(guard);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![get_settings])
        .run(tauri::generate_context!())
        .expect("error while running LocalTorrent");
}
