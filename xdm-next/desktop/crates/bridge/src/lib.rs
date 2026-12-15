//! The local HTTP bridge that browser extensions talk to.
//!
//! It listens on `127.0.0.1:8597` and speaks the small JSON protocol the XDM
//! browser extension expects. Every endpoint replies with the current *sync*
//! payload (see [`xdm_engine::Manager::sync_json`]) so the extension keeps a
//! fresh view of app state after any request.

use std::collections::HashMap;
use std::net::SocketAddr;

use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::Value;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use xdm_engine::{
    grab,
    models::{DownloadSource, MediaItem},
    AddRequest, Manager,
};

/// Default loopback port the extension connects to (matches the extension).
pub const BRIDGE_PORT: u16 = 8597;

/// Browser extensions have their own origin schemes; web pages can't use them.
fn is_extension_origin(origin: &HeaderValue) -> bool {
    let o = origin.as_bytes();
    [&b"chrome-extension://"[..], b"moz-extension://", b"safari-web-extension://"]
        .iter()
        .any(|p| o.starts_with(p))
}

/// Is this request from an extension or a local program, rather than a page?
///
/// Any website can send requests to 127.0.0.1. Without this check it could
/// start downloads and read what the user has been watching.
fn is_trusted(h: &HeaderMap) -> bool {
    // Browsers always attach `Origin` to cross-origin POSTs.
    let origin_ok = h.get(header::ORIGIN).map_or(true, is_extension_origin);
    // A page that rebinds its own domain to 127.0.0.1 counts as same-origin,
    // but still names itself in `Host`.
    let host_ok = h.get(header::HOST).and_then(|v| v.to_str().ok()).map_or(true, |v| {
        let name = v.rsplit_once(':').map_or(v, |(n, _)| n);
        matches!(name, "127.0.0.1" | "localhost")
    });
    origin_ok && host_ok
}

async fn guard(req: Request, next: Next) -> Response {
    if is_trusted(req.headers()) {
        next.run(req).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    }
}

/// Start the bridge server. Runs until the process exits.
pub async fn serve(manager: Manager, port: u16) -> std::io::Result<()> {
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|o, _| is_extension_origin(o)))
        .allow_methods(Any)
        .allow_headers(Any);
    let app = Router::new()
        .route("/", get(health))
        .route("/sync", get(sync))
        .route("/download", post(download))
        .route("/media", post(media))
        .route("/vid", post(vid))
        .route("/video-info", post(video_info))
        .route("/video-grab", post(video_grab))
        .route("/clear", post(clear))
        .route("/tab-update", post(tab_update))
        .layer(middleware::from_fn(guard))
        .layer(cors)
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
        // Only network links: a local path here would be read as a torrent.
        if grab::extract_urls(&url).is_empty() {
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
        mgr.add_request(AddRequest {
            url,
            filename,
            headers,
            cookie,
            referrer,
            ..Default::default()
        });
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
    // Pieces of a stream whose manifest is detected separately.
    let path = lower.split(['?', '#']).next().unwrap_or("");
    if path.ends_with(".ts") || path.ends_with(".m4s") {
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
            .or_else(|| flatten_headers(body.get("responseHeaders")).remove("Content-Type"))
            .filter(|c| !c.is_empty());
        let source = grab::detect_source(&url, content_type.as_deref());
        let mut file = xdm_engine::util::derive_filename(&url, None);
        let title = str_field(&body, "title").filter(|t| !t.trim().is_empty());
        // Manifests are all called "master.m3u8"; the page title says more.
        if source == DownloadSource::Ytdlp {
            let name = title.clone().map(clean_title).unwrap_or_else(|| file.clone());
            file = format!("{}.mp4", xdm_engine::util::sanitize_filename(&name));
        }
        let title = title.unwrap_or_else(|| file.clone());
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
            source,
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
        mgr.grab_media(&id, quality, Default::default());
    }
    Json(mgr.sync_json())
}

/// `POST /video-info` — what the page's video button can offer.
async fn video_info(State(mgr): State<Manager>, Json(body): Json<Value>) -> Json<Value> {
    let url = str_field(&body, "url").unwrap_or_default();
    let page = normalize_video_page(&url).map_or(url, |(canonical, _)| canonical);
    Json(match mgr.lookup_video(&page, str_field(&body, "cookie")).await {
        Ok(info) => serde_json::json!({ "info": info }),
        Err(error) => serde_json::json!({ "error": error }),
    })
}

/// `POST /video-grab` — the user picked a quality on the page's video button.
async fn video_grab(State(mgr): State<Manager>, Json(body): Json<Value>) -> Json<Value> {
    let url = str_field(&body, "url").unwrap_or_default();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Json(serde_json::json!({ "error": "That isn't a web address" }));
    }
    let page = normalize_video_page(&url).map_or(url, |(canonical, _)| canonical);
    let title = clean_title(str_field(&body, "title").unwrap_or_default());
    let id = mgr.add_video(
        page,
        &title,
        str_field(&body, "quality").filter(|q| !q.is_empty()),
        Default::default(),
        str_field(&body, "cookie"),
        None,
    );
    Json(serde_json::json!({ "id": id }))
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
                cookie: str_field(&body, "cookie"),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn trusted(origin: Option<&'static str>, host: &'static str) -> bool {
        let mut h = HeaderMap::new();
        if let Some(o) = origin {
            h.insert(header::ORIGIN, HeaderValue::from_static(o));
        }
        h.insert(header::HOST, HeaderValue::from_static(host));
        is_trusted(&h)
    }

    #[test]
    fn only_extensions_and_local_programs_are_trusted() {
        assert!(trusted(None, "127.0.0.1:8597"));
        assert!(trusted(Some("chrome-extension://abcdef"), "127.0.0.1:8597"));
        assert!(!trusted(Some("https://evil.example"), "127.0.0.1:8597"));
        assert!(!trusted(Some("http://localhost:3000"), "127.0.0.1:8597"));
        assert!(!trusted(Some("null"), "127.0.0.1:8597"));
        assert!(!trusted(None, "evil.example:8597"));
    }

    #[test]
    fn stream_pieces_are_junk_but_manifests_are_not() {
        assert!(is_junk_media("https://x.com/v/seg-12.ts?t=1"));
        assert!(!is_junk_media("https://x.com/v/master.m3u8"));
        assert!(!is_junk_media("https://x.com/v/movie.mp4"));
    }
}
