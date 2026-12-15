//! Downloading via the bundled `yt-dlp` for streaming sites (YouTube, etc.).
//!
//! `yt-dlp` handles the hard parts generic sniffing can't: signature/n-param
//! deciphering, adaptive-format selection, and muxing separate audio+video
//! back together with `ffmpeg`. We spawn it as a child process, download
//! fragments in parallel (IDM-style), and parse machine-readable progress.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use tokio::io::{AsyncBufReadExt, BufReader};

use crate::download::RunOutcome;
use crate::limit::{Control, Signal};
use crate::tools;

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

/// The file extension produced for a given quality key.
pub fn output_ext(quality: &str) -> &'static str {
    match quality {
        "mp3" => "mp3",
        "m4a" => "m4a",
        _ => "mp4",
    }
}

/// Build the format-selection args for a quality key.
fn format_args(quality: &str) -> Vec<String> {
    match quality {
        "mp3" => vec![
            "-f".into(),
            "ba/b".into(),
            "-x".into(),
            "--audio-format".into(),
            "mp3".into(),
            "--audio-quality".into(),
            "0".into(),
        ],
        "m4a" => vec![
            "-f".into(),
            "ba[ext=m4a]/ba/b".into(),
            "-x".into(),
            "--audio-format".into(),
            "m4a".into(),
        ],
        // Height-capped video presets, preferring compatible mp4/m4a.
        "2160" | "1440" | "1080" | "720" | "480" | "360" => {
            let h = quality;
            vec![
                "-f".into(),
                format!(
                    "bv*[height<={h}][ext=mp4]+ba[ext=m4a]/bv*[height<={h}]+ba/b[height<={h}]/b"
                ),
                "--merge-output-format".into(),
                "mp4".into(),
            ]
        }
        // "best" / anything else: best video+audio, prefer compatible H.264/AAC.
        _ => vec![
            "-f".into(),
            "bv*[ext=mp4][vcodec^=avc1]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b".into(),
            "--merge-output-format".into(),
            "mp4".into(),
        ],
    }
}

fn parse_u64(s: &str) -> u64 {
    s.trim().parse::<f64>().ok().map(|f| f as u64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mp3_is_audio_extraction_not_mp4() {
        assert_eq!(output_ext("mp3"), "mp3");
        let args = format_args("mp3");
        assert!(args.iter().any(|a| a == "--audio-format"));
        assert!(args.iter().any(|a| a == "mp3"));
        // Audio must NOT force an mp4 container.
        assert!(!args.iter().any(|a| a == "--merge-output-format"));
    }

    #[test]
    fn m4a_is_audio() {
        assert_eq!(output_ext("m4a"), "m4a");
        assert!(format_args("m4a").iter().any(|a| a == "--audio-format"));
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
            assert_eq!(output_ext(q), "mp4");
            assert!(format_args(q).iter().any(|a| a == "--merge-output-format"));
        }
    }
}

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
        "[FixupM4a] ",
    ] {
        if let Some(rest) = line.strip_prefix(tag) {
            let rest = rest.trim().trim_end_matches('"');
            if !rest.is_empty() {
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
    let program = match locate() {
        Some(p) => p,
        None => {
            return (
                RunOutcome::Failed(
                    "yt-dlp not found. Run scripts/fetch-ytdlp.sh or install it (brew install yt-dlp)."
                        .into(),
                ),
                None,
            )
        }
    };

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

    let ffmpeg = tools::ffmpeg_dir();

    let mut cmd = tools::command(&program);
    cmd.args(format_args(quality));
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
        .arg("--socket-timeout")
        .arg("30")
        .arg("--newline")
        .arg("--no-color")
        .arg("--progress-template")
        .arg(format!(
            "download:{SENTINEL}%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s"
        ));

    if opts.limit > 0 {
        cmd.arg("--limit-rate").arg(opts.limit.to_string());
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
    if opts.overwrite {
        cmd.arg("--force-overwrites");
    }
    let cookies = opts
        .cookie
        .as_deref()
        .filter(|c| !c.is_empty())
        .and_then(|c| CookieFile::new(url, c));
    if let Some(c) = &cookies {
        cmd.arg("--cookies").arg(&c.0);
    }

    if let Some(ref ff) = ffmpeg {
        cmd.arg("--ffmpeg-location").arg(ff);
    }
    // Last, after `--`, so a hostile "URL" can't be read as an option.
    cmd.arg("--").arg(url);

    tracing::info!(
        "yt-dlp start: quality={quality} dir={dir:?} stem={stem} ffmpeg={ffmpeg:?} program={program:?}"
    );
    if ffmpeg.is_none() {
        tracing::warn!("ffmpeg not found — audio conversion/merging will fail");
    }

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
        let msg = stderr_text
            .lines()
            .rev()
            .find(|l| l.to_lowercase().contains("error"))
            .map(|l| l.trim().to_string())
            .unwrap_or_else(|| format!("yt-dlp exited with status {status}"));
        tracing::error!("yt-dlp failed: {msg}");
        (RunOutcome::Failed(msg), None)
    }
}
