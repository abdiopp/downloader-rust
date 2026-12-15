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
use xdm_engine::{
    grab::Link, models::OnFinish, AddRequest, DownloadItem, DownloadState, EngineEvent, EventSink,
    Manager, MediaItem, Settings, VideoOptions,
};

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

/// Add one direct link, with optional details.
#[tauri::command]
fn add_url(
    mgr: State<'_, Manager>,
    url: String,
    filename: Option<String>,
    hash: Option<String>,
) -> Result<String, String> {
    if hash.as_deref().is_some_and(|h| !h.trim().is_empty() && xdm_engine::hash::parse(h).is_none()) {
        return Err("That checksum isn't a valid MD5, SHA-1, SHA-256, SHA-512 or CRC32".into());
    }
    Ok(mgr.add_request(AddRequest { url, filename, hash, ..Default::default() }))
}

/// Find and check the links in pasted text, without downloading them.
#[tauri::command]
async fn grab_links(mgr: State<'_, Manager>, text: String) -> Result<Vec<Link>, String> {
    Ok(mgr.grab_links(text).await)
}

/// Look up what a video page offers.
#[tauri::command]
async fn lookup_video(
    mgr: State<'_, Manager>,
    url: String,
) -> Result<xdm_engine::ytdlp::VideoInfo, String> {
    mgr.lookup_video(&url, None).await
}

#[derive(serde::Deserialize)]
struct VideoPick {
    url: String,
    title: String,
}

/// Queue one video, or several from a playlist into a folder of their own.
#[tauri::command]
fn add_videos(
    mgr: State<'_, Manager>,
    videos: Vec<VideoPick>,
    quality: String,
    options: VideoOptions,
    folder: Option<String>,
) {
    let dir = subfolder(&mgr, folder);
    // Each new download goes to the top of the list.
    for v in videos.into_iter().rev() {
        mgr.add_video(v.url, &v.title, Some(quality.clone()), options.clone(), None, dir.clone());
    }
}

#[tauri::command]
fn set_download_limit(mgr: State<'_, Manager>, id: String, rate: u64) {
    mgr.set_speed_limit(&id, rate);
}

#[derive(serde::Serialize)]
struct HelpersInfo {
    ready: bool,
    helpers: Vec<xdm_engine::helpers::Status>,
}

#[tauri::command]
fn get_helpers() -> HelpersInfo {
    HelpersInfo { ready: xdm_engine::helpers::is_ready(), helpers: xdm_engine::helpers::status() }
}

/// Returns the new version, or nothing if yt-dlp was up to date.
#[tauri::command]
async fn update_helpers(mgr: State<'_, Manager>) -> Result<Option<String>, String> {
    mgr.update_helpers().await
}

/// Copy the browser extension somewhere it can stay (a browser loads it from
/// that folder on every start) and show it.
#[tauri::command]
fn show_extension(app: AppHandle) -> Result<String, String> {
    let from = if cfg!(debug_assertions) {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../extension")
    } else {
        app.path().resource_dir().map_err(|e| e.to_string())?.join("extension")
    };
    let to = xdm_engine::default_data_dir().join("browser-extension");
    copy_dir(&from, &to).map_err(|e| format!("Couldn't copy the extension: {e}"))?;
    app.opener()
        .reveal_item_in_dir(to.join("manifest.json"))
        .map_err(|e| e.to_string())?;
    Ok(to.to_string_lossy().to_string())
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &target)?;
        } else {
            // Read and write, rather than copy, so no quarantine mark follows.
            std::fs::write(target, std::fs::read(e.path())?)?;
        }
    }
    Ok(())
}

/// A folder of the given name inside the download folder.
fn subfolder(mgr: &Manager, name: Option<String>) -> Option<String> {
    name.filter(|p| !p.trim().is_empty()).map(|p| {
        std::path::Path::new(&mgr.settings().download_dir)
            .join(xdm_engine::util::sanitize_filename(&p))
            .to_string_lossy()
            .to_string()
    })
}

/// Queue links chosen in the link grabber, optionally into a sub-folder.
#[tauri::command]
fn add_links(mgr: State<'_, Manager>, links: Vec<Link>, package: Option<String>) {
    let dir = subfolder(&mgr, package);
    for l in links {
        mgr.add_link(l, dir.clone());
    }
}

/// Add everything in a .torrent, metalink or link-list file.
#[tauri::command]
fn import_file(mgr: State<'_, Manager>, path: String) -> Result<usize, String> {
    mgr.import_file(std::path::Path::new(&path))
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
fn restart_download(mgr: State<'_, Manager>, id: String) {
    mgr.restart(&id);
}

#[tauri::command]
fn force_start(mgr: State<'_, Manager>, id: String) {
    mgr.force_start(&id);
}

#[tauri::command]
fn set_priority(mgr: State<'_, Manager>, id: String, priority: i8) {
    mgr.set_priority(&id, priority);
}

#[tauri::command]
fn set_url(mgr: State<'_, Manager>, id: String, url: String) -> Result<(), String> {
    mgr.set_url(&id, &url)
}

#[tauri::command]
fn pause_all(mgr: State<'_, Manager>) {
    mgr.pause_all();
}

#[tauri::command]
fn resume_all(mgr: State<'_, Manager>) {
    mgr.resume_all();
}

#[tauri::command]
fn clear_completed(mgr: State<'_, Manager>) {
    mgr.clear_completed();
}

#[tauri::command]
fn remove_download(mgr: State<'_, Manager>, id: String, delete_file: bool) {
    mgr.remove(&id, delete_file);
}

#[tauri::command]
fn grab_media(
    mgr: State<'_, Manager>,
    id: String,
    quality: Option<String>,
    options: Option<VideoOptions>,
) {
    mgr.grab_media(&id, quality, options.unwrap_or_default());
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
fn set_settings(mgr: State<'_, Manager>, settings: Settings) -> Result<(), String> {
    mgr.set_settings(settings)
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
    // insert() returns false if already present → we've already notified.
    // Recorded even when muted: it also marks the download as seen running.
    if !notified.lock().unwrap().insert(item.id.clone()) {
        return;
    }
    let enabled = app
        .try_state::<Manager>()
        .map(|m| m.settings().notify_on_download_start)
        .unwrap_or(false);
    if !enabled {
        return;
    }
    let _ = app
        .notification()
        .builder()
        .title("Download started")
        .body(&item.filename)
        .show();
}

/// Announce a download that just finished or failed.
fn maybe_notify_ended(app: &AppHandle, notified: &Arc<Mutex<HashSet<String>>>, item: &DownloadItem) {
    if !item.state.is_terminal() {
        return;
    }
    // Only for downloads seen running, and only once per run.
    if !notified.lock().unwrap().remove(&item.id) {
        return;
    }
    let enabled = app
        .try_state::<Manager>()
        .is_some_and(|m| m.settings().notify_on_download_finish);
    if !enabled {
        return;
    }
    let (title, body) = match (&item.state, &item.error) {
        (DownloadState::Failed, Some(e)) => ("Download failed", format!("{}\n{e}", item.filename)),
        (DownloadState::Failed, None) => ("Download failed", item.filename.clone()),
        _ => ("Download complete", item.filename.clone()),
    };
    let _ = app.notification().builder().title(title).body(body).show();
}

/// Keep the computer from idling to sleep while downloads run.
fn spawn_sleep_guard(mgr: Manager) {
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        let mut holder: Option<std::process::Child> = None;
        loop {
            let hold = mgr.settings().prevent_sleep && mgr.active_count() > 0;
            #[cfg(target_os = "macos")]
            match (&mut holder, hold) {
                (None, true) => {
                    // `-w`: ends with us, even if we crash.
                    holder = std::process::Command::new("/usr/bin/caffeinate")
                        .args(["-i", "-w", &std::process::id().to_string()])
                        .spawn()
                        .ok();
                }
                (Some(c), false) => {
                    let _ = c.kill();
                    let _ = c.wait();
                    holder = None;
                }
                _ => {}
            }
            #[cfg(windows)]
            {
                #[link(name = "kernel32")]
                extern "system" {
                    fn SetThreadExecutionState(flags: u32) -> u32;
                }
                const CONTINUOUS: u32 = 0x8000_0000;
                const SYSTEM_REQUIRED: u32 = 1;
                // SAFETY: plain flag call. The state belongs to this thread,
                // which lives as long as the app.
                unsafe {
                    SetThreadExecutionState(CONTINUOUS | if hold { SYSTEM_REQUIRED } else { 0 });
                }
            }
            #[cfg(not(any(target_os = "macos", windows)))]
            let _ = hold;
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
    });
}

/// Watch the clipboard for newly copied links and offer them in the UI.
#[cfg(target_os = "macos")]
fn spawn_clipboard_watch(app: AppHandle, mgr: Manager) {
    std::thread::spawn(move || {
        let mut last: Option<String> = None;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            if !mgr.settings().clipboard_monitor {
                last = None;
                continue;
            }
            let Ok(out) = std::process::Command::new("/usr/bin/pbpaste").output() else { continue };
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            // What was there before watching began isn't news.
            let Some(prev) = last.replace(text.clone()) else { continue };
            if prev == text || text.len() > 200_000 {
                continue;
            }
            if text.contains("magnet:?") || looks_downloadable(&text) {
                let _ = app.emit("clipboard-links", text);
            }
        }
    });
}

/// Offer file, video and torrent links, but not every copied web address.
#[cfg(target_os = "macos")]
fn looks_downloadable(text: &str) -> bool {
    use xdm_engine::{grab, DownloadKind, DownloadSource};
    grab::extract_urls(text).iter().any(|u| {
        let path = u.split(['?', '#']).next().unwrap_or("");
        let file = path.splitn(4, '/').nth(3).unwrap_or("");
        grab::is_metalink(u)
            || grab::detect_source(u, None) != DownloadSource::Http
            || (file.contains('.')
                && !matches!(
                    DownloadKind::from_filename(file),
                    DownloadKind::File | DownloadKind::Other
                ))
    })
}

/// Run the user's "when everything has finished" choice. It applies once:
/// otherwise the computer would go to sleep after every later download too.
fn on_queue_finished(app: &AppHandle) {
    let Some(mgr) = app.try_state::<Manager>() else { return };
    let mut s = mgr.settings();
    let action = std::mem::take(&mut s.on_finish);
    if action == OnFinish::Nothing {
        return;
    }
    let _ = mgr.set_settings(s.clone());
    let _ = app.emit("settings-changed", s);
    match action {
        OnFinish::Nothing => {}
        OnFinish::Quit => app.exit(0),
        OnFinish::Shutdown => {
            // Both give the user a minute to call it off.
            #[cfg(target_os = "macos")]
            let _ = std::process::Command::new("/usr/bin/osascript")
                .args(["-e", "tell application \"loginwindow\" to «event aevtrsdn»"])
                .spawn();
            #[cfg(windows)]
            let _ = std::process::Command::new("shutdown.exe").args(["/s", "/t", "60"]).spawn();
        }
        OnFinish::Sleep => {
            #[cfg(target_os = "macos")]
            let _ = std::process::Command::new("/usr/bin/pmset").arg("sleepnow").spawn();
            #[cfg(windows)]
            let _ = std::process::Command::new("rundll32.exe")
                .args(["powrprof.dll,SetSuspendState", "0,1,0"])
                .spawn();
        }
    }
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
                    maybe_notify_ended(&app_handle, &notified, &item);
                    let _ = app_handle.emit("download-updated", item);
                }
                EngineEvent::DownloadRemoved(id) => {
                    notified.lock().unwrap().remove(&id);
                    let _ = app_handle.emit("download-removed", id);
                }
                EngineEvent::MediaChanged => {
                    let _ = app_handle.emit("media-changed", ());
                }
                EngineEvent::HelpersChanged => {
                    let _ = app_handle.emit("helpers-changed", ());
                }
                EngineEvent::QueueFinished => on_queue_finished(&app_handle),
            });

            // The installer carries yt-dlp, ffmpeg and Deno; they are unpacked
            // into the data folder on first launch.
            let shipped = if cfg!(debug_assertions) {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("helpers")
            } else {
                app.path().resource_dir().map(|d| d.join("helpers")).unwrap_or_default()
            };
            let data_dir = xdm_engine::default_data_dir();
            xdm_engine::helpers::init(data_dir.join("helpers"), shipped);

            let manager = Manager::new(data_dir, rt_handle(), sink);
            app.manage(manager.clone());
            manager.spawn_helpers();
            spawn_sleep_guard(manager.clone());
            #[cfg(target_os = "macos")]
            spawn_clipboard_watch(app.handle().clone(), manager.clone());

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
            grab_links,
            add_links,
            import_file,
            restart_download,
            force_start,
            set_priority,
            set_url,
            pause_all,
            resume_all,
            clear_completed,
            list_torrent_files,
            pause_download,
            resume_download,
            retry_download,
            remove_download,
            grab_media,
            lookup_video,
            add_videos,
            set_download_limit,
            get_helpers,
            update_helpers,
            show_extension,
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
