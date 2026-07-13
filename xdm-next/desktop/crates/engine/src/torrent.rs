//! BitTorrent support via the embedded [`librqbit`] engine (magnet links and
//! `.torrent` files, DHT, UPnP, rate limits — no external binary).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use librqbit::limits::LimitsConfig;
use librqbit::{
    AddTorrent, ListOnlyResponse, PeerConnectionOptions, Session, SessionOptions,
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

/// Whether an input string looks like a torrent (magnet or `.torrent`).
pub fn is_torrent_input(input: &str) -> bool {
    let s = input.trim().to_ascii_lowercase();
    s.starts_with("magnet:") || s.ends_with(".torrent")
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
