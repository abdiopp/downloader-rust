//! The local HTTP bridge that browser extensions talk to.
//!
//! It listens on `127.0.0.1:8597` and speaks the small JSON protocol the XDM
//! browser extension expects. Every endpoint replies with the current *sync*
//! payload (see [`xdm_engine::Manager::sync_json`]) so the extension keeps a
//! fresh view of app state after any request.

use std::collections::HashMap;
use std::net::SocketAddr;

use axum::{
    extract::State,
    routing::{get, post},
    Json, Router,
};
use serde_json::Value;
use tower_http::cors::CorsLayer;
use xdm_engine::{
    models::{DownloadSource, MediaItem},
    Manager,
};

/// Default loopback port the extension connects to (matches the extension).
pub const BRIDGE_PORT: u16 = 8597;

/// Start the bridge server. Runs until the process exits.
pub async fn serve(manager: Manager, port: u16) -> std::io::Result<()> {
    let app = Router::new()
        .route("/", get(health))
        .route("/sync", get(sync))
        .route("/download", post(download))
        .route("/media", post(media))
        .route("/vid", post(vid))
        .route("/clear", post(clear))
        .route("/tab-update", post(tab_update))
        .layer(CorsLayer::permissive())
        .with_state(manager);

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("XDM bridge listening on http://{addr}");
    axum::serve(listener, app).await
}

async fn health() -> &'static str {
    "XDM Next bridge is running"
}

async fn sync(State(mgr): State<Manager>) -> Json<Value> {
    Json(mgr.sync_json())
}

/// Take the first value of a Chrome-style `{ name: [value] }` header map.
fn flatten_headers(v: Option<&Value>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if let Some(Value::Object(map)) = v {
        for (k, val) in map {
            let s = match val {
                Value::Array(arr) => arr.first().and_then(|x| x.as_str()).map(str::to_string),
                Value::String(s) => Some(s.clone()),
                _ => None,
            };
            if let Some(s) = s {
                out.insert(k.clone(), s);
            }
        }
    }
    out
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).map(str::to_string)
}

/// `POST /download` — the extension handing off a captured download.
async fn download(State(mgr): State<Manager>, Json(body): Json<Value>) -> Json<Value> {
    if let Some(url) = str_field(&body, "url") {
        // Magnet links / .torrent files go to the BitTorrent engine.
        if xdm_engine::torrent::is_torrent_input(&url) {
            mgr.add_torrent(url, None);
            return Json(mgr.sync_json());
        }
        let mut headers = flatten_headers(body.get("requestHeaders"));
        // Fold a couple of response headers in as hints (content-type/length).
        let resp = flatten_headers(body.get("responseHeaders"));
        if let Some(ct) = resp.get("Content-Type").or_else(|| resp.get("content-type")) {
            headers.insert("__content_type".into(), ct.clone());
        }
        let referrer = headers
            .get("Referer")
            .or_else(|| headers.get("referer"))
            .cloned();
        let cookie = str_field(&body, "cookie");
        let filename = str_field(&body, "filename").filter(|s| !s.is_empty());
        mgr.add(url, filename, headers, cookie, referrer);
    }
    Json(mgr.sync_json())
}

/// Media that should never clutter the list: player UI sound effects and the
/// raw adaptive chunks of sites we resolve via yt-dlp (YouTube page videos).
fn is_junk_media(url: &str) -> bool {
    const JUNK_NAMES: &[&str] = &["open.mp3", "success.mp3", "failure.mp3", "no_input.mp3"];
    let lower = url.to_ascii_lowercase();
    if JUNK_NAMES.iter().any(|n| lower.contains(n)) {
        return true;
    }
    // YouTube's own adaptive delivery — handled by the page-URL yt-dlp entry.
    lower.contains("googlevideo.com")
        || lower.contains("videoplayback")
        || lower.contains("/s/player/")
        || (lower.contains("youtube.com") && lower.contains("/s/"))
}

/// `POST /media` — a sniffed streaming-media request from the extension.
async fn media(State(mgr): State<Manager>, Json(body): Json<Value>) -> Json<Value> {
    if let Some(url) = str_field(&body, "url").filter(|u| !is_junk_media(u)) {
        let headers = flatten_headers(body.get("requestHeaders"));
        let content_type = str_field(&body, "contentType")
            .or_else(|| str_field(&body, "mimeType"))
            .or_else(|| flatten_headers(body.get("responseHeaders")).remove("Content-Type"));
        let file = xdm_engine::util::derive_filename(&url, None);
        let title = str_field(&body, "title").unwrap_or_else(|| file.clone());
        let size = body
            .get("fileSize")
            .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            .unwrap_or(0);
        let label = if size > 0 {
            format!("{title} · {}", xdm_engine::util::human_bytes(size))
        } else {
            title
        };
        let media = MediaItem {
            id: uuid_like(&url),
            text: label,
            file,
            size,
            url,
            source: DownloadSource::Http,
            content_type,
            page_url: str_field(&body, "pageUrl"),
            cookie: str_field(&body, "cookie"),
            headers,
        };
        mgr.add_detected_media(media);
    }
    Json(mgr.sync_json())
}

/// `POST /vid` — user chose to grab a previously detected media item.
async fn vid(State(mgr): State<Manager>, Json(body): Json<Value>) -> Json<Value> {
    if let Some(id) = str_field(&body, "vid") {
        // The popup's quick "Download" uses best quality; the desktop app's
        // Grab flow offers an explicit quality/format picker.
        let quality = str_field(&body, "quality");
        mgr.grab_media(&id, quality);
    }
    Json(mgr.sync_json())
}

async fn clear(State(mgr): State<Manager>) -> Json<Value> {
    mgr.clear_media();
    Json(mgr.sync_json())
}

/// `POST /tab-update` — the extension reports the active watched tab. If it's a
/// recognisable video page, surface it as a yt-dlp-resolvable media entry.
async fn tab_update(State(mgr): State<Manager>, Json(body): Json<Value>) -> Json<Value> {
    let url = str_field(&body, "tabUrl");
    let title = str_field(&body, "tabTitle");
    if let Some(url) = url {
        if let Some((canonical, id_seed)) = normalize_video_page(&url) {
            let title = clean_title(title.unwrap_or_else(|| "Video".into()));
            let file = format!("{}.mp4", xdm_engine::util::sanitize_filename(&title));
            let media = MediaItem {
                id: format!("v{id_seed}"),
                text: title,
                file,
                size: 0,
                url: canonical,
                source: DownloadSource::Ytdlp,
                content_type: Some("video/mp4".into()),
                page_url: Some(url),
                cookie: None,
                headers: std::collections::HashMap::new(),
            };
            mgr.add_detected_media(media);
        }
    }
    Json(mgr.sync_json())
}

/// Recognise a watchable video page and return `(canonical_url, dedupe_seed)`.
/// YouTube URLs are normalised to their video id so title churn doesn't spam.
fn normalize_video_page(url: &str) -> Option<(String, String)> {
    let lower = url.to_ascii_lowercase();
    let is_yt = lower.contains("youtube.com") || lower.contains("youtu.be");
    if is_yt {
        if let Some(id) = youtube_id(url) {
            return Some((format!("https://www.youtube.com/watch?v={id}"), id));
        }
        return None;
    }
    // Other yt-dlp-supported sites: pass the page URL through unchanged.
    for host in ["vimeo.com", "dailymotion.com", "twitch.tv", "facebook.com/watch"] {
        if lower.contains(host) {
            return Some((url.to_string(), url.to_string()));
        }
    }
    None
}

/// Extract a YouTube video id from watch/shorts/youtu.be URLs.
fn youtube_id(url: &str) -> Option<String> {
    let take_id = |s: &str| -> Option<String> {
        let id: String = s
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if id.len() >= 8 {
            Some(id)
        } else {
            None
        }
    };
    if let Some(idx) = url.find("v=") {
        return take_id(&url[idx + 2..]);
    }
    if let Some(idx) = url.find("/shorts/") {
        return take_id(&url[idx + 8..]);
    }
    if let Some(idx) = url.find("youtu.be/") {
        return take_id(&url[idx + 9..]);
    }
    None
}

/// Strip YouTube's unread-count prefix and trailing " - YouTube".
fn clean_title(title: String) -> String {
    let mut t = title.trim().to_string();
    // Drop a leading "(52) " notification counter.
    if t.starts_with('(') {
        if let Some(close) = t.find(") ") {
            if t[1..close].chars().all(|c| c.is_ascii_digit()) {
                t = t[close + 2..].to_string();
            }
        }
    }
    for suffix in [" - YouTube", " on Vimeo"] {
        if let Some(stripped) = t.strip_suffix(suffix) {
            t = stripped.to_string();
        }
    }
    if t.is_empty() {
        "Video".into()
    } else {
        t
    }
}

/// A cheap, stable id derived from a URL so the same stream de-dupes.
fn uuid_like(url: &str) -> String {
    // FNV-1a hash rendered as hex; stable per URL, collision-safe enough here.
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in url.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("m{hash:016x}")
}
