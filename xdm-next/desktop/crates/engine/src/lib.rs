//! # xdm-engine
//!
//! The pure-Rust download engine powering XDM Next. It has **no dependency on
//! Tauri or any UI toolkit**, so it can be unit-tested and reused headlessly.
//!
//! * [`models`] — serialisable data types ([`DownloadItem`], [`Settings`], …).
//! * [`download`] — the segmented, resumable transfer driver.
//! * [`manager`] — [`Manager`], which owns downloads, schedules them and
//!   persists state, and produces the browser-extension sync payload.
//! * [`grab`] — finds and checks links in text, web pages and metalinks.
//! * [`helpers`] — the app's own yt-dlp, ffmpeg and Deno.
//! * [`extract`], [`hash`], [`sched`], [`limit`], [`ftp`] — what they say.

pub mod download;
pub mod extract;
pub mod ftp;
pub mod grab;
pub mod hash;
pub mod helpers;
pub mod limit;
pub mod manager;
pub mod models;
pub mod sched;
pub mod tools;
pub mod torrent;
pub mod util;
pub mod ytdlp;

pub use manager::{AddRequest, EngineEvent, EventSink, Manager};
pub use models::{
    DownloadItem, DownloadKind, DownloadSource, DownloadState, MediaItem, Segment, Settings,
    VideoOptions,
};

/// Resolve the per-user data directory for XDM Next (creates it on demand).
pub fn default_data_dir() -> std::path::PathBuf {
    let base = dirs::config_dir()
        .or_else(dirs::data_dir)
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let dir = base.join("xdm-next");
    std::fs::create_dir_all(&dir).ok();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filename_from_content_disposition() {
        let cd = "attachment; filename=\"report final.pdf\"";
        assert_eq!(
            util::filename_from_disposition(cd).as_deref(),
            Some("report final.pdf")
        );
        let cd2 = "attachment; filename*=UTF-8''na%C3%AFve%20file.mp4";
        assert_eq!(
            util::filename_from_disposition(cd2).as_deref(),
            Some("naïve file.mp4")
        );
    }

    #[test]
    fn derive_filename_from_url() {
        assert_eq!(
            util::derive_filename("https://ex.com/a/b/video.mp4?x=1", None),
            "video.mp4"
        );
    }

    #[test]
    fn sanitize_removes_path_separators() {
        assert_eq!(util::sanitize_filename("a/b\\c:d?.txt"), "a_b_c_d_.txt");
    }
}
