//! BitTorrent support via the embedded [`librqbit`] engine (magnet links and
//! `.torrent` files, DHT, UPnP, rate limits — no external binary).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use librqbit::limits::LimitsConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ListOnlyResponse, PeerConnectionOptions,
    Session, SessionOptions,
};
use serde::{Deserialize, Serialize};

use crate::models::Settings;

pub type TorrentSession = Arc<Session>;

/// A curated set of reliable public BitTorrent trackers, merged into every
/// non-private torrent when the user has default trackers enabled. Magnet
/// links frequently carry few or no trackers and lean on DHT alone, which is
/// slow to find peers — announcing to these well-known trackers surfaces far
/// more peers and is the single biggest win for torrent download speed.
pub const DEFAULT_TRACKERS: &[&str] = &[
    "udp://tracker.opentrackr.org:1337/announce",
    "udp://open.tracker.cl:1337/announce",
    "udp://open.demonii.com:1337/announce",
    "udp://tracker.openbittorrent.com:6969/announce",
    "http://tracker.openbittorrent.com:80/announce",
    "udp://exodus.desync.com:6969/announce",
    "udp://tracker.torrent.eu.org:451/announce",
    "udp://open.stealth.si:80/announce",
    "udp://explodie.org:6969/announce",
    "udp://tracker.tiny-vps.com:6969/announce",
    "udp://tracker.dler.org:6969/announce",
    "udp://opentracker.i2p.rocks:6969/announce",
    "udp://tracker.internetwarriors.net:1337/announce",
    "udp://tracker1.bt.moack.co.kr:80/announce",
    "udp://tracker.moeking.me:6969/announce",
];

/// A single file within a torrent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentFile {
    pub index: usize,
    pub path: String,
    pub length: u64,
}

/// The file listing of a torrent, resolved before starting the download.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentInfo {
    pub name: String,
    pub total_size: u64,
    pub files: Vec<TorrentFile>,
}

/// Extract a [`TorrentInfo`] from a `list_only` response.
pub fn info_from_list(list: &ListOnlyResponse) -> TorrentInfo {
    let mut files = Vec::new();
    let mut total = 0u64;
    if let Ok(iter) = list.info.iter_file_details() {
        for (index, d) in iter.enumerate() {
            let path = d
                .filename
                .to_string()
                .unwrap_or_else(|_| format!("file {}", index + 1));
            total += d.len;
            files.push(TorrentFile {
                index,
                path,
                length: d.len,
            });
        }
    }
    let name = list
        .info
        .name
        .as_ref()
        .map(|n| String::from_utf8_lossy(n.as_ref()).to_string())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_default();
    TorrentInfo {
        name,
        total_size: total,
        files,
    }
}

fn bps(limit: u64) -> Option<std::num::NonZeroU32> {
    if limit == 0 {
        None
    } else {
        std::num::NonZeroU32::new(limit.min(u32::MAX as u64) as u32)
    }
}

/// Parse the default tracker list into unique URLs, skipping any that fail.
fn default_tracker_urls() -> HashSet<url::Url> {
    DEFAULT_TRACKERS
        .iter()
        .filter_map(|t| url::Url::parse(t).ok())
        .collect()
}

/// Apply changed speed limits to a running session.
pub fn apply_limits(session: &TorrentSession, settings: &Settings) {
    session.ratelimits.set_download_bps(bps(settings.torrent_download_limit));
    session.ratelimits.set_upload_bps(bps(settings.torrent_upload_limit));
}

/// Create a librqbit session configured from the user's torrent settings.
pub async fn create_session(settings: &Settings) -> anyhow::Result<TorrentSession> {
    let dir = PathBuf::from(&settings.download_dir);
    let opts = SessionOptions {
        disable_dht: !settings.torrent_enable_dht,
        enable_upnp_port_forwarding: settings.torrent_enable_upnp,
        // Offer a small range rather than a single port so the session can
        // still bind (and accept inbound peers) if the preferred port is busy.
        listen_port_range: if settings.torrent_port == 0 {
            None
        } else {
            Some(settings.torrent_port..settings.torrent_port.saturating_add(10))
        },
        ratelimits: LimitsConfig {
            upload_bps: bps(settings.torrent_upload_limit),
            download_bps: bps(settings.torrent_download_limit),
        },
        // Inject well-known public trackers so magnet links find peers fast.
        trackers: if settings.torrent_add_default_trackers {
            default_tracker_urls()
        } else {
            HashSet::new()
        },
        // Buffer piece writes in memory so a slow disk doesn't cap throughput.
        defer_writes_up_to: if settings.torrent_cache_mb == 0 {
            None
        } else {
            Some(settings.torrent_cache_mb)
        },
        // Drop unresponsive peers quickly so we keep churning toward live ones
        // instead of stalling on dead connections during ramp-up.
        peer_opts: Some(PeerConnectionOptions {
            connect_timeout: Some(Duration::from_secs(10)),
            read_write_timeout: Some(Duration::from_secs(10)),
            ..Default::default()
        }),
        ..Default::default()
    };
    Session::new_with_opts(dir, opts).await
}

/// Build an `AddTorrent` from a magnet link, an http(s) `.torrent` URL, or a
/// local `.torrent` file path.
pub async fn build_add_torrent(input: &str) -> anyhow::Result<AddTorrent<'static>> {
    let s = input.trim();
    if s.starts_with("magnet:") || s.starts_with("http://") || s.starts_with("https://") {
        Ok(AddTorrent::from_url(s.to_string()))
    } else {
        AddTorrent::from_local_filename(s)
    }
}

/// Read a torrent's metadata without downloading its contents.
pub async fn resolve(
    session: &TorrentSession,
    add: AddTorrent<'_>,
    dir: Option<&Path>,
) -> anyhow::Result<ListOnlyResponse> {
    let opts = AddTorrentOptions {
        list_only: true,
        output_folder: dir.map(|d| d.to_string_lossy().to_string()),
        ..Default::default()
    };
    match session.add_torrent(add, Some(opts)).await? {
        AddTorrentResponse::ListOnly(l) => Ok(l),
        _ => anyhow::bail!("could not read the torrent"),
    }
}

/// Trackers named in a magnet link.
pub fn magnet_trackers(input: &str) -> Vec<String> {
    match url::Url::parse(input) {
        Ok(u) if u.scheme() == "magnet" => u
            .query_pairs()
            .filter(|(k, _)| k == "tr" || k.starts_with("tr."))
            .map(|(_, v)| v.to_string())
            .collect(),
        _ => Vec::new(),
    }
}

/// Delete the files a torrent describes from `dir`, then any folders that
/// leaves empty. Other files are never touched. `own_dir` says that `dir`
/// was created for this torrent and may go too.
pub fn delete_files(torrent: &[u8], dir: &Path, own_dir: bool) {
    let Ok(meta) = librqbit::torrent_from_bytes::<librqbit::ByteBufOwned>(torrent) else {
        return;
    };
    let Ok(files) = meta.info.iter_file_details() else { return };
    let mut parents = std::collections::BTreeSet::new();
    for f in files {
        // `to_pathbuf` rejects `..` and other escapes.
        let Ok(rel) = f.filename.to_pathbuf() else { continue };
        std::fs::remove_file(dir.join(&rel)).ok();
        parents.extend(rel.ancestors().skip(1).map(Path::to_path_buf));
    }
    // Deepest first; `remove_dir` refuses anything that isn't empty.
    for p in parents.iter().rev().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::remove_dir(dir.join(p)).ok();
    }
    if own_dir {
        std::fs::remove_dir(dir).ok();
    }
}

/// Whether an input string looks like a torrent (magnet or `.torrent`).
pub fn is_torrent_input(input: &str) -> bool {
    let s = input.trim().to_ascii_lowercase();
    let path = s.split(['?', '#']).next().unwrap_or("");
    s.starts_with("magnet:") || path.ends_with(".torrent")
}

/// Best-effort display name for a torrent before its metadata is available.
pub fn display_name(input: &str) -> String {
    let s = input.trim();
    if let Some(idx) = s.find("dn=") {
        let rest = &s[idx + 3..];
        let end = rest.find('&').unwrap_or(rest.len());
        let name = crate::util::percent_decode(&rest[..end].replace('+', " "));
        if !name.trim().is_empty() {
            return crate::util::sanitize_filename(&name);
        }
    }
    if s.to_ascii_lowercase().ends_with(".torrent") {
        if let Some(stem) = std::path::Path::new(s).file_stem() {
            return crate::util::sanitize_filename(&stem.to_string_lossy());
        }
    }
    "Torrent".to_string()
}
