//! A deliberately badly-behaved HTTP server for exercising the engine.
#![allow(dead_code)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use xdm_engine::{DownloadItem, DownloadState, Manager, Settings};

/// How the server misbehaves. Defaults describe a well-behaved file host.
#[derive(Clone)]
pub struct Behavior {
    pub size: usize,
    /// Honour `Range` requests.
    pub ranges: bool,
    /// Honour only the 1-byte probe, then answer every range with a full 200.
    pub ranges_only_for_probe: bool,
    /// Cut the first N data responses after `cut_after` bytes.
    pub cut_first: usize,
    pub cut_after: usize,
    /// Hang (rather than close) when cutting.
    pub stall: bool,
    /// Refuse with 503 beyond this many simultaneous data connections.
    pub max_parallel: usize,
    /// Delay between 16 KB blocks.
    pub block_delay: Duration,
    pub disposition: Option<String>,
    pub extra_headers: Vec<(String, String)>,
    /// Fixed status for every request (0 = normal).
    pub status: u16,
    pub etag: Option<String>,
    pub seed: u8,
    /// Serve this instead of the generated body.
    pub body: Option<Vec<u8>>,
}

impl Default for Behavior {
    fn default() -> Self {
        Behavior {
            size: 3_000_000,
            ranges: true,
            ranges_only_for_probe: false,
            cut_first: 0,
            cut_after: 0,
            stall: false,
            max_parallel: usize::MAX,
            block_delay: Duration::ZERO,
            disposition: None,
            extra_headers: vec![],
            status: 0,
            etag: Some("\"v1\"".into()),
            seed: 0,
            body: None,
        }
    }
}

pub fn body(size: usize, seed: u8) -> Vec<u8> {
    (0..size)
        .map(|i| ((i.wrapping_mul(31) + i / 251) as u8).wrapping_add(seed))
        .collect()
}

pub struct Server {
    pub addr: SocketAddr,
    pub behavior: Arc<Mutex<Behavior>>,
    /// Lower-cased headers of every request received.
    pub requests: Arc<Mutex<Vec<HashMap<String, Vec<String>>>>>,
    pub peak: Arc<AtomicUsize>,
}

impl Server {
    pub async fn start(b: Behavior) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let behavior = Arc::new(Mutex::new(b));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let peak = Arc::new(AtomicUsize::new(0));
        let (b2, r2, p2) = (behavior.clone(), requests.clone(), peak.clone());
        tokio::spawn(async move {
            let live = Arc::new(AtomicUsize::new(0));
            let served = Arc::new(AtomicUsize::new(0));
            while let Ok((s, _)) = listener.accept().await {
                let (b, r, l, v, p) =
                    (b2.clone(), r2.clone(), live.clone(), served.clone(), p2.clone());
                tokio::spawn(async move {
                    let _ = handle(s, b, r, l, v, p).await;
                });
            }
        });
        Server { addr, behavior, requests, peak }
    }

    pub fn url(&self, name: &str) -> String {
        format!("http://{}/{name}", self.addr)
    }

    pub fn expected(&self) -> Vec<u8> {
        let b = self.behavior.lock().unwrap();
        b.body.clone().unwrap_or_else(|| body(b.size, b.seed))
    }
}

struct Live(Arc<AtomicUsize>);
impl Drop for Live {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn handle(
    mut s: TcpStream,
    behavior: Arc<Mutex<Behavior>>,
    requests: Arc<Mutex<Vec<HashMap<String, Vec<String>>>>>,
    live: Arc<AtomicUsize>,
    served: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = s.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    let mut headers: HashMap<String, Vec<String>> = HashMap::new();
    for line in text.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            headers
                .entry(k.trim().to_ascii_lowercase())
                .or_default()
                .push(v.trim().to_string());
        }
    }
    requests.lock().unwrap().push(headers.clone());

    let b = behavior.lock().unwrap().clone();
    if b.status != 0 {
        let r = format!(
            "HTTP/1.1 {} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            b.status
        );
        return s.write_all(r.as_bytes()).await;
    }
    let data = b.body.clone().unwrap_or_else(|| body(b.size, b.seed));
    let total = data.len();
    let range = headers.get("range").and_then(|v| v.first()).and_then(|v| {
        let v = v.strip_prefix("bytes=")?;
        let (a, z) = v.split_once('-')?;
        let a: usize = a.parse().ok()?;
        let last = total.checked_sub(1)?;
        let z: usize = z.parse().unwrap_or(last);
        Some((a, z.min(last)))
    });
    // A changed validator means the range must be ignored (RFC 9110 §13.1.5).
    let if_range_ok = match headers.get("if-range").and_then(|v| v.first()) {
        Some(v) => Some(v) == b.etag.as_ref(),
        None => true,
    };
    let probe = range == Some((0, 0));
    let honour =
        range.is_some() && b.ranges && if_range_ok && (!b.ranges_only_for_probe || probe);

    let _guard = if probe {
        None
    } else {
        let n = live.fetch_add(1, Ordering::SeqCst) + 1;
        let g = Live(live.clone());
        if n > b.max_parallel {
            return s
                .write_all(b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
        }
        peak.fetch_max(n, Ordering::SeqCst);
        Some(g)
    };

    let (from, to) = if honour { range.unwrap() } else { (0, total.saturating_sub(1)) };
    let slice: &[u8] = if total == 0 { &[] } else { &data[from..=to] };
    let mut head = if honour {
        format!("HTTP/1.1 206 Partial\r\nContent-Range: bytes {from}-{to}/{total}\r\n")
    } else {
        "HTTP/1.1 200 OK\r\n".to_string()
    };
    head += &format!("Content-Length: {}\r\nConnection: close\r\n", slice.len());
    if let Some(e) = &b.etag {
        head += &format!("ETag: {e}\r\n");
    }
    if let Some(d) = &b.disposition {
        head += &format!("Content-Disposition: {d}\r\n");
    }
    for (k, v) in &b.extra_headers {
        head += &format!("{k}: {v}\r\n");
    }
    head += "\r\n";
    s.write_all(head.as_bytes()).await?;

    let cut = !probe && served.fetch_add(1, Ordering::SeqCst) < b.cut_first;
    let mut sent = 0;
    for block in slice.chunks(16 * 1024) {
        if cut && sent >= b.cut_after {
            if b.stall {
                // Hang until the client gives up, as a real server would.
                let _ = tokio::time::timeout(Duration::from_secs(60), s.read(&mut tmp)).await;
            }
            return Ok(());
        }
        s.write_all(block).await?;
        sent += block.len();
        if !b.block_delay.is_zero() {
            tokio::time::sleep(b.block_delay).await;
        }
    }
    s.shutdown().await
}

/// A fresh engine in its own temp directory.
pub struct Rig {
    pub dir: PathBuf,
    pub mgr: Manager,
}

pub fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("xdm-it-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(d.join("out")).unwrap();
    d
}

pub fn open(dir: &PathBuf, patch: serde_json::Value) -> Manager {
    let mgr = Manager::new(
        dir.join("data"),
        tokio::runtime::Handle::current(),
        Arc::new(|_| {}),
    );
    let mut s = serde_json::to_value(Settings::default()).unwrap();
    s["download_dir"] = dir.join("out").to_string_lossy().to_string().into();
    // Keep retries quick so the suite stays fast.
    s["retry_delay_secs"] = 0.into();
    s["stall_timeout_secs"] = 2.into();
    // Tests mustn't fill the developer's Trash.
    s["use_trash"] = false.into();
    for (k, v) in patch.as_object().unwrap() {
        s[k] = v.clone();
    }
    mgr.set_settings(serde_json::from_value(s).unwrap()).unwrap();
    mgr
}

impl Rig {
    pub fn new(tag: &str, patch: serde_json::Value) -> Rig {
        let dir = temp_dir(tag);
        let mgr = open(&dir, patch);
        Rig { dir, mgr }
    }
    pub fn out(&self, name: &str) -> PathBuf {
        self.dir.join("out").join(name)
    }
    pub fn add(&self, url: String) -> String {
        self.mgr.add(url, None, HashMap::new(), None, None)
    }
    pub fn item(&self, id: &str) -> DownloadItem {
        self.mgr.list().into_iter().find(|i| i.id == id).expect("item exists")
    }
    pub async fn until(&self, id: &str, secs: u64, f: impl Fn(&DownloadItem) -> bool) -> DownloadItem {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            let it = self.item(id);
            if f(&it) {
                return it;
            }
            assert!(
                Instant::now() < end,
                "timed out: state={:?} {}/{} err={:?}",
                it.state, it.downloaded, it.total_size, it.error
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    /// Wait for completion and return the finished file's bytes.
    pub async fn finish(&self, id: &str, secs: u64) -> Vec<u8> {
        let it = self.until(id, secs, |i| i.state.is_terminal()).await;
        assert_eq!(it.state, DownloadState::Completed, "error: {:?}", it.error);
        std::fs::read(&it.save_path).expect("finished file exists")
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}
