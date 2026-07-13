//! The Tauri application layer.
//!
//! It owns a dedicated tokio runtime, constructs the [`Manager`], starts the
//! browser bridge, forwards engine events into the WebView, and exposes a set
//! of `#[tauri::command]`s the React UI calls through `invoke`.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager as _, State, WindowEvent};
use tauri_plugin_notification::NotificationExt;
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

/// Fire a one-shot "download started" system notification the first time a
/// download becomes active. De-duplicated by id and gated by the user setting,
/// so it works even while the app runs hidden in the background.
fn maybe_notify_started(
    app: &AppHandle,
    notified: &Arc<Mutex<HashSet<String>>>,
    item: &DownloadItem,
) {
    if !item.state.is_active() {
        return;
    }
    let enabled = app
        .try_state::<Manager>()
        .map(|m| m.settings().notify_on_download_start)
        .unwrap_or(false);
    if !enabled {
        return;
    }
    // insert() returns false if already present → we've already notified.
    if !notified.lock().unwrap().insert(item.id.clone()) {
        return;
    }
    let _ = app
        .notification()
        .builder()
        .title("Download started")
        .body(&item.filename)
        .show();
}

/// Bring the main window back to the foreground (from the tray).
fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        // Re-assert a normal dock presence while the window is visible (macOS).
        #[cfg(target_os = "macos")]
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    }
}

/// Whether the app should keep running in the background (tray) when the main
/// window is closed. Falls back to `true` if settings aren't ready yet.
fn run_in_background(app: &AppHandle) -> bool {
    app.try_state::<Manager>()
        .map(|m| m.settings().run_in_background)
        .unwrap_or(true)
}

/// Apply the dock/taskbar visibility that matches the background setting. On
/// macOS a background app uses the "Accessory" policy so it has no dock icon.
fn apply_activation_policy(app: &AppHandle, background: bool) {
    #[cfg(target_os = "macos")]
    {
        let policy = if background {
            tauri::ActivationPolicy::Accessory
        } else {
            tauri::ActivationPolicy::Regular
        };
        let _ = app.set_activation_policy(policy);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, background);
    }
}

/// Build the system-tray (menu-bar) icon so the app stays reachable while
/// running in the background with its window hidden.
fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open XDM Next", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit XDM Next", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;

    let mut builder = TrayIconBuilder::with_id("xdm-tray")
        .tooltip("XDM Next")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main_window(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            // A left click on the tray icon reopens the window.
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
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
        .plugin(tauri_plugin_notification::init())
        .setup(move |app| {
            let app_handle = app.handle().clone();

            // Download IDs we've already announced, so each download triggers at
            // most one "started" notification (state ticks over many times).
            let notified: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));

            // Bridge engine events → WebView events. `MediaChanged` carries no
            // payload; the UI re-fetches the media list on receipt.
            let sink: EventSink = Arc::new(move |ev: EngineEvent| match ev {
                EngineEvent::DownloadUpdated(item) => {
                    maybe_notify_started(&app_handle, &notified, &item);
                    let _ = app_handle.emit("download-updated", item);
                }
                EngineEvent::DownloadRemoved(id) => {
                    notified.lock().unwrap().remove(&id);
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

            // A tray icon keeps the app reachable while it runs in the
            // background, and lets the window be closed without quitting. The
            // dock/taskbar icon stays visible while a window is open and is
            // dropped only once the app is hidden to the tray (see below).
            build_tray(app.handle())?;

            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the main window drops it to the tray instead of quitting,
            // so downloads keep running in the background. A real quit goes
            // through the tray menu (which calls `app.exit`).
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                if window.label() == "main" && run_in_background(app) {
                    api.prevent_close();
                    let _ = window.hide();
                    apply_activation_policy(app, true);
                }
            }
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
