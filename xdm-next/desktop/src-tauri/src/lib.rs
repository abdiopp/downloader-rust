//! The Tauri application layer.
//!
//! It owns a dedicated tokio runtime, constructs the [`Manager`], starts the
//! browser bridge, forwards engine events into the WebView, and exposes a set
//! of `#[tauri::command]`s the React UI calls through `invoke`.

use std::sync::{Arc, OnceLock};

use tauri::{AppHandle, Emitter, Manager as _, State};
use tauri_plugin_opener::OpenerExt;
use xdm_engine::{DownloadItem, EngineEvent, EventSink, Manager, MediaItem, Settings};

/// A long-lived multi-threaded tokio runtime for all engine work.
static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

fn rt_handle() -> tokio::runtime::Handle {
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("xdm-engine")
            .build()
            .expect("failed to build tokio runtime")
    })
    .handle()
    .clone()
}

// ---- commands -----------------------------------------------------------

#[tauri::command]
fn get_downloads(mgr: State<'_, Manager>) -> Vec<DownloadItem> {
    mgr.list()
}

#[tauri::command]
fn get_media(mgr: State<'_, Manager>) -> Vec<MediaItem> {
    mgr.media_list()
}

#[tauri::command]
fn add_url(mgr: State<'_, Manager>, url: String, filename: Option<String>) -> String {
    let url = url.trim().to_string();
    // Magnet links and .torrent files go to the BitTorrent engine.
    if xdm_engine::torrent::is_torrent_input(&url) {
        return mgr.add_torrent(url, None);
    }
    mgr.add(
        url,
        filename.filter(|s| !s.trim().is_empty()),
        std::collections::HashMap::new(),
        None,
        None,
    )
}

#[tauri::command]
fn add_torrent(mgr: State<'_, Manager>, input: String, only_files: Option<Vec<usize>>) -> String {
    mgr.add_torrent(input, only_files)
}

/// Resolve a torrent's file list (without downloading) for the file picker.
#[tauri::command]
async fn list_torrent_files(
    mgr: State<'_, Manager>,
    input: String,
) -> Result<xdm_engine::torrent::TorrentInfo, String> {
    mgr.list_torrent_files(input).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn pause_download(mgr: State<'_, Manager>, id: String) {
    mgr.pause(&id);
}

#[tauri::command]
fn resume_download(mgr: State<'_, Manager>, id: String) {
    mgr.resume(&id);
}

#[tauri::command]
fn retry_download(mgr: State<'_, Manager>, id: String) {
    mgr.retry(&id);
}

#[tauri::command]
fn remove_download(mgr: State<'_, Manager>, id: String, delete_file: bool) {
    mgr.remove(&id, delete_file);
}

#[tauri::command]
fn grab_media(mgr: State<'_, Manager>, id: String, quality: Option<String>) {
    mgr.grab_media(&id, quality);
}

#[tauri::command]
fn clear_media(mgr: State<'_, Manager>) {
    mgr.clear_media();
}

#[tauri::command]
fn get_settings(mgr: State<'_, Manager>) -> Settings {
    mgr.settings()
}

#[tauri::command]
fn set_settings(mgr: State<'_, Manager>, settings: Settings) {
    mgr.set_settings(settings);
}

#[tauri::command]
fn bridge_port() -> u16 {
    xdm_bridge::BRIDGE_PORT
}

/// Open a downloaded file with the OS default application.
///
/// Uses the opener plugin's Rust API directly, which — unlike the JS `openPath`
/// command — is not gated by an IPC path scope, so any download location works.
#[tauri::command]
fn open_file(app: AppHandle, path: String) -> Result<(), String> {
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| e.to_string())
}

/// Reveal a downloaded file in the system file manager (Finder/Explorer).
#[tauri::command]
fn reveal_file(app: AppHandle, path: String) -> Result<(), String> {
    app.opener()
        .reveal_item_in_dir(path)
        .map_err(|e| e.to_string())
}

/// Application entry point invoked from `main`.
pub fn run() {
    // Surface engine/bridge logs (yt-dlp command, output paths, errors) in the
    // terminal running the app. Override with RUST_LOG=debug for more detail.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                "xdm_engine=info,xdm_bridge=info,xdm_app=info".into()
            }),
        )
        .try_init();

    // Ensure the runtime exists before Tauri starts.
    let handle = rt_handle();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(move |app| {
            let app_handle = app.handle().clone();

            // Bridge engine events → WebView events. `MediaChanged` carries no
            // payload; the UI re-fetches the media list on receipt.
            let sink: EventSink = Arc::new(move |ev: EngineEvent| match ev {
                EngineEvent::DownloadUpdated(item) => {
                    let _ = app_handle.emit("download-updated", item);
                }
                EngineEvent::DownloadRemoved(id) => {
                    let _ = app_handle.emit("download-removed", id);
                }
                EngineEvent::MediaChanged => {
                    let _ = app_handle.emit("media-changed", ());
                }
            });

            // Point the engine at the bundled binaries dir (yt-dlp) so it can
            // resolve streaming-site downloads. In dev this is the crate's
            // `binaries/`; in a bundle it's the app resource directory.
            let bin_dir = if cfg!(debug_assertions) {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("binaries")
            } else {
                app.path()
                    .resource_dir()
                    .map(|d| d.join("binaries"))
                    .unwrap_or_default()
            };
            std::env::set_var("XDM_BIN_DIR", &bin_dir);

            let data_dir = xdm_engine::default_data_dir();
            let manager = Manager::new(data_dir, rt_handle(), sink);
            app.manage(manager.clone());

            // Start the browser-integration bridge if enabled.
            if manager.settings().bridge_enabled {
                let m = manager.clone();
                rt_handle().spawn(async move {
                    if let Err(e) = xdm_bridge::serve(m, xdm_bridge::BRIDGE_PORT).await {
                        tracing::error!("bridge server error: {e}");
                    }
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_downloads,
            get_media,
            add_url,
            add_torrent,
            list_torrent_files,
            pause_download,
            resume_download,
            retry_download,
            remove_download,
            grab_media,
            clear_media,
            get_settings,
            set_settings,
            bridge_port,
            open_file,
            reveal_file,
        ])
        .run(tauri::generate_context!())
        .expect("error while running XDM Next");

    // Keep the runtime handle alive for the program's lifetime.
    let _ = handle;
}
