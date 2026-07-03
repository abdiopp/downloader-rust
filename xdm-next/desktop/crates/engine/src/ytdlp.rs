//! Downloading via the bundled `yt-dlp` for streaming sites (YouTube, etc.).
//!
//! `yt-dlp` handles the hard parts generic sniffing can't: signature/n-param
//! deciphering, adaptive-format selection, and muxing separate audio+video
//! back together with `ffmpeg`. We spawn it as a child process, download
//! fragments in parallel (IDM-style), and parse machine-readable progress.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::download::{RunOutcome, CTRL_CANCEL, CTRL_PAUSE};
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

/// Run a yt-dlp download into the directory of `out_path`, returning the run
/// outcome and the **actual** file yt-dlp produced (its extension/name may
/// differ from `out_path` — e.g. audio remuxed to mp3).
///
/// * `quality` — one of `best`, `2160`, `1440`, `1080`, `720`, `480`, `360`,
///   `mp3`, `m4a`.
/// * `concurrency` — parallel fragment connections (IDM-style acceleration).
pub async fn run<F>(
    url: &str,
    out_path: &Path,
    quality: &str,
    concurrency: usize,
    control: Arc<AtomicU8>,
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
    let stem = out_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "download".into());
    tokio::fs::create_dir_all(&dir).await.ok();

    let ffmpeg = tools::ffmpeg_dir();

    let mut cmd = Command::new(&program);
    cmd.args(format_args(quality));
    cmd.arg("-P")
        .arg(&dir)
        .arg("-o")
        .arg(format!("{stem}.%(ext)s"))
        .arg("--no-playlist")
        .arg("--no-mtime")
        .arg("--continue")
        .arg("--concurrent-fragments")
        .arg(concurrency.max(1).to_string())
        .arg("--newline")
        .arg("--no-color")
        .arg("--progress-template")
        .arg(format!(
            "download:{SENTINEL}%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s"
        ))
        .arg(url);

    if let Some(ref ff) = ffmpeg {
        cmd.arg("--ffmpeg-location").arg(ff);
    }

    tracing::info!(
        "yt-dlp start: quality={quality} dir={dir:?} stem={stem} ffmpeg={ffmpeg:?} program={program:?}"
    );
    if ffmpeg.is_none() {
        tracing::warn!("ffmpeg not found — audio conversion/merging will fail");
    }

    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());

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
    let mut stopped: Option<u8> = None;
    loop {
        match control.load(Ordering::Relaxed) {
            CTRL_PAUSE => {
                let _ = child.start_kill();
                stopped = Some(CTRL_PAUSE);
                break;
            }
            CTRL_CANCEL => {
                let _ = child.start_kill();
                stopped = Some(CTRL_CANCEL);
                break;
            }
            _ => {}
        }

        let next = tokio::time::timeout(
            std::time::Duration::from_millis(400),
            out_lines.next_line(),
        )
        .await;

        match next {
            Ok(Ok(Some(line))) => {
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
            Ok(Ok(None)) => break,
            Ok(Err(_)) => break,
            Err(_) => continue,
        }
    }

    if let Some(sig) = stopped {
        let _ = child.wait().await;
        return (
            if sig == CTRL_CANCEL { RunOutcome::Cancelled } else { RunOutcome::Paused },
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
