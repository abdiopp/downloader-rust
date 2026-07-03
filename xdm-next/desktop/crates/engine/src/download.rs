//! The low-level segmented download driver.
//!
//! A download is split into N byte-range segments, each fetched by its own
//! HTTP connection and written directly to its region of a preallocated file.
//! Control (pause / cancel) is signalled through a shared atomic; per-segment
//! progress is exposed through shared atomics so the manager can report speed
//! and persist resume state without locking the transfer path.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;

use futures_util::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, RANGE};
use tokio::fs::OpenOptions;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

/// Control signal values shared with running tasks.
pub const CTRL_RUN: u8 = 0;
pub const CTRL_PAUSE: u8 = 1;
pub const CTRL_CANCEL: u8 = 2;

/// One segment's byte range plus a live counter of bytes written.
#[derive(Debug)]
pub struct SegmentSlot {
    pub start: u64,
    /// Inclusive end offset. For streaming downloads this is `u64::MAX`.
    pub end: u64,
    pub done: AtomicU64,
}

impl SegmentSlot {
    pub fn new(start: u64, end: u64, done: u64) -> Arc<Self> {
        Arc::new(SegmentSlot {
            start,
            end,
            done: AtomicU64::new(done),
        })
    }
}

/// Shared, lock-free progress view for a single download.
#[derive(Debug)]
pub struct DownloadProgress {
    pub slots: Vec<Arc<SegmentSlot>>,
    /// True when the size was unknown / the server did not honour ranges.
    pub streaming: bool,
}

impl DownloadProgress {
    pub fn total_done(&self) -> u64 {
        self.slots
            .iter()
            .map(|s| s.done.load(Ordering::Relaxed))
            .sum()
    }
}

/// Result of running (or attempting to run) a download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOutcome {
    Completed,
    Paused,
    Cancelled,
    Failed(String),
}

/// The outcome of a single segment task.
#[derive(Debug)]
enum SegOutcome {
    Done,
    Paused,
    Cancelled,
    Failed(String),
}

fn control_of(control: &AtomicU8) -> u8 {
    control.load(Ordering::Relaxed)
}

/// Build a reqwest client tuned for downloads.
///
/// Crucially, `http1_only()` forces each segment onto its **own TCP
/// connection**. Over HTTP/2 all segments would multiplex onto a single
/// connection whose flow-control window caps throughput — the classic reason
/// an "8-connection" download is no faster than one. HTTP/1.1 gives real
/// parallel sockets, which is what a download accelerator needs.
pub fn build_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
             (KHTML, like Gecko) Chrome/124.0 Safari/537.36 XDM/1.0",
        )
        .http1_only()
        .tcp_nodelay(true)
        .tcp_keepalive(std::time::Duration::from_secs(30))
        .pool_idle_timeout(std::time::Duration::from_secs(90))
        .pool_max_idle_per_host(32)
        .build()
        .unwrap_or_default()
}

/// Convert a captured `name -> value` header map into a reqwest `HeaderMap`.
pub fn to_header_map(headers: &HashMap<String, String>, cookie: Option<&str>) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (k, v) in headers {
        if let (Ok(name), Ok(val)) =
            (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v))
        {
            map.insert(name, val);
        }
    }
    if let Some(c) = cookie {
        if let Ok(val) = HeaderValue::from_str(c) {
            map.insert(reqwest::header::COOKIE, val);
        }
    }
    map
}

/// Result of probing a URL before downloading.
#[derive(Debug, Clone)]
pub struct ProbeResult {
    pub size: u64,
    pub resumable: bool,
    pub filename: Option<String>,
    pub content_type: Option<String>,
}

/// Probe a URL to learn its size, range support and suggested filename.
pub async fn probe(
    client: &reqwest::Client,
    url: &str,
    headers: &HeaderMap,
) -> Result<ProbeResult, String> {
    // A ranged GET of a single byte reveals both Accept-Ranges and total size
    // via Content-Range, and works on servers that reject HEAD.
    let resp = client
        .get(url)
        .headers(headers.clone())
        .header(RANGE, "bytes=0-0")
        .send()
        .await
        .map_err(|e| e.to_string())?;

    let status = resp.status();
    let hdrs = resp.headers().clone();

    let content_type = hdrs
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let filename = hdrs
        .get(reqwest::header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .and_then(crate::util::filename_from_disposition);

    // Partial content => ranges supported; parse total from Content-Range.
    if status.as_u16() == 206 {
        let size = hdrs
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.rsplit('/').next().map(|t| t.trim().to_string()))
            .and_then(|t| t.parse::<u64>().ok())
            .unwrap_or(0);
        return Ok(ProbeResult {
            size,
            resumable: size > 0,
            filename,
            content_type,
        });
    }

    // Ranges ignored: read Content-Length if present, treat as non-resumable.
    let size = hdrs
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);

    Ok(ProbeResult {
        size,
        resumable: false,
        filename,
        content_type,
    })
}

/// Preallocate `path` to `size` bytes without truncating existing data.
async fn ensure_file(path: &Path, size: u64) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| e.to_string())?;
    }
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .open(path)
        .await
        .map_err(|e| e.to_string())?;
    if size > 0 {
        file.set_len(size).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Download one segment, resuming from its current `done` offset.
async fn download_segment(
    client: reqwest::Client,
    url: String,
    headers: HeaderMap,
    path: PathBuf,
    slot: Arc<SegmentSlot>,
    control: Arc<AtomicU8>,
    ranged: bool,
) -> SegOutcome {
    let already = slot.done.load(Ordering::Relaxed);
    let start = slot.start + already;
    if ranged && start > slot.end {
        return SegOutcome::Done;
    }

    let mut req = client.get(&url).headers(headers.clone());
    if ranged {
        req = req.header(RANGE, format!("bytes={}-{}", start, slot.end));
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => return SegOutcome::Failed(e.to_string()),
    };
    if !resp.status().is_success() {
        return SegOutcome::Failed(format!("HTTP {}", resp.status().as_u16()));
    }

    let mut file = match OpenOptions::new().write(true).open(&path).await {
        Ok(f) => f,
        Err(e) => return SegOutcome::Failed(e.to_string()),
    };
    if let Err(e) = file.seek(std::io::SeekFrom::Start(start)).await {
        return SegOutcome::Failed(e.to_string());
    }
    // Batch the many small network chunks into large disk writes, so we don't
    // pay tokio's blocking-pool round-trip per ~16 KB chunk.
    let mut writer = tokio::io::BufWriter::with_capacity(256 * 1024, file);

    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        match control_of(&control) {
            CTRL_PAUSE => {
                let _ = writer.flush().await;
                return SegOutcome::Paused;
            }
            CTRL_CANCEL => {
                let _ = writer.flush().await;
                return SegOutcome::Cancelled;
            }
            _ => {}
        }
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => return SegOutcome::Failed(e.to_string()),
        };
        if let Err(e) = writer.write_all(&chunk).await {
            return SegOutcome::Failed(e.to_string());
        }
        slot.done.fetch_add(chunk.len() as u64, Ordering::Relaxed);
    }
    if let Err(e) = writer.flush().await {
        return SegOutcome::Failed(e.to_string());
    }
    SegOutcome::Done
}

/// Run a full download to completion, pause or cancel.
///
/// `part_path` is the temporary file written during transfer.
pub async fn run(
    client: reqwest::Client,
    url: String,
    headers: HeaderMap,
    part_path: PathBuf,
    progress: Arc<DownloadProgress>,
    control: Arc<AtomicU8>,
) -> RunOutcome {
    let ranged = !progress.streaming;
    let total: u64 = if ranged {
        progress.slots.iter().map(|s| s.end - s.start + 1).sum()
    } else {
        0
    };

    if let Err(e) = ensure_file(&part_path, total).await {
        return RunOutcome::Failed(e);
    }

    // Spawn one task per segment. For streaming (unknown size) there is a
    // single slot covering the whole body, written sequentially from offset 0.
    let mut handles = Vec::with_capacity(progress.slots.len());
    for slot in &progress.slots {
        let h = tokio::spawn(download_segment(
            client.clone(),
            url.clone(),
            headers.clone(),
            part_path.clone(),
            slot.clone(),
            control.clone(),
            ranged,
        ));
        handles.push(h);
    }

    let mut any_paused = false;
    let mut any_cancelled = false;
    let mut failure: Option<String> = None;
    for h in handles {
        match h.await {
            Ok(SegOutcome::Done) => {}
            Ok(SegOutcome::Paused) => any_paused = true,
            Ok(SegOutcome::Cancelled) => any_cancelled = true,
            Ok(SegOutcome::Failed(e)) => failure = Some(e),
            Err(e) => failure = Some(e.to_string()),
        }
    }

    if any_cancelled {
        return RunOutcome::Cancelled;
    }
    if let Some(e) = failure {
        return RunOutcome::Failed(e);
    }
    if any_paused {
        return RunOutcome::Paused;
    }
    RunOutcome::Completed
}

/// Split a total byte count into `n` contiguous, roughly equal segments,
/// preserving any already-downloaded progress from a prior `Segment` list.
pub fn plan_segments(total: u64, n: usize, existing: &[crate::models::Segment]) -> Vec<Arc<SegmentSlot>> {
    // Reuse existing segmentation (with progress) when resuming.
    if !existing.is_empty() {
        return existing
            .iter()
            .map(|s| SegmentSlot::new(s.start, s.end, s.downloaded))
            .collect();
    }
    let n = n.max(1);
    if total == 0 {
        return vec![SegmentSlot::new(0, u64::MAX, 0)];
    }
    let n = (n as u64).min(total.max(1)) as usize;
    let base = total / n as u64;
    let mut slots = Vec::with_capacity(n);
    let mut start = 0u64;
    for i in 0..n {
        let end = if i == n - 1 {
            total - 1
        } else {
            start + base - 1
        };
        slots.push(SegmentSlot::new(start, end, 0));
        start = end + 1;
    }
    slots
}
