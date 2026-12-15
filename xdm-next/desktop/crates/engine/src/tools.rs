//! Locating external command-line tools.
//!
//! A GUI app launched from Finder/Explorer inherits a minimal `PATH`, so we
//! search, in order: the app's own [`helpers`](crate::helpers), the process
//! `PATH`, then well-known install dirs.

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
/// The app's own copy comes first: it is known to work and is kept up to
/// date. A system-installed one fills in where the app has none.
pub fn find_tool(name: &str) -> Option<PathBuf> {
    if let Some((_, p)) = crate::helpers::own_copy(name) {
        return Some(p);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(COMMON_DIRS.iter().map(PathBuf::from))
        .find_map(|dir| candidate(&dir, name))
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
