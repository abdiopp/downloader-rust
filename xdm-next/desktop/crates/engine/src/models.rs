//! Core data models shared across the download engine and the app layer.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Lifecycle state of a single download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadState {
    /// Queued but not yet started (waiting for a free slot).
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadKind {
    File,
    Video,
    Audio,
    Document,
    Archive,
    Image,
    Program,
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
#[derive(Debug, Clone, Serialize, Deserialize)]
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

/// User-configurable engine + app settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    /// Default connections per download (segments).
    pub max_connections: usize,
    /// Max simultaneous active downloads.
    pub max_concurrent: usize,
    /// Default save directory.
    pub download_dir: String,
    /// Global speed limit in bytes/sec (0 = unlimited).
    pub speed_limit: u64,
    /// Whether the browser-integration bridge is enabled.
    pub bridge_enabled: bool,
    /// Whether monitoring is enabled (reported to the extension).
    pub monitoring_enabled: bool,
    /// UI theme.
    pub theme: String,
    // ---- torrent (BitTorrent) settings ----
    /// TCP/UDP listen port for BitTorrent (0 = random).
    #[serde(default = "default_torrent_port")]
    pub torrent_port: u16,
    /// Enable the DHT (trackerless peer discovery).
    #[serde(default = "default_true")]
    pub torrent_enable_dht: bool,
    /// Enable UPnP port forwarding for better connectivity.
    #[serde(default = "default_true")]
    pub torrent_enable_upnp: bool,
    /// Global torrent download speed limit in bytes/sec (0 = unlimited).
    #[serde(default)]
    pub torrent_download_limit: u64,
    /// Global torrent upload speed limit in bytes/sec (0 = unlimited).
    #[serde(default)]
    pub torrent_upload_limit: u64,
    /// Keep seeding after a torrent finishes downloading.
    #[serde(default = "default_true")]
    pub torrent_seeding: bool,
    /// Inject a curated list of public trackers into every (non-private)
    /// torrent. Magnet links often ship with few or no trackers and rely on
    /// DHT alone, which is slow to bootstrap — extra trackers find peers far
    /// faster and dramatically improve download speed.
    #[serde(default = "default_true")]
    pub torrent_add_default_trackers: bool,
    /// In-memory write-back cache for torrent data, in mebibytes (0 = off).
    /// Buffers piece writes so a slow disk doesn't throttle peer throughput.
    #[serde(default = "default_torrent_cache_mb")]
    pub torrent_cache_mb: usize,
    // ---- application behaviour ----
    /// Keep running in the background with a menu-bar/tray icon (and no dock or
    /// taskbar entry) instead of quitting when the main window is closed.
    #[serde(default = "default_true")]
    pub run_in_background: bool,
    /// Show a system notification when a download starts.
    #[serde(default = "default_true")]
    pub notify_on_download_start: bool,
}

fn default_torrent_port() -> u16 {
    6881
}
fn default_true() -> bool {
    true
}
fn default_torrent_cache_mb() -> usize {
    64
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
            download_dir,
            speed_limit: 0,
            bridge_enabled: true,
            monitoring_enabled: true,
            theme: "dark".to_string(),
            torrent_port: default_torrent_port(),
            torrent_enable_dht: true,
            torrent_enable_upnp: true,
            torrent_download_limit: 0,
            torrent_upload_limit: 0,
            torrent_seeding: true,
            torrent_add_default_trackers: true,
            torrent_cache_mb: default_torrent_cache_mb(),
            run_in_background: true,
            notify_on_download_start: true,
        }
    }
}
