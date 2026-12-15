//! The app's own copies of `yt-dlp`, `ffmpeg` and `deno`.
//!
//! The installer carries them as the archives their projects publish. They
//! are unpacked into the data folder on first launch, so users install
//! nothing.
//!
//! Layout: `<root>/<name>/<version>/…`. A version folder only gets its final
//! name once it has been unpacked and has run, so any folder found is usable
//! and the newest one is the one in use. yt-dlp, which has to keep up with the
//! sites, is updated from its GitHub releases.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;

use crate::{tools, util};

pub const NAMES: [&str; 3] = ["yt-dlp", "ffmpeg", "deno"];
const YTDLP_RELEASES: &str = "https://github.com/yt-dlp/yt-dlp/releases";
const CHECK_EVERY: Duration = Duration::from_secs(24 * 3600);
/// Far above any real release; stops a broken server from filling the disk.
const MAX_ARCHIVE: u64 = 400 << 20;

struct Own {
    root: PathBuf,
    /// Folder of archives shipped with the app.
    bundled: PathBuf,
    /// Turns true once the shipped archives have been dealt with.
    ready: watch::Sender<bool>,
    /// One install at a time.
    lock: tokio::sync::Mutex<()>,
}

static OWN: OnceLock<Own> = OnceLock::new();

/// Where a helper in use comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Own,
    System,
    Missing,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub name: String,
    pub origin: Origin,
    /// Known for the app's own copies only.
    pub version: Option<String>,
    pub path: Option<String>,
}

#[derive(Deserialize)]
struct Shipped {
    version: String,
    file: String,
    sha256: String,
}

/// Set the folders. Call once, before anything looks for a helper.
pub fn init(root: PathBuf, bundled: PathBuf) {
    let _ = OWN.set(Own { root, bundled, ready: watch::channel(false).0, lock: Default::default() });
}

/// Wait until first-launch unpacking is over. Immediate when there is none.
pub async fn ready() {
    if let Some(own) = OWN.get() {
        let _ = own.ready.subscribe().wait_for(|r| *r).await;
    }
}

pub fn is_ready() -> bool {
    OWN.get().map_or(true, |o| *o.ready.borrow())
}

/// `2026.12.12` → `[2026, 12, 12]`, so versions compare as numbers.
fn version_key(v: &str) -> Vec<u64> {
    v.split(|c: char| !c.is_ascii_digit()).filter_map(|p| p.parse().ok()).collect()
}

/// Installed versions of a helper, newest first.
fn versions(root: &Path, name: &str) -> Vec<(String, PathBuf)> {
    let mut v: Vec<_> = std::fs::read_dir(root.join(name))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
        .filter(|(n, _)| !n.ends_with(".new"))
        .collect();
    v.sort_by_key(|(n, _)| std::cmp::Reverse(version_key(n)));
    v
}

/// Find the program in an unpacked release: `yt-dlp_macos`, `bin/ffmpeg`, …
fn program_in(dir: &Path, name: &str) -> Option<PathBuf> {
    fn walk(dir: &Path, name: &str, depth: u8) -> Option<PathBuf> {
        let mut folders = Vec::new();
        for e in std::fs::read_dir(dir).ok()?.flatten() {
            let (path, file) = (e.path(), e.file_name().to_string_lossy().to_string());
            if path.is_dir() {
                // yt-dlp's Python parts.
                if file != "_internal" {
                    folders.push(path);
                }
                continue;
            }
            let stem = file.strip_suffix(".exe").unwrap_or(&file);
            let variant = stem.strip_prefix(name).is_some_and(|r| r.starts_with('_'));
            if (stem == name || variant) && !stem.contains('.') {
                return Some(path);
            }
        }
        (depth > 0).then(|| folders.iter().find_map(|f| walk(f, name, depth - 1))).flatten()
    }
    walk(dir, name, 3)
}

/// The app's own copy of a helper, if there is one.
pub fn own_copy(name: &str) -> Option<(String, PathBuf)> {
    versions(&OWN.get()?.root, name)
        .into_iter()
        .find_map(|(v, dir)| Some((v, program_in(&dir, name)?)))
}

pub fn status() -> Vec<Status> {
    NAMES
        .iter()
        .map(|name| {
            let own = own_copy(name);
            let path = own.as_ref().map(|(_, p)| p.clone()).or_else(|| tools::find_tool(name));
            Status {
                name: name.to_string(),
                origin: match (&own, &path) {
                    (Some(_), _) => Origin::Own,
                    (None, Some(_)) => Origin::System,
                    _ => Origin::Missing,
                },
                version: own.map(|(v, _)| v),
                path: path.map(|p| p.to_string_lossy().to_string()),
            }
        })
        .collect()
}

fn digest(path: &Path) -> std::io::Result<String> {
    let mut h = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut h)?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Unpack with the system's bsdtar, which reads zip and tar.xz alike and
/// restores permissions and links.
async fn unpack(archive: &Path, into: &Path) -> Result<(), String> {
    let tar = if cfg!(windows) {
        // A Git or MSYS `tar` earlier on the PATH can't read zip files.
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        PathBuf::from(root).join(r"System32\tar.exe")
    } else if cfg!(target_os = "macos") {
        "/usr/bin/tar".into()
    } else {
        "bsdtar".into()
    };
    let out = tools::command(tar)
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(into)
        .output()
        .await
        .map_err(|e| format!("couldn't unpack: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("couldn't unpack: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// Check, unpack and try out an archive, then put it in place.
async fn install(root: &Path, name: &str, version: &str, archive: &Path, sha256: &str) -> Result<(), String> {
    if version.is_empty() || version.contains(['/', '\\']) || version.starts_with('.') {
        return Err(format!("odd version {version:?}"));
    }
    let file = archive.to_path_buf();
    let got = tokio::task::spawn_blocking(move || digest(&file))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    if !got.eq_ignore_ascii_case(sha256) {
        return Err("the checksum doesn't match".into());
    }
    let dir = root.join(name).join(version);
    let tmp = root.join(name).join(format!("{version}.new"));
    std::fs::remove_dir_all(&tmp).ok();
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let result = async {
        unpack(archive, &tmp).await?;
        let program = program_in(&tmp, name).ok_or("the program is missing from the archive")?;
        let arg = if name == "ffmpeg" { "-version" } else { "--version" };
        // The first run is slow: the system scans new programs.
        let run = tools::command(&program).arg(arg).output();
        match tokio::time::timeout(Duration::from_secs(120), run).await {
            Ok(Ok(o)) if o.status.success() => Ok(()),
            Ok(Ok(o)) => Err(format!("it doesn't run ({})", o.status)),
            Ok(Err(e)) => Err(format!("it doesn't run: {e}")),
            Err(_) => Err("it doesn't respond".to_string()),
        }?;
        std::fs::remove_dir_all(&dir).ok();
        std::fs::rename(&tmp, &dir).map_err(|e| e.to_string())
    }
    .await;
    if result.is_err() {
        std::fs::remove_dir_all(&tmp).ok();
    }
    result
}

/// Install from a copy of a shipped archive. macOS marks everything that came
/// with a downloaded app as quarantined, `tar` hands the mark on to what it
/// unpacks, and Gatekeeper could then refuse to run the helpers. A file the app
/// writes itself has no mark; its contents are checked like any other.
async fn install_shipped(own: &Own, name: &str, s: &Shipped) -> Result<(), String> {
    let copy = own.root.join(format!("shipped-{}", s.file));
    let bytes = tokio::fs::read(own.bundled.join(&s.file)).await.map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&own.root).map_err(|e| e.to_string())?;
    tokio::fs::write(&copy, bytes).await.map_err(|e| e.to_string())?;
    let result = install(&own.root, name, &s.version, &copy, &s.sha256).await;
    std::fs::remove_file(&copy).ok();
    result
}

/// Unpack the archives shipped with the app, unless the same or a newer
/// version is there already. Calls `changed` after each one.
pub async fn install_bundled(changed: impl Fn()) {
    let Some(own) = OWN.get() else { return };
    let _guard = own.lock.lock().await;
    let shipped: HashMap<String, Shipped> = std::fs::read(own.bundled.join("manifest.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    for name in NAMES {
        // Nothing runs yet, so old versions aren't in use. One is kept in
        // case the newest turns out to be broken.
        for (_, dir) in versions(&own.root, name).into_iter().skip(2) {
            std::fs::remove_dir_all(dir).ok();
        }
        let Some(s) = shipped.get(name) else { continue };
        if own_copy(name).is_some_and(|(v, _)| version_key(&v) >= version_key(&s.version)) {
            continue;
        }
        match install_shipped(own, name, s).await {
            Ok(()) => tracing::info!("installed {name} {}", s.version),
            Err(e) => tracing::error!("couldn't install {name} {}: {e}", s.version),
        }
        changed();
    }
    own.ready.send_replace(true);
}

/// yt-dlp's release file for this computer.
fn ytdlp_asset() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", _) => Some("yt-dlp_macos.zip"),
        ("windows", "x86_64") => Some("yt-dlp_win.zip"),
        ("windows", "aarch64") => Some("yt-dlp_win_arm64.zip"),
        _ => None,
    }
}

/// The checksum of `file` in a `sha256sum`-style list.
fn listed_sum(list: &str, file: &str) -> Option<String> {
    list.lines().find_map(|l| {
        let (sum, name) = l.split_once(char::is_whitespace)?;
        (name.trim().trim_start_matches('*') == file && sum.len() == 64).then(|| sum.to_string())
    })
}

async fn fetch(client: &reqwest::Client, url: &str) -> Result<reqwest::Response, String> {
    client
        .get(url)
        .timeout(Duration::from_secs(900))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.without_url().to_string())
}

/// Has enough time passed since the last automatic check?
pub fn check_due() -> bool {
    let Some(own) = OWN.get() else { return false };
    std::fs::metadata(own.root.join("last-check"))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map_or(true, |age| age >= CHECK_EVERY)
}

/// Install a newer yt-dlp if one is out. Returns its version, or `None` when
/// the current one is the newest. Downloads already running keep the copy
/// they started with.
pub async fn update_ytdlp(client: &reqwest::Client) -> Result<Option<String>, String> {
    let own = OWN.get().ok_or("helpers aren't managed here")?;
    let asset = ytdlp_asset().ok_or("there is no yt-dlp build for this system")?;
    let _guard = own.lock.lock().await;

    // `latest` redirects to `…/tag/<version>`; unlike the API, it isn't
    // limited to a few requests an hour.
    let page = fetch(client, &format!("{YTDLP_RELEASES}/latest")).await?;
    let version = page
        .url()
        .path()
        .rsplit_once("/tag/")
        .map(|(_, v)| v.to_string())
        .filter(|v| !version_key(v).is_empty())
        .ok_or("GitHub gave no version")?;
    std::fs::create_dir_all(&own.root).ok();
    std::fs::write(own.root.join("last-check"), &version).ok();
    if own_copy("yt-dlp").is_some_and(|(v, _)| version_key(&v) >= version_key(&version)) {
        return Ok(None);
    }

    let base = format!("{YTDLP_RELEASES}/download/{version}");
    let sums = fetch(client, &format!("{base}/SHA2-256SUMS"))
        .await?
        .text()
        .await
        .map_err(|e| e.without_url().to_string())?;
    let sum = listed_sum(&sums, asset).ok_or("the release lists no checksum for this system")?;

    let archive = own.root.join("yt-dlp-download.zip");
    let result = async {
        let mut body = fetch(client, &format!("{base}/{asset}")).await?.bytes_stream();
        let mut file = tokio::fs::File::create(&archive).await.map_err(|e| e.to_string())?;
        let mut size = 0u64;
        while let Some(chunk) = body.next().await {
            let chunk = chunk.map_err(|e| e.without_url().to_string())?;
            size += chunk.len() as u64;
            if size > MAX_ARCHIVE {
                return Err("the download is too large".to_string());
            }
            file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        }
        file.flush().await.map_err(|e| e.to_string())?;
        drop(file);
        tracing::info!("downloaded yt-dlp {version} ({})", util::human_bytes(size));
        install(&own.root, "yt-dlp", &version, &archive, &sum).await
    }
    .await;
    std::fs::remove_file(&archive).ok();
    result.map(|()| Some(version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert!(version_key("2026.12.12") > version_key("2026.9.30"));
        assert!(version_key("9.1-20261207") > version_key("9.1-20261101"));
        assert!(version_key("2026.12.12.1") > version_key("2026.12.12"));
    }

    #[test]
    fn checksum_list_matches_whole_names() {
        let sum = "a".repeat(64);
        let list = format!("{}  yt-dlp_macos.zip.sig\n{sum}  yt-dlp_macos.zip\n", "b".repeat(64));
        assert_eq!(listed_sum(&list, "yt-dlp_macos.zip"), Some(sum));
        assert_eq!(listed_sum(&list, "macos.zip"), None);
    }

    #[test]
    fn finds_programs_and_skips_unfinished_versions() {
        let root = std::env::temp_dir().join(format!("xdm-helpers-{}", uuid::Uuid::new_v4()));
        let file = |p: &str| {
            let p = root.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        };
        file("yt-dlp/2026.9.1/yt-dlp_macos");
        file("yt-dlp/2026.12.1/_internal/yt-dlp");
        file("yt-dlp/2026.12.1/yt-dlp_macos");
        file("yt-dlp/2026.12.9.new/yt-dlp_macos");
        file("ffmpeg/9.1/pkg/bin/LICENSE-ffmpeg.txt");
        file("ffmpeg/9.1/pkg/bin/ffmpeg.exe");
        let v = versions(&root, "yt-dlp");
        assert_eq!(v.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["2026.12.1", "2026.9.1"]);
        assert_eq!(program_in(&v[0].1, "yt-dlp"), Some(v[0].1.join("yt-dlp_macos")));
        assert!(program_in(&root.join("ffmpeg/9.1"), "ffmpeg").unwrap().ends_with("ffmpeg.exe"));
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn a_wrong_checksum_installs_nothing() {
        let root = std::env::temp_dir().join(format!("xdm-helpers-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let archive = root.join("a.zip");
        std::fs::write(&archive, "not a zip").unwrap();
        let e = install(&root, "yt-dlp", "1.0", &archive, &"0".repeat(64)).await.unwrap_err();
        assert!(e.contains("checksum"), "{e}");
        assert!(versions(&root, "yt-dlp").is_empty());
        std::fs::remove_dir_all(root).ok();
    }
}
