//! The low-level segmented HTTP transfer driver.
//!
//! A download is split into byte-range segments, each fetched over its own
//! connection and written straight to its region of a preallocated file.
//!
//! * A connection that runs out of work takes over half of the largest
//!   remaining segment, so all connections stay busy until the end.
//! * Dropped and stalled connections are replaced, with back-off.
//! * Servers that cap connections get as many as they accept.
//! * `done` only ever counts bytes handed to the OS, so resume state can't
//!   claim data that never reached the file.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use reqwest::header::{self, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Response, StatusCode};

use crate::limit::{Control, Limiter, Signal};
use crate::models::{Segment, Settings};
use crate::util;

/// Never split off a piece smaller than this.
const MIN_SPLIT: u64 = 512 * 1024;
/// Bytes buffered per connection before a disk write.
const WRITE_BUFFER: usize = 256 * 1024;
/// A connection that delivered this much made real progress.
const PROGRESS: u64 = 64 * 1024;

// ---- progress -----------------------------------------------------------

#[derive(Debug)]
struct Slot {
    start: u64,
    /// Inclusive; shrinks when another connection takes over the tail.
    end: AtomicU64,
    done: AtomicU64,
    busy: AtomicBool,
}

impl Slot {
    fn new(start: u64, end: u64, done: u64) -> Arc<Self> {
        Arc::new(Slot {
            start,
            end: AtomicU64::new(end),
            done: AtomicU64::new(done),
            busy: AtomicBool::new(false),
        })
    }
    fn end(&self) -> u64 {
        self.end.load(Ordering::Acquire)
    }
    fn size(&self) -> u64 {
        (self.end() - self.start).saturating_add(1)
    }
    fn done(&self) -> u64 {
        self.done.load(Ordering::Acquire).min(self.size())
    }
    fn remaining(&self) -> u64 {
        self.size() - self.done()
    }
}

/// Live view of one transfer, shared with the manager.
#[derive(Debug, Default)]
pub struct Progress {
    slots: Mutex<Vec<Arc<Slot>>>,
    /// Bytes received this session, including ones not yet written.
    pub received: AtomicU64,
    /// Open connections.
    pub active: AtomicUsize,
    pub note: Mutex<Option<String>>,
}

impl Progress {
    /// Lay out a fresh or resumed transfer. `total == None` is a plain stream.
    pub fn plan(&self, total: Option<u64>, n: usize, existing: &[Segment]) {
        let mut slots = self.slots.lock().unwrap();
        *slots = match total {
            None => vec![Slot::new(0, u64::MAX, 0)],
            Some(_) if !existing.is_empty() => existing
                .iter()
                .map(|s| Slot::new(s.start, s.end, s.downloaded))
                .collect(),
            Some(0) => Vec::new(),
            Some(total) => {
                let n = (n.max(1) as u64).min(total.div_ceil(MIN_SPLIT / 4)).max(1);
                (0..n)
                    .map(|i| Slot::new(total * i / n, total * (i + 1) / n - 1, 0))
                    .collect()
            }
        };
    }

    pub fn set_note(&self, note: Option<String>) {
        *self.note.lock().unwrap() = note;
    }

    pub fn done(&self) -> u64 {
        self.slots.lock().unwrap().iter().map(|s| s.done()).sum()
    }

    fn complete(&self) -> bool {
        self.slots.lock().unwrap().iter().all(|s| s.remaining() == 0)
    }

    /// Resume state: the byte ranges, with finished neighbours merged.
    /// Empty for plain streams, which can't be resumed.
    pub fn segments(&self) -> Vec<Segment> {
        let mut out: Vec<Segment> = Vec::new();
        for s in self.slots.lock().unwrap().iter() {
            if s.end() == u64::MAX {
                return Vec::new();
            }
            let seg = Segment { start: s.start, end: s.end(), downloaded: s.done() };
            match out.last_mut() {
                Some(p) if p.is_complete() && seg.is_complete() => {
                    p.end = seg.end;
                    p.downloaded = p.size();
                }
                _ => out.push(seg),
            }
        }
        out
    }

    /// Claim unfinished work, splitting the largest busy segment if all of
    /// them are taken.
    fn claim(&self) -> Option<Arc<Slot>> {
        let mut slots = self.slots.lock().unwrap();
        if let Some(s) = slots
            .iter()
            .find(|s| !s.busy.load(Ordering::Acquire) && s.remaining() > 0)
        {
            s.busy.store(true, Ordering::Release);
            return Some(s.clone());
        }
        let (i, big) = slots
            .iter()
            .enumerate()
            .max_by_key(|(_, s)| s.remaining())?;
        if big.remaining() < 2 * MIN_SPLIT {
            return None;
        }
        let end = big.end();
        let mid = end - big.remaining() / 2 + 1;
        // The owner may still be a write buffer past `done`, but that is far
        // short of `mid`, and it re-reads `end` for every chunk.
        big.end.store(mid - 1, Ordering::Release);
        let new = Slot::new(mid, end, 0);
        new.busy.store(true, Ordering::Release);
        slots.insert(i + 1, new.clone());
        Some(new)
    }
}

// ---- client & probing ---------------------------------------------------

/// Build a reqwest client tuned for downloads.
///
/// Crucially, `http1_only()` forces each segment onto its **own TCP
/// connection**. Over HTTP/2 all segments would multiplex onto a single
/// connection whose flow-control window caps throughput — the classic reason
/// an "8-connection" download is no faster than one.
pub fn build_client(settings: &Settings) -> Result<reqwest::Client, String> {
    let mut b = reqwest::Client::builder()
        .user_agent(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
             (KHTML, like Gecko) Chrome/124.0 Safari/537.36 XDM/1.0",
        )
        .http1_only()
        .tcp_nodelay(true)
        .tcp_keepalive(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(20))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(32);
    let proxy = settings.proxy.trim();
    if !proxy.is_empty() {
        b = b.proxy(reqwest::Proxy::all(proxy).map_err(|e| format!("Invalid proxy: {e}"))?);
    }
    b.build().map_err(|e| e.to_string())
}

/// Headers the engine must control itself. Passing on the browser's copies
/// would fetch the wrong bytes (`Range`), a compressed body, or a 304.
const OWN_HEADERS: &[&str] = &[
    "range", "if-range", "if-match", "if-none-match", "if-modified-since",
    "if-unmodified-since", "accept-encoding", "host", "connection", "content-length",
    "transfer-encoding", "te", "upgrade", "keep-alive", "proxy-connection",
    "proxy-authorization", "cookie",
];

/// Convert captured browser headers into request headers.
pub fn to_header_map(
    headers: &HashMap<String, String>,
    cookie: Option<&str>,
    referrer: Option<&str>,
) -> HeaderMap {
    let mut map = HeaderMap::new();
    map.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("identity"));
    if let Some(v) = referrer.and_then(|r| HeaderValue::from_str(r).ok()) {
        map.insert(header::REFERER, v);
    }
    for (k, v) in headers {
        let lower = k.to_ascii_lowercase();
        // "__" marks internal hints such as `__content_type`.
        if lower.starts_with("__") || OWN_HEADERS.contains(&lower.as_str()) {
            continue;
        }
        if let (Ok(name), Ok(val)) =
            (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v))
        {
            map.insert(name, val);
        }
    }
    let captured = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("cookie"))
        .map(|(_, v)| v.as_str());
    if let Some(v) = cookie
        .filter(|c| !c.is_empty())
        .or(captured)
        .and_then(|c| HeaderValue::from_str(c).ok())
    {
        map.insert(header::COOKIE, v);
    }
    map
}

/// What a server says about a URL before downloading.
#[derive(Debug, Clone, Default)]
pub struct Probe {
    /// `None` when the server doesn't say.
    pub size: Option<u64>,
    /// Supports ranges (parallel connections and resume).
    pub resumable: bool,
    pub filename: Option<String>,
    pub content_type: Option<String>,
    pub validator: Option<String>,
    /// Whole-file checksum from the response headers, as `algo:hex`.
    pub hash: Option<String>,
    pub modified: Option<SystemTime>,
}

/// A failed request, and whether trying again could help.
#[derive(Debug, Clone)]
pub struct Failure {
    pub message: String,
    pub retry: bool,
    pub wait: Option<Duration>,
    /// The server answered, but turned this particular request away.
    pub refused: bool,
}

impl Failure {
    fn net(e: reqwest::Error) -> Self {
        // The outermost message is just "error sending request"; the useful
        // part ("connection refused", "certificate expired") is the cause.
        let mut cause: &dyn std::error::Error = &e;
        while let Some(c) = cause.source() {
            cause = c;
        }
        let root = cause.to_string();
        let message = if e.is_connect() {
            format!("Couldn't connect: {root}")
        } else if e.is_timeout() {
            "Connection timed out".into()
        } else {
            format!("Connection lost: {root}")
        };
        Failure { message, retry: !e.is_builder(), wait: None, refused: false }
    }

    fn stalled() -> Self {
        Failure { message: "Server stopped responding".into(), retry: true, wait: None, refused: false }
    }

    fn status(status: StatusCode, headers: &HeaderMap) -> Self {
        let code = status.as_u16();
        let hint = match code {
            401 => " – login required",
            403 => " – access denied, or the link has expired",
            404 | 410 => " – file not found",
            429 => " – too many requests",
            503 => " – server busy",
            _ => "",
        };
        Failure {
            message: format!("HTTP {code}{hint}"),
            retry: status.is_server_error() || matches!(code, 408 | 425 | 429),
            wait: retry_after(headers),
            refused: status.is_client_error() || code == 503,
        }
    }
}

fn retry_after(h: &HeaderMap) -> Option<Duration> {
    let v = h.get(header::RETRY_AFTER)?.to_str().ok()?.trim();
    let d = match v.parse::<u64>() {
        Ok(s) => Duration::from_secs(s),
        Err(_) => httpdate::parse_http_date(v)
            .ok()?
            .duration_since(SystemTime::now())
            .unwrap_or_default(),
    };
    Some(d.min(Duration::from_secs(300)))
}

fn text(h: &HeaderMap, name: impl header::AsHeaderName) -> Option<String> {
    // Lossy, because servers do send raw UTF-8 filenames.
    h.get(name).map(|v| String::from_utf8_lossy(v.as_bytes()).trim().to_string())
}

fn validator(h: &HeaderMap) -> Option<String> {
    text(h, header::ETAG)
        .filter(|e| e.starts_with('"'))
        .or_else(|| text(h, header::LAST_MODIFIED))
}

/// `bytes 0-99/1234` → `(0, Some(1234))`
fn content_range(h: &HeaderMap) -> Option<(u64, Option<u64>)> {
    let v = text(h, header::CONTENT_RANGE)?;
    let (range, total) = v.strip_prefix("bytes")?.trim().split_once('/')?;
    let start = range.split('-').next()?.trim().parse().ok()?;
    Some((start, total.trim().parse().ok()))
}

/// Checksums that describe the whole file. `Content-MD5` is deliberately not
/// used: on a partial response it covers only that part.
fn header_hash(h: &HeaderMap) -> Option<String> {
    if h.contains_key(header::CONTENT_ENCODING)
        || text(h, "x-goog-stored-content-encoding").is_some_and(|e| e != "identity")
    {
        return None;
    }
    let find = |name: &str, key: &str| {
        h.get_all(name)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .filter_map(|p| p.trim().split_once('='))
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim_matches(':').to_string())
    };
    find("repr-digest", "sha-256")
        .or_else(|| find("digest", "sha-256"))
        .and_then(|v| crate::hash::from_base64("sha256", &v))
        .or_else(|| find("x-goog-hash", "md5").and_then(|v| crate::hash::from_base64("md5", &v)))
}

/// Learn a URL's size, range support, name and validators.
///
/// Uses a one-byte ranged GET, which works on servers that reject HEAD.
pub async fn probe(
    client: &reqwest::Client,
    url: &str,
    headers: &HeaderMap,
    timeout: Duration,
) -> Result<Probe, Failure> {
    let get = |ranged: bool| {
        let mut r = client.get(url).headers(headers.clone());
        if ranged {
            r = r.header(header::RANGE, "bytes=0-0");
        }
        async move {
            match tokio::time::timeout(timeout, r.send()).await {
                Ok(r) => r.map_err(Failure::net),
                Err(_) => Err(Failure::stalled()),
            }
        }
    };
    let mut resp = get(true).await?;
    // An empty file has no byte 0; some servers also reject ranges outright.
    if matches!(resp.status().as_u16(), 416 | 400 | 405 | 501) {
        resp = get(false).await?;
    }
    if !resp.status().is_success() {
        return Err(Failure::status(resp.status(), resp.headers()));
    }
    let h = resp.headers();
    let partial = resp.status() == StatusCode::PARTIAL_CONTENT;
    let size = if partial {
        content_range(h).and_then(|r| r.1)
    } else {
        text(h, header::CONTENT_LENGTH).and_then(|s| s.parse().ok())
    };
    Ok(Probe {
        size,
        resumable: partial && size.is_some_and(|s| s > 0),
        filename: text(h, header::CONTENT_DISPOSITION)
            .and_then(|v| util::filename_from_disposition(&v)),
        content_type: text(h, header::CONTENT_TYPE),
        validator: validator(h),
        hash: header_hash(h),
        modified: text(h, header::LAST_MODIFIED)
            .and_then(|v| httpdate::parse_http_date(&v).ok()),
    })
}

// ---- transfer -----------------------------------------------------------

/// Result of running a download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOutcome {
    Completed,
    Paused,
    Cancelled,
    Failed(String),
    /// The file on the server is no longer the one we started.
    Changed,
    /// The server doesn't really honour ranges; use a single stream.
    NoRanges,
}

impl From<Signal> for RunOutcome {
    fn from(s: Signal) -> Self {
        if s == Signal::Cancel {
            RunOutcome::Cancelled
        } else {
            RunOutcome::Paused
        }
    }
}

/// Everything one transfer needs.
pub struct Job {
    pub client: reqwest::Client,
    pub url: String,
    pub headers: HeaderMap,
    pub part_path: PathBuf,
    /// Total size for ranged transfers; `None` streams from the start.
    pub total: Option<u64>,
    pub validator: Option<String>,
    pub connections: usize,
    pub max_retries: u32,
    pub retry_delay: Duration,
    pub stall: Duration,
    pub progress: Arc<Progress>,
    pub control: Arc<Control>,
    /// Shared by all downloads.
    pub limiter: Arc<Limiter>,
    /// This download's own limit.
    pub own_limiter: Arc<Limiter>,
}

enum Stop {
    Signal(Signal),
    Fail(Failure),
    Disk(String),
    Changed,
    NoRanges,
}

impl From<Failure> for Stop {
    fn from(f: Failure) -> Self {
        Stop::Fail(f)
    }
}

/// Exponential back-off, capped at a minute.
pub fn backoff(base: Duration, failures: u32) -> Duration {
    base.saturating_mul(1 << failures.saturating_sub(1).min(6))
        .min(Duration::from_secs(60))
}

#[cfg(unix)]
fn write_at(f: &File, buf: &[u8], at: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(f, buf, at)
}

#[cfg(windows)]
fn write_at(f: &File, mut buf: &[u8], mut at: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        let n = std::os::windows::fs::FileExt::seek_write(f, buf, at)?;
        if n == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
        at += n as u64;
    }
    Ok(())
}

pub(crate) fn open_part(path: &Path) -> std::io::Result<File> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    File::options().create(true).truncate(false).write(true).open(path)
}

/// Buffers one connection's data and records it as done only once written.
pub(crate) struct Sink<'a> {
    file: Arc<File>,
    progress: &'a Progress,
    slot: Arc<Slot>,
    buf: Vec<u8>,
    last: Instant,
}

impl<'a> Sink<'a> {
    /// A sink for a single-connection transfer starting at `offset`.
    pub(crate) fn single(file: Arc<File>, progress: &'a Progress, offset: u64) -> Self {
        let slot = progress.slots.lock().unwrap()[0].clone();
        slot.done.store(offset, Ordering::Release);
        Sink { file, progress, slot, buf: Vec::new(), last: Instant::now() }
    }

    /// Accept data, dropping anything past the segment's end. Returns true
    /// once the segment is complete.
    pub(crate) async fn push(&mut self, data: &[u8]) -> Result<bool, String> {
        let room = self.slot.remaining().saturating_sub(self.buf.len() as u64);
        let take = (data.len() as u64).min(room) as usize;
        self.buf.extend_from_slice(&data[..take]);
        self.progress.received.fetch_add(take as u64, Ordering::Relaxed);
        let full = take as u64 == room;
        if full || self.buf.len() >= WRITE_BUFFER || self.last.elapsed().as_millis() > 500 {
            self.flush().await?;
        }
        Ok(full)
    }

    pub(crate) async fn flush(&mut self) -> Result<(), String> {
        self.last = Instant::now();
        if self.buf.is_empty() {
            return Ok(());
        }
        let buf = std::mem::take(&mut self.buf);
        let (file, at) = (self.file.clone(), self.slot.start + self.slot.done.load(Ordering::Acquire));
        let (mut buf, res) = tokio::task::spawn_blocking(move || {
            let r = write_at(&file, &buf, at);
            (buf, r)
        })
        .await
        .map_err(|e| e.to_string())?;
        res.map_err(|e| format!("Couldn't write to disk: {e}"))?;
        self.slot.done.fetch_add(buf.len() as u64, Ordering::Release);
        buf.clear();
        self.buf = buf;
        Ok(())
    }
}

/// Send a request, giving up on a stall or a control signal.
async fn send(job: &Job, req: reqwest::RequestBuilder) -> Result<Response, Stop> {
    tokio::select! {
        s = job.control.stopped() => Err(Stop::Signal(s)),
        r = tokio::time::timeout(job.stall, req.send()) => match r {
            Ok(r) => Ok(r.map_err(Failure::net)?),
            Err(_) => Err(Failure::stalled().into()),
        }
    }
}

/// Copy a response body into `sink` until it ends or the segment is full.
async fn pump(job: &Job, resp: &mut Response, sink: &mut Sink<'_>) -> Result<(), Stop> {
    let res = loop {
        let chunk = tokio::select! {
            s = job.control.stopped() => break Err(Stop::Signal(s)),
            r = tokio::time::timeout(job.stall, resp.chunk()) => match r {
                Err(_) => break Err(Failure::stalled().into()),
                Ok(Err(e)) => break Err(Failure::net(e).into()),
                Ok(Ok(None)) => break Ok(()),
                Ok(Ok(Some(c))) => c,
            }
        };
        if sink.push(&chunk).await.map_err(Stop::Disk)? {
            break Ok(());
        }
        let wait = job.limiter.take(chunk.len()).max(job.own_limiter.take(chunk.len()));
        if !wait.is_zero() {
            if let Some(s) = job.control.sleep(wait).await {
                break Err(Stop::Signal(s));
            }
        }
    };
    // Keep what arrived, even on failure: it's valid data.
    sink.flush().await.map_err(Stop::Disk)?;
    res
}

/// Fetch the rest of one segment.
async fn fetch_segment(job: &Job, file: Arc<File>, slot: &Arc<Slot>) -> Result<(), Stop> {
    if slot.remaining() == 0 {
        return Ok(());
    }
    let pos = slot.start + slot.done();
    let mut req = job
        .client
        .get(&job.url)
        .headers(job.headers.clone())
        .header(header::RANGE, format!("bytes={pos}-{}", slot.end()));
    if let Some(v) = &job.validator {
        req = req.header(header::IF_RANGE, v);
    }
    let mut resp = send(job, req).await?;
    let h = resp.headers();
    let changed = matches!((&job.validator, validator(h)), (Some(a), Some(b)) if *a != b);
    match resp.status().as_u16() {
        206 => match content_range(h) {
            Some((start, total)) if start == pos => {
                if changed || (total.is_some() && total != job.total) {
                    return Err(Stop::Changed);
                }
            }
            _ => return Err(Stop::NoRanges),
        },
        // Writing a full body at an offset would corrupt the file.
        200 if changed => return Err(Stop::Changed),
        200 => return Err(Stop::NoRanges),
        416 => return Err(Stop::Changed),
        _ => return Err(Failure::status(resp.status(), h).into()),
    }
    let mut sink = Sink {
        file,
        progress: &job.progress,
        slot: slot.clone(),
        buf: Vec::with_capacity(WRITE_BUFFER),
        last: Instant::now(),
    };
    pump(job, &mut resp, &mut sink).await?;
    if slot.remaining() > 0 {
        return Err(Failure {
            message: "Connection closed early".into(),
            retry: true,
            wait: None,
            refused: false,
        }
        .into());
    }
    Ok(())
}

/// Run a transfer until it completes, fails for good, or is told to stop.
pub async fn run(job: Arc<Job>) -> RunOutcome {
    let (path, total) = (job.part_path.clone(), job.total);
    let file = tokio::task::spawn_blocking(move || {
        let f = open_part(&path)?;
        if let Some(t) = total {
            f.set_len(t)?;
        }
        Ok::<_, std::io::Error>(Arc::new(f))
    })
    .await;
    let file = match file {
        Ok(Ok(f)) => f,
        Ok(Err(e)) => return RunOutcome::Failed(format!("Couldn't create the file: {e}")),
        Err(e) => return RunOutcome::Failed(e.to_string()),
    };
    let out = match job.total {
        Some(_) => run_ranged(&job, file.clone()).await,
        None => run_stream(&job, file.clone()).await,
    };
    // Aborted connections may have a disk write in flight. Wait it out so it
    // can't land in the file after a restart has begun rewriting it.
    while Arc::strong_count(&file) > 1 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    job.progress.active.store(0, Ordering::Relaxed);
    job.progress.set_note(None);
    out
}

async fn run_ranged(job: &Arc<Job>, file: Arc<File>) -> RunOutcome {
    let progress = &job.progress;
    // (slot, round it was started in, bytes it added, result)
    let mut set: tokio::task::JoinSet<(Arc<Slot>, u32, u64, Result<(), Stop>)> = Default::default();
    let spawn = |set: &mut tokio::task::JoinSet<_>, slot: Arc<Slot>, round: u32, delay: Duration| {
        let (job, file) = (job.clone(), file.clone());
        set.spawn(async move {
            if !delay.is_zero() {
                if let Some(s) = job.control.sleep(delay).await {
                    return (slot, round, 0, Err(Stop::Signal(s)));
                }
            }
            let before = slot.done();
            job.progress.active.fetch_add(1, Ordering::Relaxed);
            let r = fetch_segment(&job, file, &slot).await;
            job.progress.active.fetch_sub(1, Ordering::Relaxed);
            let got = slot.done().saturating_sub(before);
            (slot, round, got, r)
        });
    };

    let mut target = job.connections.max(1);
    let mut failures = 0u32;
    loop {
        if let s @ (Signal::Pause | Signal::Cancel) = job.control.get() {
            // Let every connection write out what it has buffered.
            while set.join_next().await.is_some() {}
            return s.into();
        }
        while set.len() < target {
            match progress.claim() {
                Some(slot) => spawn(&mut set, slot, failures, Duration::ZERO),
                None => break,
            }
        }
        let Some(joined) = set.join_next().await else {
            return if progress.complete() {
                RunOutcome::Completed
            } else {
                RunOutcome::Failed("Download is incomplete".into())
            };
        };
        let (slot, round, got, res) = match joined {
            Ok(v) => v,
            Err(e) => return RunOutcome::Failed(e.to_string()),
        };
        let fail = match res {
            Ok(()) => {
                slot.busy.store(false, Ordering::Release);
                failures = 0;
                progress.set_note(None);
                continue;
            }
            Err(Stop::Signal(_)) => continue,
            Err(Stop::Disk(e)) => return RunOutcome::Failed(e),
            Err(Stop::Changed) => return RunOutcome::Changed,
            Err(Stop::NoRanges) => return RunOutcome::NoRanges,
            Err(Stop::Fail(f)) => f,
        };
        // A refusal while other connections work means the server caps them:
        // carry on with the ones it accepts.
        if fail.refused && got == 0 && progress.active.load(Ordering::Relaxed) > 0 {
            target = set.len().max(1);
            slot.busy.store(false, Ordering::Release);
            continue;
        }
        if !fail.retry {
            return RunOutcome::Failed(fail.message);
        }
        if got >= PROGRESS {
            failures = 1;
        } else if round == failures {
            // Count one failure per round, not one per connection, or a
            // single network blip would use up every retry at once.
            failures += 1;
        }
        if failures > job.max_retries {
            return RunOutcome::Failed(fail.message);
        }
        let wait = fail.wait.unwrap_or_else(|| backoff(job.retry_delay, failures));
        if set.is_empty() {
            progress.set_note(Some(retry_note(&fail.message, wait, failures, job.max_retries)));
        }
        spawn(&mut set, slot, failures, wait);
    }
}

pub fn retry_note(msg: &str, wait: Duration, n: u32, max: u32) -> String {
    format!("{msg}. Retrying in {} s ({n}/{max})", wait.as_secs_f64().ceil() as u64)
}

/// Single connection from the first byte; a failure starts over.
async fn run_stream(job: &Arc<Job>, file: Arc<File>) -> RunOutcome {
    let mut failures = 0;
    loop {
        job.progress.active.store(1, Ordering::Relaxed);
        let res = async {
            let req = job.client.get(&job.url).headers(job.headers.clone());
            let mut resp = send(job, req).await?;
            if !resp.status().is_success() {
                return Err(Stop::Fail(Failure::status(resp.status(), resp.headers())));
            }
            file.set_len(0).map_err(|e| Stop::Disk(e.to_string()))?;
            job.progress.set_note(None);
            let mut sink = Sink::single(file.clone(), &job.progress, 0);
            // A body shorter than Content-Length surfaces as an error here.
            pump(job, &mut resp, &mut sink).await
        }
        .await;
        job.progress.active.store(0, Ordering::Relaxed);
        let fail = match res {
            Ok(()) => return RunOutcome::Completed,
            Err(Stop::Signal(s)) => return s.into(),
            Err(Stop::Disk(e)) => return RunOutcome::Failed(e),
            Err(Stop::Changed) => return RunOutcome::Changed,
            Err(Stop::NoRanges) => return RunOutcome::NoRanges,
            Err(Stop::Fail(f)) => f,
        };
        failures += 1;
        if !fail.retry || failures > job.max_retries {
            return RunOutcome::Failed(fail.message);
        }
        let wait = fail.wait.unwrap_or_else(|| backoff(job.retry_delay, failures));
        job.progress
            .set_note(Some(retry_note(&fail.message, wait, failures, job.max_retries)));
        if let Some(s) = job.control.sleep(wait).await {
            return s.into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planned(total: u64, n: usize, existing: &[Segment]) -> Progress {
        let p = Progress::default();
        p.plan(Some(total), n, existing);
        p
    }

    #[test]
    fn plan_covers_every_byte_once() {
        for total in [1, 7, 1_000_000, 10_000_019] {
            let segs = planned(total, 8, &[]).segments();
            assert_eq!(segs[0].start, 0);
            assert_eq!(segs.last().unwrap().end, total - 1);
            assert!(segs.windows(2).all(|w| w[0].end + 1 == w[1].start));
        }
        assert_eq!(planned(10_000_019, 8, &[]).segments().len(), 8);
    }

    #[test]
    fn idle_connection_splits_largest_segment() {
        let p = planned(8_000_000, 1, &[]);
        assert_eq!(p.claim().unwrap().start, 0);
        let b = p.claim().unwrap();
        assert_eq!((b.start, b.end()), (4_000_000, 7_999_999));
        let segs = p.segments();
        assert_eq!(segs.iter().map(|s| s.size()).sum::<u64>(), 8_000_000);
    }

    #[test]
    fn small_remainders_are_not_split() {
        let p = planned(600_000, 1, &[]);
        assert!(p.claim().is_some());
        assert!(p.claim().is_none());
    }

    #[test]
    fn finished_neighbours_merge_and_resume_keeps_progress() {
        let seg = |start, end, downloaded| Segment { start, end, downloaded };
        let p = planned(400, 4, &[seg(0, 99, 100), seg(100, 199, 100), seg(200, 399, 50)]);
        assert_eq!(p.done(), 250);
        let s = p.segments();
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].end, s[0].downloaded), (199, 200));
    }

    #[test]
    fn whole_file_hashes_come_from_headers() {
        let mut h = HeaderMap::new();
        h.append("x-goog-hash", HeaderValue::from_static("crc32c=AAAAAA=="));
        h.append("x-goog-hash", HeaderValue::from_static("md5=kAFQmDzST7DWlj99KOF/cg=="));
        assert_eq!(header_hash(&h).as_deref(), Some("md5:900150983cd24fb0d6963f7d28e17f72"));
        h.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        assert_eq!(header_hash(&h), None);
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let b = Duration::from_secs(3);
        assert_eq!(backoff(b, 1).as_secs(), 3);
        assert_eq!(backoff(b, 3).as_secs(), 12);
        assert_eq!(backoff(b, 40).as_secs(), 60);
    }
}
