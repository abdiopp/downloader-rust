//! The link grabber: turn pasted text, web pages and metalinks into a list of
//! checked links the user can pick from.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Duration;

use futures_util::StreamExt;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::download::{self, Failure};
use crate::models::{DownloadKind, DownloadSource};
use crate::util;

/// Pages larger than this aren't searched for links.
const MAX_PAGE: usize = 4 << 20;
/// Most links one `[001-999]` pattern or page may produce.
const MAX_LINKS: usize = 1000;

/// One link, checked and ready to download.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Link {
    pub url: String,
    pub filename: String,
    /// 0 = unknown.
    pub size: u64,
    pub kind: DownloadKind,
    pub source: DownloadSource,
    /// Why the link can't be downloaded, if it can't.
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub hash: Option<String>,
    #[serde(default)]
    pub mirrors: Vec<String>,
    /// Page the link was found on.
    #[serde(default)]
    pub referrer: Option<String>,
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid pattern"))
}

/// Find every link in free text, in order, without duplicates.
pub fn extract_urls(text: &str) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = re(&RE, r#"(?i)(?:https?://|ftp://|magnet:\?)[^\s"'<>`]+"#);
    let mut seen = HashSet::new();
    re.find_iter(text)
        .map(|m| {
            let mut s = m.as_str();
            // Punctuation around the link isn't part of it, but balanced
            // brackets (wiki URLs, [01-10] patterns) are.
            loop {
                let Some(last) = s.chars().last() else { break };
                let unbalanced = |o: char, c: char| {
                    last == c && s.matches(c).count() > s.matches(o).count()
                };
                if matches!(last, '.' | ',' | ';' | '!' | '|' | '*')
                    || unbalanced('(', ')')
                    || unbalanced('[', ']')
                    || unbalanced('{', '}')
                {
                    s = &s[..s.len() - last.len_utf8()];
                } else {
                    break;
                }
            }
            s.to_string()
        })
        .filter(|s| seen.insert(s.clone()))
        .collect()
}

/// Expand `file[01-20].zip` into numbered links, keeping zero padding.
pub fn expand_pattern(url: &str) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = re(&RE, r"\[(\d{1,9})-(\d{1,9})\]");
    let Some(c) = re.captures(url) else {
        return vec![url.to_string()];
    };
    let (a, b): (u32, u32) = (c[1].parse().unwrap_or(0), c[2].parse().unwrap_or(0));
    if b < a || (b - a) as usize >= MAX_LINKS {
        return vec![url.to_string()];
    }
    let m = c.get(0).unwrap();
    let pad = if c[1].starts_with('0') { c[1].len() } else { 0 };
    (a..=b)
        .flat_map(|n| expand_pattern(&format!("{}{n:0pad$}{}", &url[..m.start()], &url[m.end()..])))
        .take(MAX_LINKS)
        .collect()
}

/// Sites whose *pages* are videos, resolved by yt-dlp.
const VIDEO_SITES: &[&str] =
    &["youtube.com", "youtu.be", "vimeo.com", "dailymotion.com", "twitch.tv"];

fn path_ext(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let last = path.rsplit('/').next().unwrap_or("");
    last.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

fn is_manifest_type(mime: &str) -> bool {
    let m = mime.to_ascii_lowercase();
    m.contains("mpegurl") || m.contains("dash+xml")
}

/// Decide how a link must be fetched. A streaming manifest fetched directly
/// is only a text file, and a video page only HTML.
pub fn detect_source(url: &str, content_type: Option<&str>) -> DownloadSource {
    if crate::torrent::is_torrent_input(url) {
        return DownloadSource::Torrent;
    }
    let ext = path_ext(url);
    let site = util::host_of(url)
        .is_some_and(|h| VIDEO_SITES.iter().any(|s| util::host_matches(&h, s)));
    if matches!(ext.as_str(), "m3u8" | "mpd")
        || content_type.is_some_and(is_manifest_type)
        || (site && DownloadKind::from_filename(&format!("x.{ext}")) == DownloadKind::File)
        || (site && ext.is_empty())
    {
        return DownloadSource::Ytdlp;
    }
    DownloadSource::Http
}

pub fn is_metalink(url: &str) -> bool {
    matches!(path_ext(url).as_str(), "metalink" | "meta4")
}

/// Links on a page that point at files.
pub fn links_in_page(html: &str, base: &str) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = re(&RE, r#"(?i)(?:href|src)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>"']+))"#);
    let Ok(base) = url::Url::parse(base) else { return vec![] };
    let mut seen = HashSet::new();
    re.captures_iter(html)
        .filter_map(|c| c.get(1).or(c.get(2)).or(c.get(3)))
        .filter_map(|m| {
            let raw = m.as_str().trim().replace("&amp;", "&");
            if raw.starts_with("magnet:") {
                return Some(raw);
            }
            let mut u = base.join(&raw).ok()?;
            u.set_fragment(None);
            let file = matches!(u.scheme(), "http" | "https" | "ftp") && {
                let ext = path_ext(u.path());
                !matches!(
                    DownloadKind::from_filename(&format!("x.{ext}")),
                    DownloadKind::File | DownloadKind::Other
                ) || is_metalink(u.path())
                    || ext == "torrent"
            };
            file.then(|| u.to_string())
        })
        .filter(|u| seen.insert(u.clone()))
        .take(MAX_LINKS)
        .collect()
}

/// Parse a metalink (v3 or v4) document.
pub fn parse_metalink(xml: &str) -> Result<Vec<Link>, String> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_str(xml);
    let mut out: Vec<Link> = Vec::new();
    let mut cur: Option<(Link, Vec<(u32, String)>, Vec<String>)> = None;
    let mut tag = String::new();
    let mut attrs: HashMap<String, String> = HashMap::new();
    let mut text = String::new();
    loop {
        match r.read_event().map_err(|e| format!("Invalid metalink: {e}"))? {
            Event::Eof => break,
            Event::Start(e) => {
                tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                attrs = e
                    .attributes()
                    .flatten()
                    .filter_map(|a| {
                        Some((
                            String::from_utf8_lossy(a.key.local_name().as_ref()).to_string(),
                            a.unescape_value().ok()?.to_string(),
                        ))
                    })
                    .collect();
                text.clear();
                if tag == "file" {
                    let name = attrs.get("name").cloned().unwrap_or_default();
                    // Metalinks may carry paths; keep only the file name.
                    let name = name.rsplit(['/', '\\']).next().unwrap_or("");
                    let link = Link {
                        filename: util::sanitize_filename(name),
                        ..Default::default()
                    };
                    cur = Some((link, vec![], vec![]));
                }
            }
            Event::Text(t) => text.push_str(&t.unescape().unwrap_or_default()),
            Event::CData(t) => text.push_str(&String::from_utf8_lossy(&t)),
            Event::End(e) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                let value = text.trim().to_string();
                let Some((link, urls, hashes)) = cur.as_mut() else { continue };
                // Hashes inside <pieces> carry no type, so they're skipped.
                match name.as_str() {
                    "size" if tag == "size" => link.size = value.parse().unwrap_or(0),
                    "hash" if tag == "hash" => {
                        if let Some(h) = attrs
                            .get("type")
                            .and_then(|t| crate::hash::parse(&format!("{t}:{value}")))
                        {
                            hashes.push(h);
                        }
                    }
                    "url" if tag == "url" => {
                        // v4: priority 1 is best. v3: preference 100 is best.
                        let num = |k: &str| attrs.get(k).and_then(|v| v.parse::<u32>().ok());
                        let rank = num("priority")
                            .or_else(|| num("preference").map(|p| 100 - p.min(100)))
                            .unwrap_or(1000);
                        if !extract_urls(&value).is_empty() && !is_metalink(&value) {
                            urls.push((rank, value));
                        }
                    }
                    "file" => {
                        let (mut link, mut urls, hashes) = cur.take().unwrap();
                        urls.sort_by_key(|u| u.0);
                        let mut urls = urls.into_iter().map(|u| u.1);
                        if let Some(first) = urls.next() {
                            link.url = first;
                            link.mirrors = urls.collect();
                            link.kind = DownloadKind::from_filename(&link.filename);
                            // Longest digest = strongest.
                            link.hash = hashes.into_iter().max_by_key(String::len);
                            out.push(link);
                        }
                    }
                    _ => {}
                }
                tag.clear();
            }
            _ => {}
        }
    }
    if out.is_empty() {
        return Err("No links in this metalink".into());
    }
    Ok(out)
}

/// Fetch a text document, refusing anything oversized.
pub async fn fetch_text(client: &reqwest::Client, url: &str) -> Result<String, String> {
    let get = async {
        let resp = client
            .get(url)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.without_url().to_string())?;
        let mut body = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(c) = stream.next().await {
            body.extend_from_slice(&c.map_err(|e| e.without_url().to_string())?);
            if body.len() > MAX_PAGE {
                return Err("The page is too large".to_string());
            }
        }
        Ok(String::from_utf8_lossy(&body).to_string())
    };
    tokio::time::timeout(Duration::from_secs(30), get)
        .await
        .unwrap_or_else(|_| Err("Timed out".into()))
}

/// Check one link. A web page yields the files it links to.
async fn check(client: &reqwest::Client, url: String, referrer: Option<String>) -> Vec<Link> {
    let mut link = Link {
        filename: util::derive_filename(&url, None),
        source: detect_source(&url, None),
        referrer: referrer.clone(),
        url: url.clone(),
        ..Default::default()
    };
    link.kind = DownloadKind::from_filename(&link.filename);
    let timeout = Duration::from_secs(20);
    match link.source {
        DownloadSource::Torrent => {
            link.filename = crate::torrent::display_name(&url);
            return vec![link];
        }
        DownloadSource::Ytdlp => {
            link.kind = DownloadKind::Video;
            return vec![link];
        }
        DownloadSource::Http => {}
    }
    let failed = |mut link: Link, f: Failure| {
        link.error = Some(f.message);
        vec![link]
    };
    if url.to_ascii_lowercase().starts_with("ftp://") {
        return match crate::ftp::probe(&url, timeout).await {
            Ok(size) => {
                link.size = size.unwrap_or(0);
                vec![link]
            }
            Err(f) => failed(link, f),
        };
    }
    if is_metalink(&url) {
        let res = fetch_text(client, &url).await.and_then(|t| parse_metalink(&t));
        return res.unwrap_or_else(|e| {
            link.error = Some(e);
            vec![link]
        });
    }
    let headers = download::to_header_map(&HashMap::new(), None, referrer.as_deref());
    let p = match download::probe(client, &url, &headers, timeout).await {
        Ok(p) => p,
        Err(f) => return failed(link, f),
    };
    let mime = p.content_type.clone().unwrap_or_default();
    let attachment = p.filename.is_some();
    if let Some(n) = p.filename {
        link.filename = util::sanitize_filename(&n);
    } else if util::split_ext(&link.filename).1.is_empty() {
        if let Some(ext) = util::ext_for_mime(&mime) {
            link.filename = format!("{}.{ext}", link.filename);
        }
    }
    link.kind = DownloadKind::from_filename(&link.filename);
    link.size = p.size.unwrap_or(0);
    link.hash = p.hash;
    if is_manifest_type(&mime) {
        link.source = DownloadSource::Ytdlp;
        link.size = 0;
        return vec![link];
    }
    // Follow pages one level deep only (`referrer` is set on the second).
    if mime.starts_with("text/html") && !attachment && referrer.is_none() {
        let found = match fetch_text(client, &url).await {
            Ok(html) => links_in_page(&html, &url),
            Err(_) => vec![],
        };
        if found.is_empty() {
            // Maybe a video page: yt-dlp knows 1000+ sites.
            link.source = DownloadSource::Ytdlp;
            link.kind = DownloadKind::Video;
            link.size = 0;
            return vec![link];
        }
        return check_all(client, found, Some(url)).await;
    }
    vec![link]
}

/// Check many links at once, keeping their order.
pub fn check_all<'a>(
    client: &'a reqwest::Client,
    urls: Vec<String>,
    referrer: Option<String>,
) -> futures_util::future::BoxFuture<'a, Vec<Link>> {
    Box::pin(async move {
        let lists: Vec<Vec<Link>> = futures_util::stream::iter(urls)
            .map(|u| check(client, u, referrer.clone()))
            .buffered(8)
            .collect()
            .await;
        let mut seen = HashSet::new();
        lists
            .into_iter()
            .flatten()
            .filter(|l| seen.insert(l.url.clone()))
            .take(MAX_LINKS)
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_found_in_messy_text() {
        let t = "see https://a.com/x.zip, (https://en.wikipedia.org/wiki/Foo_(bar)) \
                 <a href=\"http://b.com/y?z=1\">..</a> https://a.com/x.zip. magnet:?xt=urn:btih:abc&dn=q";
        assert_eq!(
            extract_urls(t),
            [
                "https://a.com/x.zip",
                "https://en.wikipedia.org/wiki/Foo_(bar)",
                "http://b.com/y?z=1",
                "magnet:?xt=urn:btih:abc&dn=q"
            ]
        );
        assert_eq!(extract_urls("http://a/f[01-03].zip"), ["http://a/f[01-03].zip"]);
    }

    #[test]
    fn patterns_expand_with_padding() {
        assert_eq!(
            expand_pattern("http://a/f[08-10].zip"),
            ["http://a/f08.zip", "http://a/f09.zip", "http://a/f10.zip"]
        );
        assert_eq!(expand_pattern("http://a/[1-2]/[1-2]").len(), 4);
        assert_eq!(expand_pattern("http://a/[1-999999]").len(), 1);
        assert_eq!(expand_pattern("http://[::1]/x"), ["http://[::1]/x"]);
    }

    #[test]
    fn sources() {
        use DownloadSource::*;
        for (u, want) in [
            ("https://www.youtube.com/watch?v=abc", Ytdlp),
            ("https://cdn.x.com/live/master.m3u8?t=1", Ytdlp),
            ("https://x.com/a.mp4", Http),
            ("magnet:?xt=urn:btih:1", Torrent),
            ("https://notyoutube.com/watch", Http),
        ] {
            assert_eq!(detect_source(u, None), want, "{u}");
        }
        assert_eq!(detect_source("https://x.com/s", Some("application/x-mpegURL")), Ytdlp);
    }

    #[test]
    fn page_links_resolve_and_filter() {
        let html = r#"<a href="/d/a.zip?x=1&amp;y=2#top">A</a><a href='b.pdf'>B</a>
                      <a href=about>no</a><script src="app.js"></script><a href="/d/a.zip?x=1&y=2">dup</a>"#;
        assert_eq!(
            links_in_page(html, "https://h.com/p/index.html"),
            ["https://h.com/d/a.zip?x=1&y=2", "https://h.com/p/b.pdf"]
        );
    }

    #[test]
    fn metalink_v4_and_v3() {
        let sha = "a".repeat(64);
        let v4 = format!(
            r#"<?xml version="1.0"?><metalink xmlns="urn:ietf:params:xml:ns:metalink">
            <file name="../../evil/x.iso"><size>42</size><hash type="md5">{}</hash>
            <hash type="sha-256">{sha}</hash><pieces length="1" type="sha-1"><hash>{}</hash></pieces>
            <url priority="2">http://slow/x.iso</url><url priority="1">http://fast/x.iso?a=1&amp;b=2</url>
            </file></metalink>"#,
            "b".repeat(32), "c".repeat(40)
        );
        let l = &parse_metalink(&v4).unwrap()[0];
        assert_eq!((l.filename.as_str(), l.size), ("x.iso", 42));
        assert_eq!(l.url, "http://fast/x.iso?a=1&b=2");
        assert_eq!(l.mirrors, ["http://slow/x.iso"]);
        assert_eq!(l.hash, Some(format!("sha256:{sha}")));

        let v3 = r#"<metalink version="3.0"><files><file name="y.zip"><resources>
            <url type="http" preference="10">http://b/y.zip</url>
            <url type="http" preference="90">http://a/y.zip</url></resources></file></files></metalink>"#;
        assert_eq!(parse_metalink(v3).unwrap()[0].url, "http://a/y.zip");
        assert!(parse_metalink("<html></html>").is_err());
    }
}
