//! Downloading via the bundled `yt-dlp` for streaming sites (YouTube, etc.).
//!
//! `yt-dlp` handles the hard parts generic sniffing can't: signature/n-param
//! deciphering, adaptive-format selection, and muxing separate audio+video
//! back together with `ffmpeg`. We spawn it as a child process, download
//! fragments in parallel (IDM-style), and parse machine-readable progress.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::download::RunOutcome;
use crate::limit::{Control, Signal};
use crate::models::VideoOptions;
use crate::{helpers, tools};

/// One progress sample parsed from `yt-dlp`.
#[derive(Debug, Clone, Copy)]
pub struct YtProgress {
    pub downloaded: u64,
    pub total: u64,
    pub speed: u64,
    /// True once yt-dlp is muxing/merging/transcoding (post-download).
    pub merging: bool,
}

/// Marker prefixed to progress lines. `yt-dlp` consumes the `download:` *type*
/// selector in `--progress-template`, so we add our own literal sentinel to
/// reliably distinguish progress lines from yt-dlp's other stdout output.
const SENTINEL: &str = "XDMPROG|";

/// Audio formats offered, as yt-dlp names them.
const AUDIO: &[&str] = &["mp3", "m4a", "opus", "flac"];

/// The file extension produced for a given quality key.
pub fn output_ext(quality: &str, container: &str) -> &'static str {
    match quality {
        "mp3" => "mp3",
        "m4a" => "m4a",
        "opus" => "opus",
        "flac" => "flac",
        _ if container == "mkv" => "mkv",
        _ => "mp4",
    }
}

/// Build the format-selection args for a quality key: an audio format, a
/// maximum height, or anything else for the best there is.
fn format_args(quality: &str, container: &str) -> Vec<String> {
    let arg = |s: &str| s.to_string();
    if AUDIO.contains(&quality) {
        // Prefer sound that needs no conversion.
        let pick = format!("ba[ext={quality}]/ba/b");
        let mut v = vec![arg("-f"), pick, arg("-x"), arg("--audio-format"), arg(quality)];
        if quality == "mp3" {
            v.extend([arg("--audio-quality"), arg("0")]);
        }
        return v;
    }
    let pick = match quality.parse::<u32>() {
        Ok(h) => format!("bv*[height<={h}]+ba/b[height<={h}]/bv*+ba/b"),
        Err(_) => arg("bv*+ba/b"),
    };
    vec![
        arg("-f"),
        pick,
        // Resolution first; between equals, H.264/AAC, which plays everywhere.
        arg("-S"),
        arg("res,fps,+codec:avc:m4a"),
        arg("--merge-output-format"),
        arg(output_ext(quality, container)),
    ]
}

/// Arguments for subtitles and extras.
fn extra_args(quality: &str, v: &VideoOptions) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let audio = AUDIO.contains(&quality);
    // Language codes only: the value is a list of patterns to yt-dlp.
    let langs: Vec<&str> = v
        .subtitles
        .iter()
        .map(String::as_str)
        .filter(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)))
        .collect();
    if !audio && !langs.is_empty() {
        a.extend(["--write-subs", "--write-auto-subs", "--embed-subs", "--sub-langs"].map(String::from));
        a.push(langs.join(","));
        // Once embedded, the separate subtitle files are clutter.
        a.extend(["--compat-options", "no-keep-subs"].map(String::from));
        // One missing language shouldn't cost the user the video.
        a.push("--no-abort-on-error".into());
    }
    if v.embed_thumbnail {
        a.extend(["--embed-thumbnail", "--convert-thumbnails", "jpg"].map(String::from));
    }
    if audio || v.embed_thumbnail {
        a.push("--embed-metadata".into());
    }
    a
}

fn parse_u64(s: &str) -> u64 {
    s.trim().parse::<f64>().ok().map(|f| f as u64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mp3_is_audio_extraction_not_mp4() {
        assert_eq!(output_ext("mp3", ""), "mp3");
        let args = format_args("mp3", "");
        assert!(args.iter().any(|a| a == "--audio-format"));
        assert!(args.iter().any(|a| a == "mp3"));
        // Audio must NOT force an mp4 container.
        assert!(!args.iter().any(|a| a == "--merge-output-format"));
    }

    #[test]
    fn m4a_is_audio() {
        assert_eq!(output_ext("m4a", "mkv"), "m4a");
        assert!(format_args("m4a", "").iter().any(|a| a == "--audio-format"));
    }

    #[test]
    fn parses_final_destination_lines() {
        assert_eq!(
            parse_destination("[ExtractAudio] Destination: /d/song.mp3"),
            Some(PathBuf::from("/d/song.mp3"))
        );
        assert_eq!(
            parse_destination("[download] Destination: /d/clip.webm"),
            Some(PathBuf::from("/d/clip.webm"))
        );
        assert_eq!(
            parse_destination("[Merger] Merging formats into \"/d/clip.mp4\""),
            Some(PathBuf::from("/d/clip.mp4"))
        );
        assert_eq!(parse_destination("[youtube] Extracting URL"), None);
    }

    #[test]
    fn only_own_partials_are_removed() {
        for n in ["v.f137.mp4", "v.mp4.part", "v.f1.mp4.part-Frag3.part", "v.mp4.ytdl"] {
            assert!(is_partial(n, "v"), "{n}");
        }
        for n in ["v.mp4", "v2.mp4.part", "v.final.mp4"] {
            assert!(!is_partial(n, "v"), "{n}");
        }
    }

    #[test]
    fn video_presets_produce_mp4() {
        for q in ["best", "1080", "720", "480", "360"] {
            assert_eq!(output_ext(q, ""), "mp4");
            assert!(format_args(q, "").iter().any(|a| a == "--merge-output-format"));
        }
        assert_eq!(output_ext("1080", "mkv"), "mkv");
        assert!(format_args("1080", "").iter().any(|a| a.contains("height<=1080")));
    }

    #[test]
    fn subtitle_languages_cannot_smuggle_patterns() {
        let v = VideoOptions {
            subtitles: vec!["en".into(), "all,-live_chat".into(), "pt-BR".into()],
            ..Default::default()
        };
        let a = extra_args("720", &v);
        assert!(a.contains(&"en,pt-BR".to_string()), "{a:?}");
        assert!(extra_args("mp3", &v).iter().all(|x| x != "--sub-langs"));
    }

    #[test]
    fn lookups_list_real_qualities() {
        let j = serde_json::json!({
            "title": "Clip", "duration": 61.4, "webpage_url": "https://v.example/1",
            "formats": [
                {"vcodec": "none", "acodec": "mp4a", "filesize": 1000},
                {"vcodec": "avc1", "acodec": "none", "height": 1080, "fps": 30, "filesize": 9000},
                {"vcodec": "vp9", "acodec": "none", "height": 1080, "fps": 60, "filesize_approx": 12000.5},
                {"vcodec": "avc1", "acodec": "mp4a", "height": 360, "filesize": 3000},
                {"vcodec": "none", "acodec": "none", "height": 90, "format_note": "storyboard"},
            ],
            "subtitles": {"en": [{"name": "English"}], "live_chat": [{}]},
            "automatic_captions": {"en": [{"name": "English"}], "fr-orig": [{"name": "French"}]},
        });
        let i = parse_info(&j, "https://v.example/1");
        let q: Vec<_> = i.qualities.iter().map(|q| (q.height, q.fps, q.size)).collect();
        assert_eq!(q, [(1080, 60, 13000), (360, 0, 3000)]);
        assert!(i.has_audio && !i.playlist);
        let s: Vec<_> = i.subtitles.iter().map(|s| (s.code.as_str(), s.auto)).collect();
        assert_eq!(s, [("en", false), ("fr-orig", true)]);
    }

    #[test]
    fn lookups_list_playlists() {
        let j = serde_json::json!({
            "_type": "playlist", "title": "Mix",
            "entries": [
                {"url": "https://v.example/a", "title": "A", "duration": 5},
                {"title": "no link"},
                {"url": "file:///etc/passwd", "title": "bad"},
            ],
        });
        let i = parse_info(&j, "https://v.example/list");
        assert!(i.playlist);
        assert_eq!(i.entries.len(), 1);
    }

    #[test]
    fn errors_are_put_in_plain_words() {
        let e = explain("ERROR: [youtube] x: Sign in to confirm you\u{2019}re not a bot. Use --cookies");
        assert!(e.contains("signed in") && !e.contains("--cookies"), "{e}");
        assert_eq!(explain("ERROR: Unsupported URL: https://a"), "There's no video this app can find on that page");
        let reset = explain("ERROR: [x] Connection reset by peer (caused by TransportError('x'))");
        assert_eq!(reset, "[x] Connection reset by peer");
        assert!(is_transient(&reset) && !is_transient("This video is private"));
    }

    #[test]
    fn unreadable_browser_cookies_lead_to_a_try_without_them() {
        let opts = Options { cookies_browser: "chrome".into(), retries: 3, ..Default::default() };
        for e in [
            "could not find chrome cookies database in \"/Users/a/Library/Application Support/Google/Chrome\"",
            "could not find safari cookies database",
            "[Errno 1] Operation not permitted: '/Users/a/Library/Cookies/Cookies.binarycookies'",
            "Could not copy Chrome cookie database. See https://github.com/yt-dlp/yt-dlp/issues/7271 for more info",
            "file is not a database",
        ] {
            let retry = without_browser(&opts, &explain(&format!("ERROR: {e}"))).expect(e);
            assert!(retry.cookies_browser.is_empty() && retry.retries == 3);
            assert!(without_browser(&retry, BROWSER_UNREADABLE).is_none());
        }
        let sign_in = explain("ERROR: [youtube] x: Sign in to confirm your age. Use --cookies-from-browser or --cookies");
        assert!(without_browser(&opts, &sign_in).is_none());
        // Told to pick a browser when one is picked already would be no help.
        assert_eq!(after_retry(sign_in), BROWSER_UNREADABLE);
        assert_eq!(after_retry("This video is private".into()), "This video is private");
    }
}

const MISSING: &str = "The video helper (yt-dlp) is missing. Open Settings → Videos and click Update";

/// Is `yt-dlp` available? Returns its resolved path.
pub fn locate() -> Option<PathBuf> {
    tools::find_tool("yt-dlp")
}

/// Delete the temporary files an abandoned download left next to `out_path`.
pub fn remove_partials(out_path: &Path) {
    let (Some(dir), Some(stem)) = (out_path.parent(), out_path.file_stem()) else { return };
    let stem = stem.to_string_lossy();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if is_partial(&name, &stem) {
            std::fs::remove_file(e.path()).ok();
        }
    }
}

/// `stem.f137.mp4`, `stem.mp4.part`, `stem.mp4.part-Frag3.part`, `stem.mp4.ytdl`
fn is_partial(name: &str, stem: &str) -> bool {
    let Some(rest) = name.strip_prefix(stem).and_then(|r| r.strip_prefix('.')) else {
        return false;
    };
    let format_id = rest
        .strip_prefix('f')
        .and_then(|r| r.split_once('.'))
        .is_some_and(|(id, _)| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
    format_id || rest.ends_with(".part") || rest.ends_with(".ytdl")
}

/// Parse the true output path from a yt-dlp status line. The last such line
/// seen during a run is the final file (ExtractAudio/Merger come after the
/// raw download), so callers should keep the most recent match.
fn parse_destination(line: &str) -> Option<PathBuf> {
    let line = line.trim();
    for tag in [
        "[ExtractAudio] Destination: ",
        "[Merger] Merging formats into \"",
        "[download] Destination: ",
    ] {
        if let Some(rest) = line.strip_prefix(tag) {
            let rest = rest.trim().trim_end_matches('"');
            let side = [".vtt", ".srt", ".ass", ".ttml", ".jpg", ".webp", ".png"];
            if !rest.is_empty() && !side.iter().any(|e| rest.ends_with(e)) {
                return Some(PathBuf::from(rest));
            }
        }
    }
    None
}

/// Request details and limits passed through to yt-dlp.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Parallel fragment connections (IDM-style acceleration).
    pub concurrency: usize,
    /// Bytes/sec, 0 = unlimited.
    pub limit: u64,
    pub referrer: Option<String>,
    pub user_agent: Option<String>,
    /// `Cookie` header value the browser would send for the URL.
    pub cookie: Option<String>,
    pub proxy: String,
    pub overwrite: bool,
    pub retries: u32,
    /// Read cookies from this browser (yt-dlp's name for it). Empty = don't.
    pub cookies_browser: String,
    pub video: VideoOptions,
}

/// Browsers whose sign-in yt-dlp can use.
const BROWSERS: &[&str] = &["chrome", "firefox", "edge", "brave", "safari", "opera", "vivaldi", "chromium"];

/// What every run needs: helpers, network and sign-in. The returned file holds
/// the cookies and must outlive the command.
fn base_command(program: &Path, url: &str, opts: &Options) -> (tokio::process::Command, Option<CookieFile>) {
    let mut cmd = tools::command(program);
    // The user's own yt-dlp settings could change the output this code reads.
    cmd.arg("--ignore-config").arg("--no-color").arg("--socket-timeout").arg("30");
    if let Some(ff) = tools::ffmpeg_dir() {
        cmd.arg("--ffmpeg-location").arg(ff);
    } else {
        tracing::warn!("ffmpeg not found; audio conversion and merging will fail");
    }
    // YouTube lists most qualities only after solving a JavaScript puzzle.
    if let Some(deno) = tools::find_tool("deno") {
        let mut v = std::ffi::OsString::from("deno:");
        v.push(deno);
        cmd.arg("--js-runtimes").arg(v);
    }
    if let Some(r) = &opts.referrer {
        cmd.arg("--referer").arg(r);
    }
    if let Some(ua) = &opts.user_agent {
        cmd.arg("--user-agent").arg(ua);
    }
    if !opts.proxy.trim().is_empty() {
        cmd.arg("--proxy").arg(opts.proxy.trim());
    }
    let cookies = opts
        .cookie
        .as_deref()
        .filter(|c| !c.is_empty())
        .and_then(|c| CookieFile::new(url, c));
    if let Some(c) = &cookies {
        cmd.arg("--cookies").arg(&c.0);
    } else if BROWSERS.contains(&opts.cookies_browser.as_str()) {
        cmd.arg("--cookies-from-browser").arg(&opts.cookies_browser);
    }
    (cmd, cookies)
}

const NEEDS_SIGN_IN: &str = "The site only shows this video to signed-in visitors. Choose the browser you're signed in \
     with under Settings → Videos, or start the download from the browser extension";

/// The chosen browser's cookies are out of reach: not installed, never used,
/// locked, or (on a Mac) kept from other apps by the system.
const BROWSER_UNREADABLE: &str = if cfg!(target_os = "macos") {
    "The site asked for a sign-in, but the cookies of the browser chosen under Settings → Videos \
     couldn't be read. Start the download from the browser extension, or allow XDM Next under System \
     Settings → Privacy & Security → Full Disk Access. If it's only a \"not a bot\" check, trying \
     again later may be enough"
} else {
    "The site asked for a sign-in, but the cookies of the browser chosen under Settings → Videos \
     couldn't be read. Start the download from the browser extension, or choose another browser. If \
     it's only a \"not a bot\" check, trying again later may be enough"
};

/// Did yt-dlp give up on the browser's cookies, before even opening the page?
fn is_cookie_failure(msg: &str) -> bool {
    let msg = msg.to_lowercase();
    // Sites' own errors suggest `--cookies`; those are about signing in.
    !msg.contains("--cookies")
        && ["cookie", "not a database", "dpapi"].iter().any(|s| msg.contains(s))
}

/// Most videos need no sign-in, so unreadable browser cookies shouldn't stop
/// them. Returns the options to try again with.
fn without_browser(opts: &Options, error: &str) -> Option<Options> {
    (error == BROWSER_UNREADABLE && !opts.cookies_browser.is_empty())
        .then(|| Options { cookies_browser: String::new(), ..opts.clone() })
}

/// The error to show when the try without browser cookies failed too.
fn after_retry(error: String) -> String {
    if error == NEEDS_SIGN_IN { BROWSER_UNREADABLE.into() } else { error }
}

/// Turn yt-dlp's last error into something a person can act on.
fn explain(stderr: &str) -> String {
    let line = stderr
        .lines()
        .rev()
        .find(|l| l.starts_with("ERROR:"))
        .or_else(|| stderr.lines().rev().find(|l| l.to_lowercase().contains("error")))
        .unwrap_or("")
        .trim();
    let msg = line.strip_prefix("ERROR:").unwrap_or(line);
    let msg = msg.split(" (caused by").next().unwrap_or(msg).trim();
    let has = |s: &str| msg.contains(s);
    if has("Sign in to confirm") || has("cookies-from-browser") || has("login required") {
        NEEDS_SIGN_IN.into()
    } else if is_cookie_failure(msg) {
        BROWSER_UNREADABLE.into()
    } else if has("Unsupported URL") || has("no video") || has("No video") {
        "There's no video this app can find on that page".into()
    } else if has("Private video") {
        "This video is private".into()
    } else if has("DRM") {
        "This video is copy-protected (DRM) and can't be downloaded".into()
    } else if msg.is_empty() {
        "yt-dlp stopped without saying why".into()
    } else {
        msg.to_string()
    }
}

/// Errors that may well be gone a moment later.
pub fn is_transient(error: &str) -> bool {
    [
        "Connection reset",
        "Connection aborted",
        "timed out",
        "IncompleteRead",
        "Temporary failure",
        "HTTP Error 429",
        "HTTP Error 500",
        "HTTP Error 502",
        "HTTP Error 503",
        "HTTP Error 504",
    ]
    .iter()
    .any(|s| error.contains(s))
}

/// Errors that usually mean a site changed and yt-dlp needs to catch up.
pub fn looks_outdated(error: &str) -> bool {
    [
        "Unable to extract",
        "HTTP Error 403",
        "Requested format is not available",
        "needs to be reloaded",
        "nsig",
        "challenge",
        "Signature",
        "player response",
    ]
    .iter()
    .any(|s| error.contains(s))
}

// ---- look-up -------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize)]
pub struct Quality {
    pub height: u32,
    /// 0 = unknown.
    pub fps: u32,
    /// Estimated bytes including sound, 0 = unknown.
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Subtitle {
    pub code: String,
    pub name: String,
    /// Made by a machine rather than a person.
    pub auto: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub url: String,
    pub title: String,
    /// Seconds, 0 = unknown.
    pub duration: u64,
}

/// What a page has to offer.
#[derive(Debug, Clone, Default, Serialize)]
pub struct VideoInfo {
    pub url: String,
    pub title: String,
    pub uploader: Option<String>,
    pub duration: u64,
    pub thumbnail: Option<String>,
    pub live: bool,
    pub has_audio: bool,
    /// Best first.
    pub qualities: Vec<Quality>,
    pub subtitles: Vec<Subtitle>,
    pub playlist: bool,
    pub entries: Vec<Entry>,
}

fn parse_info(j: &Value, url: &str) -> VideoInfo {
    let text = |v: &Value, k: &str| v[k].as_str().filter(|s| !s.trim().is_empty()).map(str::to_string);
    let num = |v: &Value, k: &str| v[k].as_f64().unwrap_or(0.0).max(0.0) as u64;
    let web = |u: &String| u.starts_with("https://") || u.starts_with("http://");
    let mut info = VideoInfo {
        url: text(j, "webpage_url").filter(web).unwrap_or_else(|| url.to_string()),
        title: text(j, "title").unwrap_or_else(|| "Video".into()),
        uploader: text(j, "uploader").or_else(|| text(j, "channel")),
        duration: num(j, "duration"),
        thumbnail: text(j, "thumbnail").filter(|t| t.starts_with("https://")),
        live: j["is_live"].as_bool().unwrap_or(false),
        playlist: j["_type"] == "playlist",
        ..Default::default()
    };
    if info.playlist {
        info.entries = j["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| {
                let url = text(e, "url").or_else(|| text(e, "webpage_url")).filter(web)?;
                let title = text(e, "title").unwrap_or_else(|| url.clone());
                Some(Entry { title, duration: num(e, "duration"), url })
            })
            .collect();
        return info;
    }

    let none = Vec::new();
    let formats = j["formats"].as_array().unwrap_or(&none);
    let size = |f: &Value| num(f, "filesize").max(num(f, "filesize_approx"));
    // Some sites leave the codecs out; only an explicit "none" counts.
    let lacks = |f: &Value, k: &str| f[k] == "none";
    let sound = formats
        .iter()
        .filter(|f| lacks(f, "vcodec") && !lacks(f, "acodec"))
        .map(size)
        .max()
        .unwrap_or(0);
    info.has_audio = formats.iter().any(|f| !lacks(f, "acodec")) || formats.is_empty();
    for f in formats.iter().filter(|f| !lacks(f, "vcodec")) {
        let height = num(f, "height") as u32;
        if height == 0 {
            continue;
        }
        let fps = num(f, "fps") as u32;
        let bytes = match size(f) {
            0 => 0,
            n if lacks(f, "acodec") => n + sound,
            n => n,
        };
        match info.qualities.iter_mut().find(|q| q.height == height) {
            Some(q) if fps > q.fps => *q = Quality { height, fps, size: bytes.max(q.size) },
            Some(q) => q.size = q.size.max(bytes),
            None => info.qualities.push(Quality { height, fps, size: bytes }),
        }
    }
    info.qualities.sort_by_key(|q| std::cmp::Reverse(q.height));

    for (key, auto) in [("subtitles", false), ("automatic_captions", true)] {
        for (code, tracks) in j[key].as_object().into_iter().flatten() {
            // YouTube offers machine translations into 150 languages; keep the
            // ones made from what is actually said.
            let keep = if auto { code.ends_with("-orig") || code == "en" } else { code != "live_chat" };
            if keep && !info.subtitles.iter().any(|s| s.code == *code) {
                let name = text(&tracks[0], "name").unwrap_or_else(|| code.clone());
                info.subtitles.push(Subtitle { code: code.clone(), name, auto });
            }
        }
    }
    info
}

/// Ask what a page offers, without downloading it.
pub async fn lookup(url: &str, opts: &Options) -> Result<VideoInfo, String> {
    let first = lookup_once(url, opts).await;
    let Some(opts) = first.as_ref().err().and_then(|e| without_browser(opts, e)) else { return first };
    tracing::warn!("browser cookies unreadable; looking up without them");
    lookup_once(url, &opts).await.map_err(after_retry)
}

async fn lookup_once(url: &str, opts: &Options) -> Result<VideoInfo, String> {
    helpers::ready().await;
    let program = locate().ok_or(MISSING)?;
    let (mut cmd, _cookies) = base_command(&program, url, opts);
    cmd.args(["--dump-single-json", "--flat-playlist", "--no-playlist", "--playlist-end", "500"]);
    cmd.arg("--").arg(url);
    let out = tokio::time::timeout(Duration::from_secs(90), cmd.output())
        .await
        .map_err(|_| "The site took too long to answer".to_string())?
        .map_err(|e| format!("failed to start yt-dlp: {e}"))?;
    if !out.status.success() {
        return Err(explain(&String::from_utf8_lossy(&out.stderr)));
    }
    let json: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    if json.is_null() {
        return Err(explain(&String::from_utf8_lossy(&out.stderr)));
    }
    Ok(parse_info(&json, url))
}

/// Cookies go through a private temporary file: on the command line they'd be
/// visible to every user of the machine.
struct CookieFile(PathBuf);

impl CookieFile {
    fn new(url: &str, cookie: &str) -> Option<Self> {
        let u = url::Url::parse(url).ok()?;
        let secure = if u.scheme() == "https" { "TRUE" } else { "FALSE" };
        let mut text = String::from("# Netscape HTTP Cookie File\n");
        for (k, v) in cookie.split(';').filter_map(|c| c.trim().split_once('=')) {
            if [k, v].iter().any(|s| s.contains(['\t', '\n', '\r'])) {
                continue;
            }
            text += &format!("{}\tFALSE\t/\t{secure}\t0\t{k}\t{v}\n", u.host_str()?);
        }
        let path = std::env::temp_dir().join(format!("xdm-{}.txt", uuid::Uuid::new_v4()));
        crate::util::write_atomic(&path, text.as_bytes()).ok()?;
        Some(CookieFile(path))
    }
}

impl Drop for CookieFile {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

/// Run a yt-dlp download into the directory of `out_path`, returning the run
/// outcome and the **actual** file yt-dlp produced (its extension/name may
/// differ from `out_path` — e.g. audio remuxed to mp3).
///
/// * `quality` — one of `best`, `2160`, `1440`, `1080`, `720`, `480`, `360`,
///   `mp3`, `m4a`.
pub async fn run<F>(
    url: &str,
    out_path: &Path,
    quality: &str,
    opts: &Options,
    control: Arc<Control>,
    mut on_progress: F,
) -> (RunOutcome, Option<PathBuf>)
where
    F: FnMut(YtProgress) + Send,
{
    let first = run_once(url, out_path, quality, opts, control.clone(), &mut on_progress).await;
    let retry = match &first.0 {
        RunOutcome::Failed(e) => without_browser(opts, e),
        _ => None,
    };
    let Some(opts) = retry else { return first };
    tracing::warn!("browser cookies unreadable; downloading without them");
    match run_once(url, out_path, quality, &opts, control, &mut on_progress).await {
        (RunOutcome::Failed(e), p) => (RunOutcome::Failed(after_retry(e)), p),
        done => done,
    }
}

async fn run_once<F>(
    url: &str,
    out_path: &Path,
    quality: &str,
    opts: &Options,
    control: Arc<Control>,
    on_progress: &mut F,
) -> (RunOutcome, Option<PathBuf>)
where
    F: FnMut(YtProgress) + Send,
{
    tokio::select! {
        _ = helpers::ready() => {}
        s = control.stopped() => return (s.into(), None),
    }
    let Some(program) = locate() else { return (RunOutcome::Failed(MISSING.into()), None) };

    // Let yt-dlp own the naming + location: it writes `<stem>.<real-ext>` into
    // `dir`, so files always land in the download folder and the extension
    // matches what was actually produced.
    let dir = out_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    // `%` starts a field in yt-dlp's output template.
    let stem = out_path
        .file_stem()
        .map(|s| s.to_string_lossy().replace('%', "%%"))
        .unwrap_or_else(|| "download".into());
    tokio::fs::create_dir_all(&dir).await.ok();

    let (mut cmd, _cookies) = base_command(&program, url, opts);
    cmd.args(format_args(quality, &opts.video.container));
    cmd.args(extra_args(quality, &opts.video));
    cmd.arg("-P")
        .arg(&dir)
        .arg("-o")
        .arg(format!("{stem}.%(ext)s"))
        .arg("--no-playlist")
        .arg("--no-mtime")
        .arg("--continue")
        .arg("--concurrent-fragments")
        .arg(opts.concurrency.max(1).to_string())
        .arg("--retries")
        .arg(opts.retries.max(1).to_string())
        .arg("--fragment-retries")
        .arg(opts.retries.max(1).to_string())
        .arg("--newline")
        .arg("--progress-template")
        .arg(format!(
            "download:{SENTINEL}%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s"
        ));

    if opts.limit > 0 {
        cmd.arg("--limit-rate").arg(opts.limit.to_string());
    }
    if opts.overwrite {
        cmd.arg("--force-overwrites");
    }
    // Last, after `--`, so a hostile "URL" can't be read as an option.
    cmd.arg("--").arg(url);

    tracing::info!(
        "yt-dlp start: quality={quality} dir={dir:?} stem={stem} program={program:?}"
    );

    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (RunOutcome::Failed(format!("failed to start yt-dlp: {e}")), None),
    };

    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let mut out_lines = BufReader::new(stdout).lines();
    let mut err_reader = BufReader::new(stderr).lines();

    let err_handle = tokio::spawn(async move {
        let mut buf = String::new();
        while let Ok(Some(line)) = err_reader.next_line().await {
            if buf.len() < 4000 {
                buf.push_str(&line);
                buf.push('\n');
            }
        }
        buf
    });

    let mut final_path: Option<PathBuf> = None;
    // Picture and sound arrive as separate files; add them up so the total
    // never runs backwards.
    let (mut earlier, mut last) = (0u64, 0u64);
    let mut stopped: Option<Signal> = None;
    loop {
        let next = tokio::select! {
            sig = control.stopped() => {
                let _ = child.start_kill();
                stopped = Some(sig);
                break;
            }
            line = out_lines.next_line() => line,
        };
        match next {
            Ok(Some(line)) => {
                if let Some(rest) = line.strip_prefix(SENTINEL) {
                    let parts: Vec<&str> = rest.split('|').collect();
                    if parts.len() >= 4 {
                        let downloaded = parse_u64(parts[0]);
                        let total = {
                            let t = parse_u64(parts[1]);
                            if t > 0 { t } else { parse_u64(parts[2]) }
                        };
                        let speed = parse_u64(parts[3]);
                        if downloaded < last / 2 {
                            earlier += last;
                        }
                        last = downloaded;
                        let downloaded = earlier + downloaded;
                        let total = if total > 0 { earlier + total } else { 0 };
                        on_progress(YtProgress { downloaded, total, speed, merging: false });
                    }
                } else {
                    if let Some(p) = parse_destination(&line) {
                        final_path = Some(p);
                    }
                    if line.contains("[Merger]")
                        || line.contains("[ExtractAudio]")
                        || line.contains("Merging")
                    {
                        on_progress(YtProgress { downloaded: 0, total: 0, speed: 0, merging: true });
                    }
                }
            }
            Ok(None) | Err(_) => break,
        }
    }

    if let Some(sig) = stopped {
        let _ = child.wait().await;
        return (
            sig.into(),
            final_path,
        );
    }

    let status = match child.wait().await {
        Ok(s) => s,
        Err(e) => return (RunOutcome::Failed(e.to_string()), None),
    };
    let stderr_text = err_handle.await.unwrap_or_default();

    if status.success() {
        let out = final_path.clone().filter(|p| p.exists());
        tracing::info!("yt-dlp done: reported={final_path:?} resolved={out:?}");
        (RunOutcome::Completed, out)
    } else {
        tracing::error!("yt-dlp failed ({status}): {}", stderr_text.trim());
        (RunOutcome::Failed(explain(&stderr_text)), None)
    }
}
