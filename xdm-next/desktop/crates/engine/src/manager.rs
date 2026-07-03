//! The download manager: owns all downloads, schedules them against a
//! concurrency limit, drives progress/speed reporting, and persists state.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::download::{self, DownloadProgress, RunOutcome, SegmentSlot};
use crate::models::*;
use crate::torrent;
use crate::util;
use crate::ytdlp;

/// Events emitted to the host application (Tauri, tests, …).
#[derive(Debug, Clone)]
pub enum EngineEvent {
    DownloadUpdated(DownloadItem),
    DownloadRemoved(String),
    MediaChanged,
}

/// Callback invoked for every engine event.
pub type EventSink = Arc<dyn Fn(EngineEvent) + Send + Sync>;

/// A currently-running transfer.
struct Running {
    control: Arc<AtomicU8>,
    progress: Arc<DownloadProgress>,
    /// True for downloads driven by an external process (yt-dlp), which report
    /// their own progress and must be skipped by the built-in speed ticker.
    external: bool,
}

struct Inner {
    order: Vec<String>,
    items: HashMap<String, DownloadItem>,
    running: HashMap<String, Running>,
    media: Vec<MediaItem>,
    /// Completed torrents kept alive for seeding, so removal can delete them.
    seeding: HashMap<String, Arc<librqbit::ManagedTorrent>>,
}

/// The cheaply-cloneable handle to the engine.
#[derive(Clone)]
pub struct Manager {
    client: reqwest::Client,
    inner: Arc<Mutex<Inner>>,
    settings: Arc<Mutex<Settings>>,
    sink: EventSink,
    data_dir: PathBuf,
    /// Runtime used to spawn transfer/ticker tasks; decouples the engine from
    /// whatever ambient runtime the caller happens to be on.
    rt: tokio::runtime::Handle,
    /// Lazily-created BitTorrent session (shared across all torrents).
    torrent_session: Arc<tokio::sync::Mutex<Option<torrent::TorrentSession>>>,
}

impl Manager {
    /// Create a manager, load persisted state, and start the progress ticker.
    ///
    /// `rt` is the tokio runtime handle the engine spawns its work onto.
    pub fn new(data_dir: PathBuf, rt: tokio::runtime::Handle, sink: EventSink) -> Self {
        std::fs::create_dir_all(&data_dir).ok();
        let settings = load_settings(&data_dir);
        let mut items = load_items(&data_dir);
        // Anything left "active" from a previous run is really paused.
        for item in items.values_mut() {
            if item.state.is_active() || item.state == DownloadState::Queued {
                item.state = DownloadState::Paused;
                item.speed = 0;
            }
        }
        let order: Vec<String> = items.keys().cloned().collect();
        let inner = Inner {
            order,
            items,
            running: HashMap::new(),
            media: Vec::new(),
            seeding: HashMap::new(),
        };
        let mgr = Manager {
            client: download::build_client(),
            inner: Arc::new(Mutex::new(inner)),
            settings: Arc::new(Mutex::new(settings)),
            sink,
            data_dir,
            rt,
            torrent_session: Arc::new(tokio::sync::Mutex::new(None)),
        };
        mgr.spawn_ticker();
        mgr
    }

    // ---- public API ------------------------------------------------------

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    pub fn set_settings(&self, new: Settings) {
        {
            *self.settings.lock().unwrap() = new.clone();
        }
        save_settings(&self.data_dir, &new);
        self.pump();
    }

    /// A snapshot of every download in display order.
    pub fn list(&self) -> Vec<DownloadItem> {
        let inner = self.inner.lock().unwrap();
        inner
            .order
            .iter()
            .filter_map(|id| inner.items.get(id).cloned())
            .collect()
    }

    pub fn media_list(&self) -> Vec<MediaItem> {
        self.inner.lock().unwrap().media.clone()
    }

    /// Queue a new HTTP download and try to start it.
    pub fn add(
        &self,
        url: String,
        filename: Option<String>,
        headers: HashMap<String, String>,
        cookie: Option<String>,
        referrer: Option<String>,
    ) -> String {
        self.add_with_source(url, filename, headers, cookie, referrer, DownloadSource::Http, None)
    }

    /// Queue a new download from a specific source (HTTP or yt-dlp), with an
    /// optional yt-dlp quality key (best/1080/720/…/mp3/m4a).
    pub fn add_with_source(
        &self,
        url: String,
        filename: Option<String>,
        headers: HashMap<String, String>,
        cookie: Option<String>,
        referrer: Option<String>,
        source: DownloadSource,
        quality: Option<String>,
    ) -> String {
        let settings = self.settings();
        let mut name = filename.unwrap_or_else(|| util::derive_filename(&url, None));
        name = util::sanitize_filename(&name);
        // Give yt-dlp downloads the extension that matches the chosen format.
        if source == DownloadSource::Ytdlp {
            let ext = ytdlp::output_ext(quality.as_deref().unwrap_or("best"));
            const MEDIA_EXTS: &[&str] = &[".mp4", ".m4a", ".mp3", ".webm", ".mkv", ".mov"];
            let lower = name.to_ascii_lowercase();
            let mut base = name.clone();
            for me in MEDIA_EXTS {
                if lower.ends_with(me) {
                    base = name[..name.len() - me.len()].to_string();
                    break;
                }
            }
            name = format!("{base}.{ext}");
        }
        let dir = PathBuf::from(&settings.download_dir);
        let save_path = util::unique_path(&dir, &name);
        let id = uuid::Uuid::new_v4().to_string();
        let item = DownloadItem {
            id: id.clone(),
            url,
            filename: save_path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or(name),
            save_path: save_path.to_string_lossy().to_string(),
            kind: DownloadKind::from_filename(&save_path.to_string_lossy()),
            state: DownloadState::Queued,
            source,
            quality,
            total_size: 0,
            downloaded: 0,
            resumable: false,
            segments: Vec::new(),
            headers,
            cookie,
            referrer,
            created_at: util::now_millis(),
            speed: 0,
            error: None,
            peers: 0,
            uploaded: 0,
            upload_speed: 0,
            torrent_files: None,
        };
        {
            let mut inner = self.inner.lock().unwrap();
            inner.order.insert(0, id.clone());
            inner.items.insert(id.clone(), item.clone());
        }
        self.emit(EngineEvent::DownloadUpdated(item));
        self.persist();
        self.pump();
        id
    }

    /// Queue a BitTorrent download from a magnet link or `.torrent` file path.
    /// `only_files` restricts a multi-file torrent to selected file indices.
    pub fn add_torrent(&self, input: String, only_files: Option<Vec<usize>>) -> String {
        let settings = self.settings();
        let name = torrent::display_name(&input);
        let dir = settings.download_dir.trim_end_matches('/').to_string();
        let id = uuid::Uuid::new_v4().to_string();
        let item = DownloadItem {
            id: id.clone(),
            url: input,
            filename: name.clone(),
            save_path: format!("{dir}/{name}"),
            kind: DownloadKind::Other,
            state: DownloadState::Queued,
            source: DownloadSource::Torrent,
            quality: None,
            total_size: 0,
            downloaded: 0,
            resumable: true,
            segments: Vec::new(),
            headers: HashMap::new(),
            cookie: None,
            referrer: None,
            created_at: util::now_millis(),
            speed: 0,
            error: None,
            peers: 0,
            uploaded: 0,
            upload_speed: 0,
            torrent_files: only_files,
        };
        {
            let mut inner = self.inner.lock().unwrap();
            inner.order.insert(0, id.clone());
            inner.items.insert(id.clone(), item.clone());
        }
        self.emit(EngineEvent::DownloadUpdated(item));
        self.persist();
        self.pump();
        id
    }

    /// Resolve a torrent's file list *without* downloading it, so the UI can
    /// let the user choose which files to grab. For magnets this fetches
    /// metadata from peers (may take a few seconds).
    pub async fn list_torrent_files(&self, input: String) -> anyhow::Result<torrent::TorrentInfo> {
        let session = self.torrent_session().await?;
        let add = torrent::build_add_torrent(&input).await?;
        let opts = librqbit::AddTorrentOptions {
            list_only: true,
            ..Default::default()
        };
        let resp = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            session.add_torrent(add, Some(opts)),
        )
        .await
        .map_err(|_| anyhow::anyhow!("timed out fetching torrent metadata"))??;

        match resp {
            librqbit::AddTorrentResponse::ListOnly(list) => {
                let mut info = torrent::info_from_list(&list);
                if info.name.trim().is_empty() {
                    info.name = torrent::display_name(&input);
                }
                Ok(info)
            }
            _ => anyhow::bail!("could not list torrent files"),
        }
    }

    /// Get (creating on first use) the shared BitTorrent session. The session
    /// is created on the engine runtime so its long-lived background tasks
    /// don't depend on whichever runtime happened to make the first call.
    async fn torrent_session(&self) -> anyhow::Result<torrent::TorrentSession> {
        let mut guard = self.torrent_session.lock().await;
        if let Some(s) = guard.as_ref() {
            return Ok(s.clone());
        }
        let settings = self.settings();
        let s = self
            .rt
            .spawn(async move { torrent::create_session(&settings).await })
            .await??;
        *guard = Some(s.clone());
        Ok(s)
    }

    pub fn pause(&self, id: &str) {
        let control = {
            let inner = self.inner.lock().unwrap();
            inner.running.get(id).map(|r| r.control.clone())
        };
        if let Some(c) = control {
            c.store(download::CTRL_PAUSE, Ordering::Relaxed);
        }
    }

    pub fn resume(&self, id: &str) {
        {
            let mut inner = self.inner.lock().unwrap();
            if let Some(item) = inner.items.get_mut(id) {
                if item.state == DownloadState::Paused || item.state == DownloadState::Failed {
                    item.state = DownloadState::Queued;
                    item.error = None;
                }
            }
        }
        self.emit_item(id);
        self.pump();
    }

    pub fn retry(&self, id: &str) {
        {
            let mut inner = self.inner.lock().unwrap();
            if let Some(item) = inner.items.get_mut(id) {
                item.state = DownloadState::Queued;
                item.error = None;
                item.downloaded = 0;
                item.segments.clear();
            }
        }
        self.emit_item(id);
        self.pump();
    }

    /// Remove a download; optionally delete the partial/final file.
    pub fn remove(&self, id: &str, delete_file: bool) {
        // Signal a running transfer to stop first.
        let (control, path, part) = {
            let inner = self.inner.lock().unwrap();
            let control = inner.running.get(id).map(|r| r.control.clone());
            let path = inner.items.get(id).map(|i| i.save_path.clone());
            (control, path.clone(), path.map(|p| format!("{p}.xdmdownload")))
        };
        if let Some(c) = control {
            c.store(download::CTRL_CANCEL, Ordering::Relaxed);
        }
        // A finished torrent kept for seeding must be deleted from the session.
        let seeding_handle = {
            let mut inner = self.inner.lock().unwrap();
            inner.seeding.remove(id)
        };
        if let Some(h) = seeding_handle {
            let mgr = self.clone();
            self.rt.spawn(async move {
                if let Ok(s) = mgr.torrent_session().await {
                    let _ = s.delete(h.info_hash().into(), delete_file).await;
                }
            });
        }
        {
            let mut inner = self.inner.lock().unwrap();
            inner.items.remove(id);
            inner.order.retain(|x| x != id);
            inner.running.remove(id);
        }
        if delete_file {
            if let Some(p) = path {
                std::fs::remove_file(&p).ok();
            }
            if let Some(p) = part {
                std::fs::remove_file(&p).ok();
            }
        }
        self.emit(EngineEvent::DownloadRemoved(id.to_string()));
        self.persist();
        self.pump();
    }

    // ---- browser bridge --------------------------------------------------

    pub fn add_detected_media(&self, media: MediaItem) {
        {
            let mut inner = self.inner.lock().unwrap();
            if let Some(existing) = inner.media.iter_mut().find(|m| m.url == media.url) {
                // The first detection often carries a placeholder title (the
                // real page title loads a moment later). Update to the better
                // one instead of ignoring the repeat, so the name shows.
                let is_placeholder = |t: &str| {
                    let t = t.trim();
                    t.is_empty() || t == "Video" || t == "YouTube"
                };
                let incoming = media.text.trim().to_string();
                if !is_placeholder(&incoming)
                    && (is_placeholder(&existing.text) || incoming.len() > existing.text.len())
                {
                    existing.text = media.text;
                    existing.file = media.file;
                } else {
                    return;
                }
            } else {
                inner.media.insert(0, media);
                if inner.media.len() > 50 {
                    inner.media.truncate(50);
                }
            }
        }
        self.emit(EngineEvent::MediaChanged);
    }

    pub fn grab_media(&self, vid: &str, quality: Option<String>) {
        let media = {
            let inner = self.inner.lock().unwrap();
            inner.media.iter().find(|m| m.id == vid).cloned()
        };
        if let Some(m) = media {
            self.add_with_source(m.url, Some(m.file), m.headers, m.cookie, m.page_url, m.source, quality);
        }
    }

    pub fn clear_media(&self) {
        self.inner.lock().unwrap().media.clear();
        self.emit(EngineEvent::MediaChanged);
    }

    /// The JSON payload the browser extension polls from `GET /sync`.
    pub fn sync_json(&self) -> serde_json::Value {
        let settings = self.settings();
        let media = self.media_list();
        let video_list: Vec<serde_json::Value> = media
            .iter()
            .map(|m| {
                let source = match m.source {
                    DownloadSource::Ytdlp => "ytdlp",
                    DownloadSource::Torrent => "torrent",
                    DownloadSource::Http => "http",
                };
                serde_json::json!({
                    "id": m.id,
                    "text": m.text,
                    "file": m.file,
                    "size": m.size,
                    "source": source,
                })
            })
            .collect();
        serde_json::json!({
            "enabled": settings.monitoring_enabled && settings.bridge_enabled,
            "fileExts": FILE_EXTS,
            "blockedHosts": BLOCKED_HOSTS,
            "matchingHosts": [],
            "tabsWatcher": TABS_WATCHER,
            "mediaTypes": MEDIA_TYPES,
            "requestFileExts": REQUEST_FILE_EXTS,
            "videoList": video_list,
        })
    }

    // ---- internals -------------------------------------------------------

    /// Start queued downloads until the concurrency limit is reached.
    fn pump(&self) {
        let max = self.settings().max_concurrent.max(1);
        loop {
            let next = {
                let inner = self.inner.lock().unwrap();
                if inner.running.len() >= max {
                    None
                } else {
                    inner
                        .order
                        .iter()
                        .rev()
                        .find(|id| {
                            inner
                                .items
                                .get(*id)
                                .map(|i| i.state == DownloadState::Queued)
                                .unwrap_or(false)
                        })
                        .cloned()
                }
            };
            match next {
                Some(id) => self.start(id),
                None => break,
            }
        }
    }

    fn start(&self, id: String) {
        // Reserve the slot synchronously so `pump` won't double-start it.
        let item = {
            let mut inner = self.inner.lock().unwrap();
            match inner.items.get_mut(&id) {
                Some(i) if i.state == DownloadState::Queued => {
                    i.state = DownloadState::Connecting;
                    i.speed = 0;
                    i.clone()
                }
                _ => return,
            }
        };
        // Register a placeholder Running entry to hold the concurrency slot.
        let control = Arc::new(AtomicU8::new(download::CTRL_RUN));
        let external = item.source != DownloadSource::Http;
        {
            let mut inner = self.inner.lock().unwrap();
            inner.running.insert(
                id.clone(),
                Running {
                    control: control.clone(),
                    progress: Arc::new(DownloadProgress {
                        slots: vec![SegmentSlot::new(0, u64::MAX, 0)],
                        streaming: true,
                    }),
                    external,
                },
            );
        }
        self.emit_item(&id);

        let mgr = self.clone();
        self.rt.spawn(async move {
            match item.source {
                DownloadSource::Ytdlp => mgr.drive_ytdlp(id, item, control).await,
                DownloadSource::Torrent => mgr.drive_torrent(id, item, control).await,
                DownloadSource::Http => mgr.drive(id, item, control).await,
            }
        });
    }

    /// The per-download async driver: probe, transfer, finalise.
    async fn drive(&self, id: String, mut item: DownloadItem, control: Arc<AtomicU8>) {
        let settings = self.settings();
        let headers = download::to_header_map(&item.headers, item.cookie.as_deref());

        // Probe only when we don't already know the layout (fresh download).
        if item.segments.is_empty() {
            match download::probe(&self.client, &item.url, &headers).await {
                Ok(p) => {
                    item.total_size = p.size;
                    item.resumable = p.resumable;
                    if let Some(ct) = p.content_type {
                        item.headers.insert("__content_type".into(), ct);
                    }
                }
                Err(e) => {
                    self.finish(&id, RunOutcome::Failed(e), None);
                    return;
                }
            }
        }

        // Build segmentation. Non-resumable or unknown-size => single stream.
        let n = if item.resumable && item.total_size > 0 {
            settings.max_connections
        } else {
            1
        };
        let slots = download::plan_segments(item.total_size, n, &item.segments);
        let streaming = !(item.resumable && item.total_size > 0);
        let progress = Arc::new(DownloadProgress {
            slots: slots.clone(),
            streaming,
        });

        // Publish the live progress + control handle for the ticker/pause.
        {
            let mut inner = self.inner.lock().unwrap();
            inner.running.insert(
                id.clone(),
                Running {
                    control: control.clone(),
                    progress: progress.clone(),
                    external: false,
                },
            );
            if let Some(it) = inner.items.get_mut(&id) {
                it.state = DownloadState::Downloading;
                it.total_size = item.total_size;
                it.resumable = item.resumable;
                it.kind = DownloadKind::from_filename(&it.filename);
                // Expose the connection layout so the UI can show live
                // per-segment progress (parallel/multi-connection download).
                it.segments = if streaming {
                    Vec::new()
                } else {
                    progress
                        .slots
                        .iter()
                        .map(|s| Segment {
                            start: s.start,
                            end: s.end,
                            downloaded: s.done.load(Ordering::Relaxed),
                        })
                        .collect()
                };
            }
        }
        self.emit_item(&id);

        let part_path = PathBuf::from(format!("{}.xdmdownload", item.save_path));
        let outcome = download::run(
            self.client.clone(),
            item.url.clone(),
            headers,
            part_path.clone(),
            progress.clone(),
            control,
        )
        .await;

        // Snapshot final segment progress for resume.
        let segments: Vec<Segment> = progress
            .slots
            .iter()
            .map(|s| Segment {
                start: s.start,
                end: if s.end == u64::MAX { s.start + s.done.load(Ordering::Relaxed) } else { s.end },
                downloaded: s.done.load(Ordering::Relaxed),
            })
            .collect();
        let done = progress.total_done();
        self.finish(&id, outcome, Some((segments, done, part_path)));
    }

    /// Driver for yt-dlp-backed downloads (YouTube and other streaming sites).
    async fn drive_ytdlp(&self, id: String, item: DownloadItem, control: Arc<AtomicU8>) {
        {
            let mut inner = self.inner.lock().unwrap();
            if let Some(it) = inner.items.get_mut(&id) {
                it.state = DownloadState::Connecting;
                it.resumable = true;
                it.kind = DownloadKind::Video;
            }
        }
        self.emit_item(&id);

        let out_path = PathBuf::from(&item.save_path);
        let quality = item.quality.clone().unwrap_or_else(|| "best".into());
        let concurrency = self.settings().max_connections;
        let mgr = self.clone();
        let id_cb = id.clone();
        let mut last_emit = Instant::now();
        let mut first = true;

        let (outcome, produced) = ytdlp::run(&item.url, &out_path, &quality, concurrency, control.clone(), move |p| {
            let now = Instant::now();
            let snapshot = {
                let mut inner = mgr.inner.lock().unwrap();
                match inner.items.get_mut(&id_cb) {
                    Some(it) => {
                        if p.merging {
                            it.state = DownloadState::Assembling;
                            it.speed = 0;
                        } else {
                            it.state = DownloadState::Downloading;
                            it.downloaded = p.downloaded;
                            if p.total > 0 {
                                it.total_size = p.total;
                            }
                            it.speed = p.speed;
                        }
                        it.clone()
                    }
                    None => return,
                }
            };
            if first || p.merging || now.duration_since(last_emit) >= Duration::from_millis(400) {
                first = false;
                last_emit = now;
                mgr.emit(EngineEvent::DownloadUpdated(snapshot));
            }
        })
        .await;

        {
            let mut inner = self.inner.lock().unwrap();
            inner.running.remove(&id);
            if let Some(it) = inner.items.get_mut(&id) {
                it.speed = 0;
                match &outcome {
                    RunOutcome::Completed => {
                        it.state = DownloadState::Completed;
                        // Trust yt-dlp's reported output path; fall back to the
                        // guessed path or a stem search only if needed.
                        let actual = produced
                            .clone()
                            .filter(|p| p.exists())
                            .or_else(|| {
                                if out_path.exists() {
                                    Some(out_path.clone())
                                } else {
                                    find_produced(&out_path)
                                }
                            });
                        tracing::info!("ytdlp download {} finished -> {actual:?}", it.filename);
                        if let Some(p) = actual {
                            it.save_path = p.to_string_lossy().to_string();
                            if let Some(n) = p.file_name() {
                                it.filename = n.to_string_lossy().to_string();
                                it.kind = DownloadKind::from_filename(&it.filename);
                            }
                            if let Ok(meta) = std::fs::metadata(&p) {
                                it.total_size = meta.len();
                                it.downloaded = meta.len();
                            }
                        } else if it.total_size == 0 {
                            it.total_size = it.downloaded;
                        }
                    }
                    RunOutcome::Paused | RunOutcome::Cancelled => {
                        it.state = DownloadState::Paused;
                    }
                    RunOutcome::Failed(e) => {
                        it.state = DownloadState::Failed;
                        it.error = Some(e.clone());
                    }
                }
            }
        }
        self.emit_item(&id);
        self.persist();
        self.pump();
    }

    /// Mark a download failed (used before it becomes "running").
    fn fail_item(&self, id: &str, msg: String) {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.running.remove(id);
            if let Some(it) = inner.items.get_mut(id) {
                it.state = DownloadState::Failed;
                it.error = Some(msg);
                it.speed = 0;
            }
        }
        self.emit_item(id);
        self.persist();
        self.pump();
    }

    /// Driver for BitTorrent downloads (magnet links and `.torrent` files).
    async fn drive_torrent(&self, id: String, item: DownloadItem, control: Arc<AtomicU8>) {
        {
            let mut inner = self.inner.lock().unwrap();
            if let Some(it) = inner.items.get_mut(&id) {
                it.state = DownloadState::Connecting;
            }
        }
        self.emit_item(&id);

        let session = match self.torrent_session().await {
            Ok(s) => s,
            Err(e) => return self.fail_item(&id, format!("torrent session error: {e}")),
        };
        let add = match torrent::build_add_torrent(&item.url).await {
            Ok(a) => a,
            Err(e) => return self.fail_item(&id, format!("invalid torrent: {e}")),
        };
        let opts = librqbit::AddTorrentOptions {
            output_folder: Some(self.settings().download_dir),
            overwrite: true,
            only_files: item.torrent_files.clone(),
            ..Default::default()
        };
        let handle = match session.add_torrent(add, Some(opts)).await {
            Ok(resp) => match resp.into_handle() {
                Some(h) => h,
                None => return self.fail_item(&id, "could not add torrent".into()),
            },
            Err(e) => return self.fail_item(&id, format!("add torrent failed: {e}")),
        };

        {
            let mut inner = self.inner.lock().unwrap();
            inner.running.insert(
                id.clone(),
                Running {
                    control: control.clone(),
                    progress: Arc::new(DownloadProgress {
                        slots: vec![SegmentSlot::new(0, u64::MAX, 0)],
                        streaming: true,
                    }),
                    external: true,
                },
            );
        }

        let mut prev = (0u64, 0u64, Instant::now());
        let outcome = loop {
            match control.load(Ordering::Relaxed) {
                download::CTRL_PAUSE => {
                    let _ = session.pause(&handle).await;
                    break RunOutcome::Paused;
                }
                download::CTRL_CANCEL => {
                    let _ = session.delete(handle.info_hash().into(), true).await;
                    break RunOutcome::Cancelled;
                }
                _ => {}
            }

            let stats = handle.stats();
            let now = Instant::now();
            let dt = now.duration_since(prev.2).as_secs_f64();
            let dspeed = if dt > 0.0 {
                (stats.progress_bytes.saturating_sub(prev.0) as f64 / dt) as u64
            } else {
                0
            };
            let uspeed = if dt > 0.0 {
                (stats.uploaded_bytes.saturating_sub(prev.1) as f64 / dt) as u64
            } else {
                0
            };
            prev = (stats.progress_bytes, stats.uploaded_bytes, now);
            let peers = stats
                .live
                .as_ref()
                .map(|l| l.snapshot.peer_stats.live as u32)
                .unwrap_or(0);
            let name = handle.name();

            let mut removed = false;
            {
                let mut inner = self.inner.lock().unwrap();
                if let Some(it) = inner.items.get_mut(&id) {
                    it.total_size = stats.total_bytes;
                    it.downloaded = stats.progress_bytes;
                    it.uploaded = stats.uploaded_bytes;
                    it.peers = peers;
                    it.speed = dspeed;
                    it.upload_speed = uspeed;
                    if let Some(n) = name.as_ref() {
                        if !n.is_empty() {
                            it.filename = n.clone();
                            it.kind = DownloadKind::from_filename(n);
                        }
                    }
                    if !stats.finished {
                        it.state = if stats.total_bytes == 0 {
                            DownloadState::Connecting
                        } else {
                            DownloadState::Downloading
                        };
                    }
                } else {
                    removed = true;
                }
            }
            if removed {
                break RunOutcome::Cancelled;
            }
            self.emit_item(&id);

            if stats.finished {
                break RunOutcome::Completed;
            }
            if matches!(stats.state, librqbit::TorrentStatsState::Error) {
                break RunOutcome::Failed("torrent error".into());
            }
            tokio::time::sleep(Duration::from_millis(700)).await;
        };

        let seeding_enabled = self.settings().torrent_seeding;
        {
            let mut inner = self.inner.lock().unwrap();
            inner.running.remove(&id);
            if let Some(it) = inner.items.get_mut(&id) {
                it.speed = 0;
                it.upload_speed = 0;
                match &outcome {
                    RunOutcome::Completed => {
                        it.state = DownloadState::Completed;
                        if it.total_size > 0 {
                            it.downloaded = it.total_size;
                        }
                    }
                    RunOutcome::Paused | RunOutcome::Cancelled => it.state = DownloadState::Paused,
                    RunOutcome::Failed(e) => {
                        it.state = DownloadState::Failed;
                        it.error = Some(e.clone());
                    }
                }
                if outcome == RunOutcome::Completed && seeding_enabled {
                    inner.seeding.insert(id.clone(), handle.clone());
                }
            }
        }
        // Stop seeding immediately if the user disabled it.
        if outcome == RunOutcome::Completed && !seeding_enabled {
            let s = session.clone();
            let h = handle.clone();
            self.rt.spawn(async move {
                let _ = s.pause(&h).await;
            });
        }
        self.emit_item(&id);
        self.persist();
        self.pump();
    }

    fn finish(&self, id: &str, outcome: RunOutcome, prog: Option<(Vec<Segment>, u64, PathBuf)>) {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.running.remove(id);
            if let Some(item) = inner.items.get_mut(id) {
                if let Some((segments, done, _)) = &prog {
                    item.segments = segments.clone();
                    item.downloaded = *done;
                }
                item.speed = 0;
                match &outcome {
                    RunOutcome::Completed => {
                        item.state = DownloadState::Completed;
                        if item.total_size == 0 {
                            item.total_size = item.downloaded;
                        }
                        item.segments.clear();
                    }
                    RunOutcome::Paused => item.state = DownloadState::Paused,
                    RunOutcome::Cancelled => item.state = DownloadState::Paused,
                    RunOutcome::Failed(e) => {
                        item.state = DownloadState::Failed;
                        item.error = Some(e.clone());
                    }
                }
            }
        }
        // On success, move the .xdmdownload part file into place.
        if outcome == RunOutcome::Completed {
            if let Some((_, _, part)) = prog {
                let final_path = part.to_string_lossy().replace(".xdmdownload", "");
                std::fs::rename(&part, &final_path).ok();
            }
        }
        self.emit_item(id);
        self.persist();
        self.pump();
    }

    /// Background loop: compute speed, push progress, persist periodically.
    fn spawn_ticker(&self) {
        let mgr = self.clone();
        self.rt.spawn(async move {
            let mut last: HashMap<String, (u64, Instant)> = HashMap::new();
            let mut ticks: u64 = 0;
            loop {
                tokio::time::sleep(Duration::from_millis(700)).await;
                ticks += 1;
                let mut updates: Vec<DownloadItem> = Vec::new();
                {
                    let mut inner = mgr.inner.lock().unwrap();
                    let running_ids: Vec<String> = inner.running.keys().cloned().collect();
                    for id in running_ids {
                        // Snapshot aggregate + per-segment progress (skipping
                        // yt-dlp, which self-reports).
                        let (done, seg_dones) = match inner.running.get(&id) {
                            Some(r) if r.external => continue,
                            Some(r) => (
                                r.progress.total_done(),
                                r.progress
                                    .slots
                                    .iter()
                                    .map(|s| s.done.load(Ordering::Relaxed))
                                    .collect::<Vec<u64>>(),
                            ),
                            None => continue,
                        };
                        let now = Instant::now();
                        let (prev_done, prev_t) = last.get(&id).copied().unwrap_or((done, now));
                        let dt = now.duration_since(prev_t).as_secs_f64();
                        let speed = if dt > 0.0 {
                            (done.saturating_sub(prev_done) as f64 / dt) as u64
                        } else {
                            0
                        };
                        last.insert(id.clone(), (done, now));
                        if let Some(item) = inner.items.get_mut(&id) {
                            if item.state == DownloadState::Downloading {
                                item.downloaded = done;
                                item.speed = speed;
                                for (seg, d) in item.segments.iter_mut().zip(seg_dones.iter()) {
                                    seg.downloaded = *d;
                                }
                                updates.push(item.clone());
                            }
                        }
                    }
                    // Forget speed history for finished downloads.
                    last.retain(|id, _| inner.running.contains_key(id));
                }
                for item in updates {
                    mgr.emit(EngineEvent::DownloadUpdated(item));
                }
                if ticks % 7 == 0 {
                    mgr.persist();
                }
            }
        });
    }

    fn emit(&self, ev: EngineEvent) {
        (self.sink)(ev);
    }

    fn emit_item(&self, id: &str) {
        let item = self.inner.lock().unwrap().items.get(id).cloned();
        if let Some(item) = item {
            self.emit(EngineEvent::DownloadUpdated(item));
        }
    }

    fn persist(&self) {
        let items = self.list();
        let path = self.data_dir.join("downloads.json");
        if let Ok(json) = serde_json::to_vec_pretty(&items) {
            std::fs::write(path, json).ok();
        }
    }
}

fn load_items(data_dir: &PathBuf) -> HashMap<String, DownloadItem> {
    let path = data_dir.join("downloads.json");
    let mut map = HashMap::new();
    if let Ok(bytes) = std::fs::read(path) {
        if let Ok(items) = serde_json::from_slice::<Vec<DownloadItem>>(&bytes) {
            for it in items {
                map.insert(it.id.clone(), it);
            }
        }
    }
    map
}

fn load_settings(data_dir: &PathBuf) -> Settings {
    let path = data_dir.join("settings.json");
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_settings(data_dir: &PathBuf, settings: &Settings) {
    let path = data_dir.join("settings.json");
    if let Ok(json) = serde_json::to_vec_pretty(settings) {
        std::fs::write(path, json).ok();
    }
}

/// Find the file yt-dlp actually produced when its extension differs from the
/// expected `out_path` (e.g. audio remuxed to a different container): the
/// newest file in the same directory sharing the same stem.
fn find_produced(out_path: &std::path::Path) -> Option<PathBuf> {
    let dir = out_path.parent()?;
    let stem = out_path.file_stem()?.to_string_lossy().to_string();
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        let matches = p
            .file_stem()
            .map(|s| s.to_string_lossy() == stem)
            .unwrap_or(false);
        if matches && p.is_file() {
            let mt = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            if best.as_ref().map(|(t, _)| mt >= *t).unwrap_or(true) {
                best = Some((mt, p));
            }
        }
    }
    best.map(|(_, p)| p)
}

// ---- extension configuration constants ----------------------------------

pub const FILE_EXTS: &[&str] = &[
    ".ZIP", ".RAR", ".7Z", ".TAR", ".GZ", ".XZ", ".BZ2", ".EXE", ".MSI", ".DMG", ".PKG", ".ISO",
    ".BIN", ".APK", ".DEB", ".RPM", ".APPIMAGE", ".PDF", ".EPUB", ".MOBI", ".DOC", ".DOCX", ".XLS",
    ".XLSX", ".PPT", ".PPTX", ".MP3", ".WAV", ".FLAC", ".M4A", ".OGG", ".MP4", ".MKV", ".WEBM",
    ".MOV", ".AVI", ".FLV",
];

pub const BLOCKED_HOSTS: &[&str] = &[
    "update.googleapis.com",
    "clients2.google.com",
    "dl.google.com",
    "mozilla.org",
    "googleusercontent.com",
    "gvt1.com",
];

pub const TABS_WATCHER: &[&str] =
    &["youtube.com", "youtu.be", "vimeo.com", "dailymotion.com", "twitch.tv"];

pub const MEDIA_TYPES: &[&str] = &[
    "application/x-mpegurl",
    "application/vnd.apple.mpegurl",
    "application/dash+xml",
    "video/mp4",
    "video/webm",
    "audio/mpeg",
    "audio/mp4",
];

pub const REQUEST_FILE_EXTS: &[&str] =
    &[".m3u8", ".mpd", ".mp4", ".webm", ".ts", ".m4s", ".mp3", ".m4a", ".f4m"];

#[cfg(test)]
mod tests {
    use super::*;

    fn media_ytdlp(id: &str) -> MediaItem {
        MediaItem {
            id: id.into(),
            text: "Some Video".into(),
            file: "some_video.mp4".into(),
            size: 0,
            // Invalid host so the auto-started transfer fails fast instead of
            // actually downloading; we only assert the synchronous config.
            url: "https://127.0.0.1:1/none".into(),
            source: DownloadSource::Ytdlp,
            content_type: None,
            page_url: None,
            cookie: None,
            headers: HashMap::new(),
        }
    }

    #[tokio::test]
    async fn grab_mp3_configures_audio_download_not_mp4() {
        let dir = std::env::temp_dir().join("xdm-grab-mp3-test");
        std::fs::create_dir_all(&dir).ok();
        let mgr = Manager::new(dir.clone(), tokio::runtime::Handle::current(), Arc::new(|_| {}));
        let mut s = mgr.settings();
        s.download_dir = dir.to_string_lossy().to_string();
        mgr.set_settings(s);

        mgr.add_detected_media(media_ytdlp("v1"));
        mgr.grab_media("v1", Some("mp3".into()));

        let it = mgr
            .list()
            .into_iter()
            .find(|i| i.source == DownloadSource::Ytdlp)
            .expect("a download was created");
        assert_eq!(it.quality.as_deref(), Some("mp3"), "quality must be mp3");
        assert!(
            it.filename.ends_with(".mp3"),
            "filename should be .mp3, was {}",
            it.filename
        );
    }

    #[tokio::test]
    async fn detected_media_title_updates_from_placeholder() {
        let dir = std::env::temp_dir().join("xdm-media-title-test");
        std::fs::create_dir_all(&dir).ok();
        let mgr = Manager::new(dir, tokio::runtime::Handle::current(), Arc::new(|_| {}));

        let mut m = media_ytdlp("v1");
        m.text = "YouTube".into(); // placeholder
        m.file = "YouTube.mp4".into();
        mgr.add_detected_media(m.clone());

        // Same URL, real title arrives later.
        m.text = "Real Video Title".into();
        m.file = "Real_Video_Title.mp4".into();
        mgr.add_detected_media(m);

        let media = mgr.media_list();
        assert_eq!(media.len(), 1, "should not duplicate");
        assert_eq!(media[0].text, "Real Video Title");
        assert_eq!(media[0].file, "Real_Video_Title.mp4");
    }

    #[tokio::test]
    async fn grab_720p_stays_mp4() {
        let dir = std::env::temp_dir().join("xdm-grab-720-test");
        std::fs::create_dir_all(&dir).ok();
        let mgr = Manager::new(dir.clone(), tokio::runtime::Handle::current(), Arc::new(|_| {}));
        let mut s = mgr.settings();
        s.download_dir = dir.to_string_lossy().to_string();
        mgr.set_settings(s);

        mgr.add_detected_media(media_ytdlp("v2"));
        mgr.grab_media("v2", Some("720".into()));

        let it = mgr
            .list()
            .into_iter()
            .find(|i| i.source == DownloadSource::Ytdlp)
            .expect("a download was created");
        assert_eq!(it.quality.as_deref(), Some("720"));
        assert!(it.filename.ends_with(".mp4"), "was {}", it.filename);
    }
}
