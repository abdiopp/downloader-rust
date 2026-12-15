//! Core data models shared across the download engine and the app layer.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Lifecycle state of a single download.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadState {
    /// Queued but not yet started (waiting for a free slot).
    #[default]
    Queued,
    /// Probing the URL for size / range support / filename.
    Connecting,
    /// Actively transferring bytes.
    Downloading,
    /// Muxing / merging / converting after transfer (e.g. HLS/DASH).
    Assembling,
    /// User paused; resumable.
    Paused,
    /// Finished successfully.
    Completed,
    /// Failed with an error (see `error`).
    Failed,
}

impl DownloadState {
    pub fn is_active(self) -> bool {
        matches!(
            self,
            DownloadState::Connecting
                | DownloadState::Downloading
                | DownloadState::Assembling
        )
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, DownloadState::Completed | DownloadState::Failed)
    }
}

/// Kind of source, used purely for UI categorisation / icons.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadKind {
    File,
    Video,
    Audio,
    Document,
    Archive,
    Image,
    Program,
    #[default]
    Other,
}

impl DownloadKind {
    /// Best-effort classification from a filename extension.
    pub fn from_filename(name: &str) -> Self {
        let ext = name
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "flv" | "m4v" | "ts" | "m3u8" | "mpd" => {
                DownloadKind::Video
            }
            "mp3" | "wav" | "flac" | "m4a" | "ogg" | "aac" | "opus" => DownloadKind::Audio,
            "pdf" | "epub" | "mobi" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" => {
                DownloadKind::Document
            }
            "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "iso" => DownloadKind::Archive,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" => DownloadKind::Image,
            "exe" | "msi" | "dmg" | "pkg" | "apk" | "deb" | "rpm" | "appimage" => {
                DownloadKind::Program
            }
            "" => DownloadKind::Other,
            _ => DownloadKind::File,
        }
    }

    /// Sub-folder used when downloads are sorted by category.
    pub fn folder(self) -> &'static str {
        match self {
            DownloadKind::Video => "Video",
            DownloadKind::Audio => "Audio",
            DownloadKind::Document => "Documents",
            DownloadKind::Archive => "Archives",
            DownloadKind::Image => "Images",
            DownloadKind::Program => "Programs",
            DownloadKind::File | DownloadKind::Other => "Other",
        }
    }
}

/// How a download is fetched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadSource {
    /// Direct HTTP(S) transfer by the built-in segmented engine.
    Http,
    /// Resolved and downloaded via the bundled `yt-dlp` (streaming sites).
    Ytdlp,
    /// BitTorrent magnet link or `.torrent` file (via the embedded engine).
    Torrent,
}

impl Default for DownloadSource {
    fn default() -> Self {
        DownloadSource::Http
    }
}

/// One contiguous byte range being fetched by a single connection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Segment {
    /// Absolute start offset within the final file (inclusive).
    pub start: u64,
    /// Absolute end offset within the final file (inclusive).
    pub end: u64,
    /// Bytes already written for this segment.
    pub downloaded: u64,
}

impl Segment {
    pub fn new(start: u64, end: u64) -> Self {
        Segment {
            start,
            end,
            downloaded: 0,
        }
    }

    /// Total size of the segment's byte range.
    pub fn size(&self) -> u64 {
        self.end - self.start + 1
    }

    /// Whether this segment has fully transferred.
    pub fn is_complete(&self) -> bool {
        self.downloaded >= self.size()
    }

    /// Next absolute offset to request (start + already downloaded).
    pub fn current_offset(&self) -> u64 {
        self.start + self.downloaded
    }
}

/// The persisted, serialisable representation of a download.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DownloadItem {
    pub id: String,
    pub url: String,
    pub filename: String,
    /// Absolute path of the target file on disk.
    pub save_path: String,
    pub kind: DownloadKind,
    pub state: DownloadState,
    /// How this download is fetched (direct HTTP vs. yt-dlp).
    #[serde(default)]
    pub source: DownloadSource,
    /// yt-dlp quality/format key (best/1080/720/…/mp3/m4a). None = default.
    #[serde(default)]
    pub quality: Option<String>,
    /// Container, subtitles and extras for yt-dlp downloads.
    #[serde(default)]
    pub video: VideoOptions,
    /// Speed limit for this download alone in bytes/sec (0 = none).
    #[serde(default)]
    pub speed_limit: u64,
    /// Total size in bytes, if known (0 = unknown).
    pub total_size: u64,
    /// Bytes transferred so far.
    pub downloaded: u64,
    /// Whether the server supports HTTP range requests (resume + parallel).
    pub resumable: bool,
    /// Per-connection byte ranges. Empty for single-stream downloads.
    pub segments: Vec<Segment>,
    /// Extra request headers captured by the browser extension.
    #[serde(default)]
    pub headers: HashMap<String, String>,
    /// Cookie header value, if captured.
    #[serde(default)]
    pub cookie: Option<String>,
    /// Referrer page.
    #[serde(default)]
    pub referrer: Option<String>,
    /// Unix millis of creation.
    pub created_at: u64,
    /// Instantaneous speed in bytes/sec (transient, not persisted meaningfully).
    #[serde(default)]
    pub speed: u64,
    /// Human-readable error, when `state == Failed`.
    #[serde(default)]
    pub error: Option<String>,
    // ---- torrent-only fields (0 for other sources) ----
    /// Connected peers.
    #[serde(default)]
    pub peers: u32,
    /// Total bytes uploaded (seeding).
    #[serde(default)]
    pub uploaded: u64,
    /// Instantaneous upload speed in bytes/sec.
    #[serde(default)]
    pub upload_speed: u64,
    /// Selected file indices for a multi-file torrent (None = all files).
    #[serde(default)]
    pub torrent_files: Option<Vec<usize>>,
    /// Folder the torrent's files live in, once known.
    #[serde(default)]
    pub torrent_dir: Option<String>,
    // ---- reliability / queueing ----
    /// Strong ETag or Last-Modified seen when the transfer began. Sent as
    /// `If-Range` so a file that changed on the server is never spliced.
    #[serde(default)]
    pub validator: Option<String>,
    /// Expected checksum as `algo:hex` (from the user, a metalink or headers).
    #[serde(default)]
    pub expected_hash: Option<String>,
    /// Outcome of the checksum check, once one has run.
    #[serde(default)]
    pub hash_ok: Option<bool>,
    /// Alternative URLs for the same file, tried when the current one fails.
    #[serde(default)]
    pub mirrors: Vec<String>,
    /// Queue priority: higher starts first (-1 low, 0 normal, 1 high).
    #[serde(default)]
    pub priority: i8,
    /// Started explicitly, ignoring the concurrency limits and the schedule.
    #[serde(default)]
    pub forced: bool,
    /// Paused by the scheduler rather than the user.
    #[serde(default)]
    pub auto_paused: bool,
    /// The user picked the filename, so the server's is ignored.
    #[serde(default)]
    pub name_fixed: bool,
    /// The user picked the folder, so rules and categories are ignored.
    #[serde(default)]
    pub dir_fixed: bool,
    /// Connections currently open (transient).
    #[serde(default)]
    pub connections: u32,
    /// Short transient note ("Retrying in 5 s", "Extracting…").
    #[serde(default)]
    pub note: Option<String>,
}

impl DownloadItem {
    pub fn progress(&self) -> f64 {
        if self.total_size == 0 {
            0.0
        } else {
            (self.downloaded as f64 / self.total_size as f64).clamp(0.0, 1.0)
        }
    }

    /// Estimated seconds remaining, or None if not computable.
    pub fn eta_secs(&self) -> Option<u64> {
        if self.speed == 0 || self.total_size == 0 || self.downloaded >= self.total_size {
            return None;
        }
        Some((self.total_size - self.downloaded) / self.speed)
    }
}

/// A streaming media entry detected by the browser extension.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaItem {
    pub id: String,
    /// Human-friendly label shown in the extension popup and Videos tab.
    pub text: String,
    /// Suggested filename.
    pub file: String,
    /// Size in bytes if known (0 = unknown / stream).
    pub size: u64,
    pub url: String,
    /// How grabbing this item should be fetched.
    #[serde(default)]
    pub source: DownloadSource,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub page_url: Option<String>,
    #[serde(default)]
    pub cookie: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
}

/// How a video is saved.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoOptions {
    /// `mkv`, or anything else for `mp4`.
    pub container: String,
    /// Language codes of subtitles to embed.
    pub subtitles: Vec<String>,
    /// Use the thumbnail as the file's cover.
    pub embed_thumbnail: bool,
}

/// What to do when the target file already exists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IfExists {
    /// Save as `name (1).ext`.
    #[default]
    Rename,
    Overwrite,
    /// Don't download it again.
    Skip,
}

/// What the app does once the queue runs dry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnFinish {
    #[default]
    Nothing,
    Sleep,
    Shutdown,
    Quit,
}

/// Sends matching downloads to a folder. Empty conditions match everything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderRule {
    /// Host to match, including its subdomains.
    pub host: String,
    /// Filename wildcard (`*` and `?`), case-insensitive.
    pub pattern: String,
    /// Absolute, or relative to the download folder.
    pub folder: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleAction {
    /// Downloads run only inside windows of this kind (if there are any).
    #[default]
    Download,
    /// Use `limit` as the speed limit during the window.
    Limit,
}

/// A recurring weekly time window, in local time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScheduleEntry {
    pub enabled: bool,
    /// Bit 0 = Monday … bit 6 = Sunday; the day the window *starts*.
    pub days: u8,
    /// Minutes after midnight. `end <= start` runs past midnight.
    pub start: u16,
    pub end: u16,
    pub action: ScheduleAction,
    /// Bytes/sec for [`ScheduleAction::Limit`] (0 = unlimited).
    pub limit: u64,
}

/// User-configurable engine + app settings.
///
/// Missing fields fall back to their defaults, so settings files written by
/// older versions keep working.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Default connections per download (segments).
    pub max_connections: usize,
    /// Max simultaneous active downloads.
    pub max_concurrent: usize,
    /// Max simultaneous downloads from one host (0 = no separate limit).
    pub max_per_host: usize,
    /// Default save directory.
    pub download_dir: String,
    /// Global speed limit in bytes/sec (0 = unlimited).
    pub speed_limit: u64,
    /// Whether the browser-integration bridge is enabled.
    pub bridge_enabled: bool,
    /// Whether monitoring is enabled (reported to the extension).
    pub monitoring_enabled: bool,
    /// UI theme: `light`, `dark` or `system`.
    pub theme: String,
    // ---- reliability ----
    /// Consecutive failures without progress before giving up.
    pub max_retries: u32,
    /// First retry delay; doubles on each further failure.
    pub retry_delay_secs: u64,
    /// Replace a connection that has received nothing for this long.
    pub stall_timeout_secs: u64,
    /// Refuse to start if this much space wouldn't remain, in mebibytes.
    pub min_free_space_mb: u64,
    /// Proxy URL (http, https or socks5). Empty = system proxy.
    pub proxy: String,
    // ---- files ----
    pub if_exists: IfExists,
    /// Check checksums when one is known.
    pub verify_hash: bool,
    /// Give finished files the server's modification date.
    pub keep_server_date: bool,
    /// Drop finished downloads from the list (files are kept).
    pub remove_completed: bool,
    /// Sort downloads into Video/Audio/Documents/… folders.
    pub category_folders: bool,
    pub folder_rules: Vec<FolderRule>,
    /// Deleting a finished file moves it to the Trash / Recycle Bin.
    pub use_trash: bool,
    // ---- videos ----
    /// Quality used when none is picked: `best`, a height, or an audio format.
    pub video_quality: String,
    /// Browser whose sign-in is used for videos that need one. Empty = none.
    pub cookies_browser: String,
    /// Keep yt-dlp up to date automatically.
    pub auto_update_helpers: bool,
    // ---- archives ----
    pub auto_extract: bool,
    pub delete_archive_after_extract: bool,
    pub archive_passwords: Vec<String>,
    // ---- automation ----
    /// Continue downloads that were running when the app quit.
    pub resume_on_startup: bool,
    pub schedule_enabled: bool,
    pub schedule: Vec<ScheduleEntry>,
    /// Folder polled for .torrent, .metalink/.meta4 and .txt link lists.
    pub watch_folder: String,
    /// Offer links copied to the clipboard.
    pub clipboard_monitor: bool,
    pub on_finish: OnFinish,
    /// Keep the computer awake while downloading.
    pub prevent_sleep: bool,
    // ---- torrent (BitTorrent) settings ----
    /// TCP/UDP listen port for BitTorrent (0 = random).
    pub torrent_port: u16,
    /// Enable the DHT (trackerless peer discovery).
    pub torrent_enable_dht: bool,
    /// Enable UPnP port forwarding for better connectivity.
    pub torrent_enable_upnp: bool,
    /// Global torrent download speed limit in bytes/sec (0 = unlimited).
    pub torrent_download_limit: u64,
    /// Global torrent upload speed limit in bytes/sec (0 = unlimited).
    pub torrent_upload_limit: u64,
    /// Keep seeding after a torrent finishes downloading.
    pub torrent_seeding: bool,
    /// Inject a curated list of public trackers into every (non-private)
    /// torrent. Magnet links often ship with few or no trackers and rely on
    /// DHT alone, which is slow to bootstrap — extra trackers find peers far
    /// faster and dramatically improve download speed.
    pub torrent_add_default_trackers: bool,
    /// In-memory write-back cache for torrent data, in mebibytes (0 = off).
    /// Buffers piece writes so a slow disk doesn't throttle peer throughput.
    pub torrent_cache_mb: usize,
    // ---- application behaviour ----
    /// Keep running in the background with a menu-bar/tray icon (and no dock or
    /// taskbar entry) instead of quitting when the main window is closed.
    pub run_in_background: bool,
    /// Show a system notification when a download starts.
    pub notify_on_download_start: bool,
    /// Show a system notification when a download finishes or fails.
    pub notify_on_download_finish: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let download_dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| ".".to_string());
        Settings {
            max_connections: 8,
            max_concurrent: 4,
            max_per_host: 0,
            download_dir,
            speed_limit: 0,
            bridge_enabled: true,
            monitoring_enabled: true,
            theme: "system".to_string(),
            max_retries: 5,
            retry_delay_secs: 3,
            stall_timeout_secs: 30,
            min_free_space_mb: 256,
            proxy: String::new(),
            if_exists: IfExists::Rename,
            verify_hash: true,
            keep_server_date: false,
            remove_completed: false,
            category_folders: false,
            folder_rules: Vec::new(),
            use_trash: true,
            video_quality: "best".to_string(),
            cookies_browser: String::new(),
            auto_update_helpers: true,
            auto_extract: false,
            delete_archive_after_extract: false,
            archive_passwords: Vec::new(),
            resume_on_startup: false,
            schedule_enabled: false,
            schedule: Vec::new(),
            watch_folder: String::new(),
            clipboard_monitor: false,
            on_finish: OnFinish::Nothing,
            prevent_sleep: true,
            torrent_port: 6881,
            torrent_enable_dht: true,
            torrent_enable_upnp: true,
            torrent_download_limit: 0,
            torrent_upload_limit: 0,
            torrent_seeding: true,
            torrent_add_default_trackers: true,
            torrent_cache_mb: 64,
            run_in_background: true,
            notify_on_download_start: true,
            notify_on_download_finish: true,
        }
    }
}
