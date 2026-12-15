//! Locating external command-line tools (`yt-dlp`, `ffmpeg`).
//!
//! A GUI app launched from Finder/Explorer inherits a minimal `PATH`, so we
//! search, in order: a bundled binaries directory (`XDM_BIN_DIR`, set by the
//! app to the resource dir), the process `PATH`, then well-known install dirs.

use std::path::{Path, PathBuf};

const COMMON_DIRS: &[&str] = &[
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/usr/bin",
    "/bin",
    "/snap/bin",
];

fn candidate(dir: &Path, name: &str) -> Option<PathBuf> {
    let p = dir.join(name);
    if p.exists() {
        return Some(p);
    }
    // Windows executables.
    let pe = dir.join(format!("{name}.exe"));
    if pe.exists() {
        return Some(pe);
    }
    None
}

/// Locate an executable by name, or `None` if it can't be found.
///
/// A *system-installed* tool is preferred over the bundled copy: the vendored
/// `yt-dlp` is a PyInstaller one-file binary that unpacks (and is Gatekeeper-
/// scanned) on every launch — up to ~30s as a loose dev binary — whereas a
/// Homebrew/pip install starts in ~0.2s. The bundle remains the fallback for
/// users who don't have the tool installed (fast inside a notarized `.app`).
pub fn find_tool(name: &str) -> Option<PathBuf> {
    // 1. Anything on PATH.
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            if let Some(p) = candidate(&dir, name) {
                return Some(p);
            }
        }
    }
    // 2. Common install locations (Homebrew, /usr/local, …).
    for dir in COMMON_DIRS {
        if let Some(p) = candidate(Path::new(dir), name) {
            return Some(p);
        }
    }
    // 3. Bundled binaries directory shipped with the app (fallback).
    if let Ok(dir) = std::env::var("XDM_BIN_DIR") {
        if let Some(p) = candidate(Path::new(&dir), name) {
            return Some(p);
        }
    }
    None
}

/// The directory containing `ffmpeg`, for `yt-dlp --ffmpeg-location`.
pub fn ffmpeg_dir() -> Option<PathBuf> {
    find_tool("ffmpeg").and_then(|p| p.parent().map(Path::to_path_buf))
}

/// A command for a helper process that never opens a console window and dies
/// with its handle.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    let mut c = tokio::process::Command::new(program);
    c.kill_on_drop(true).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    c
}
