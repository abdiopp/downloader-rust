//! The download manager: owns all downloads, schedules them against the
//! concurrency limits, drives progress reporting, and persists state.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::download::{self, Job, Progress, RunOutcome};
use crate::grab;
use crate::limit::{Control, Limiter, Signal};
use crate::models::*;
use crate::util;
use crate::ytdlp;
use crate::{extract, ftp, hash, helpers, sched, torrent};

const PART_SUFFIX: &str = ".xdmdownload";

/// Events emitted to the host application (Tauri, tests, …).
#[derive(Debug, Clone)]
pub enum EngineEvent {
    DownloadUpdated(DownloadItem),
    DownloadRemoved(String),
    MediaChanged,
    /// A helper program was installed or updated.
    HelpersChanged,
    /// The last running download ended and nothing is queued.
    QueueFinished,
}

/// Callback invoked for every engine event.
pub type EventSink = Arc<dyn Fn(EngineEvent) + Send + Sync>;

/// Everything that can be specified about a new download.
#[derive(Debug, Clone, Default)]
pub struct AddRequest {
    pub url: String,
    pub filename: Option<String>,
    pub headers: HashMap<String, String>,
    pub cookie: Option<String>,
    pub referrer: Option<String>,
    /// Detected from the URL when absent.
    pub source: Option<DownloadSource>,
    /// yt-dlp quality key.
    pub quality: Option<String>,
    pub video: VideoOptions,
    /// Save here, bypassing folder rules.
    pub dir: Option<String>,
    /// Expected checksum, in any form [`hash::parse`] accepts.
    pub hash: Option<String>,
    pub mirrors: Vec<String>,
    pub priority: i8,
    pub torrent_files: Option<Vec<usize>>,
    /// Add without starting.
    pub paused: bool,
}

/// A currently-running transfer.
struct Running {
    control: Arc<Control>,
    progress: Arc<Progress>,
    limiter: Arc<Limiter>,
    /// True for downloads that report their own progress (yt-dlp, torrents)
    /// and must be skipped by the built-in speed ticker.
    external: bool,
    /// Resume was requested while a pause was still winding down.
    resume_after: bool,
}

#[derive(Default)]
struct Inner {
    /// Newest first.
    order: Vec<String>,
    items: HashMap<String, DownloadItem>,
    running: HashMap<String, Running>,
    media: Vec<MediaItem>,
    /// Torrents known to the BitTorrent session (running, paused or seeding).
    torrents: HashMap<String, Arc<librqbit::ManagedTorrent>>,
    /// Removed while still running: whether to delete their files once the
    /// transfer has let go of them.
    removed: HashMap<String, (DownloadItem, bool)>,
}

/// The cheaply-cloneable handle to the engine.
#[derive(Clone)]
pub struct Manager {
    client: Arc<Mutex<reqwest::Client>>,
    inner: Arc<Mutex<Inner>>,
    settings: Arc<Mutex<Settings>>,
    limiter: Arc<Limiter>,
    sink: EventSink,
    data_dir: PathBuf,
    /// Serialises writes of the state file.
    persist_lock: Arc<Mutex<()>>,
    /// Whether the schedule currently allows downloading.
    may_run: Arc<AtomicBool>,
    /// Runtime used to spawn transfer/ticker tasks; decouples the engine from
    /// whatever ambient runtime the caller happens to be on.
    rt: tokio::runtime::Handle,
    /// Lazily-created BitTorrent session (shared across all torrents).
    torrent_session: Arc<tokio::sync::Mutex<Option<torrent::TorrentSession>>>,
}

fn part_path(item: &DownloadItem) -> PathBuf {
    PathBuf::from(format!("{}{PART_SUFFIX}", item.save_path))
}

impl Manager {
    /// Create a manager, load persisted state, and start the progress ticker.
    ///
    /// `rt` is the tokio runtime handle the engine spawns its work onto.
    pub fn new(data_dir: PathBuf, rt: tokio::runtime::Handle, sink: EventSink) -> Self {
        std::fs::create_dir_all(&data_dir).ok();
        let settings: Settings = read_state(&data_dir.join("settings.json")).unwrap_or_default();
        let mut inner = Inner::default();
        for mut item in load_items(&data_dir) {
            // Nothing is running yet, whatever the file says.
            if item.state.is_active() || item.state == DownloadState::Queued {
                item.state = if settings.resume_on_startup {
                    DownloadState::Queued
                } else {
                    DownloadState::Paused
                };
            }
            item.speed = 0;
            item.upload_speed = 0;
            item.connections = 0;
            item.note = None;
            item.forced = false;
            inner.order.push(item.id.clone());
            inner.items.insert(item.id.clone(), item);
        }
        let client = download::build_client(&settings).unwrap_or_else(|e| {
            tracing::error!("{e}; using the system proxy");
            reqwest::Client::default()
        });
        let mgr = Manager {
            client: Arc::new(Mutex::new(client)),
            inner: Arc::new(Mutex::new(inner)),
            settings: Arc::new(Mutex::new(settings)),
            limiter: Default::default(),
            sink,
            data_dir,
            persist_lock: Default::default(),
            may_run: Arc::new(AtomicBool::new(true)),
            rt,
            torrent_session: Default::default(),
        };
        mgr.apply_schedule();
        mgr.spawn_ticker();
        mgr.spawn_folder_watch();
        mgr.pump();
        mgr
    }

    // ---- settings --------------------------------------------------------

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    /// Apply new settings. Returns an error (and changes nothing) if the
    /// proxy address is invalid.
    pub fn set_settings(&self, new: Settings) -> Result<(), String> {
        let old = self.settings();
        if new.proxy != old.proxy {
            *self.client.lock().unwrap() = download::build_client(&new)?;
        }
        *self.settings.lock().unwrap() = new.clone();
        if let Ok(json) = serde_json::to_vec_pretty(&new) {
            if let Err(e) = util::write_atomic(&self.data_dir.join("settings.json"), &json) {
                tracing::error!("couldn't save settings: {e}");
            }
        }
        if (old.torrent_download_limit, old.torrent_upload_limit)
            != (new.torrent_download_limit, new.torrent_upload_limit)
        {
            let mgr = self.clone();
            self.rt.spawn(async move {
                if let Some(s) = mgr.torrent_session.lock().await.as_ref() {
                    torrent::apply_limits(s, &mgr.settings());
                }
            });
        }
        self.apply_schedule();
        self.pump();
        Ok(())
    }

    fn client(&self) -> reqwest::Client {
        self.client.lock().unwrap().clone()
    }

    /// Bring speed limit and running downloads in line with the schedule.
    fn apply_schedule(&self) {
        let s = self.settings();
        let plan = sched::now(&s);
        self.limiter.set_rate(plan.limit.unwrap_or(s.speed_limit));
        if self.may_run.swap(plan.may_run, Ordering::SeqCst) == plan.may_run {
            return;
        }
        let mut changed = Vec::new();
        {
            let mut inner = self.inner.lock().unwrap();
            let Inner { items, running, .. } = &mut *inner;
            for item in items.values_mut().filter(|i| !i.forced) {
                if plan.may_run && item.auto_paused {
                    item.auto_paused = false;
                    if item.state == DownloadState::Paused {
                        item.state = DownloadState::Queued;
                        changed.push(item.id.clone());
                    }
                    if let Some(r) = running.get_mut(&item.id) {
                        r.resume_after = true;
                    }
                } else if !plan.may_run {
                    if let Some(r) = running.get(&item.id) {
                        item.auto_paused = true;
                        r.control.set(Signal::Pause);
                    }
                }
            }
        }
        for id in changed {
            self.emit_item(&id);
        }
        self.pump();
    }

    // ---- queries ---------------------------------------------------------

    /// A snapshot of every download in display order.
    pub fn list(&self) -> Vec<DownloadItem> {
        let inner = self.inner.lock().unwrap();
        inner.order.iter().filter_map(|id| inner.items.get(id).cloned()).collect()
    }

    pub fn media_list(&self) -> Vec<MediaItem> {
        self.inner.lock().unwrap().media.clone()
    }

    /// Number of transfers in progress.
    pub fn active_count(&self) -> usize {
        self.inner.lock().unwrap().running.len()
    }

    fn item(&self, id: &str) -> Option<DownloadItem> {
        self.inner.lock().unwrap().items.get(id).cloned()
    }

    /// Edit an item in place, then tell the UI.
    fn edit<R>(&self, id: &str, f: impl FnOnce(&mut DownloadItem) -> R) -> Option<R> {
        let r = {
            let mut inner = self.inner.lock().unwrap();
            inner.items.get_mut(id).map(f)
        };
        if r.is_some() {
            self.emit_item(id);
        }
        r
    }

    // ---- adding ----------------------------------------------------------

    /// Queue a new download and try to start it.
    pub fn add(
        &self,
        url: String,
        filename: Option<String>,
        headers: HashMap<String, String>,
        cookie: Option<String>,
        referrer: Option<String>,
    ) -> String {
        self.add_request(AddRequest {
            url,
            filename,
            headers,
            cookie,
            referrer,
            ..Default::default()
        })
    }

    /// Queue a BitTorrent download from a magnet link or `.torrent` file path.
    /// `only_files` restricts a multi-file torrent to selected file indices.
    pub fn add_torrent(&self, input: String, only_files: Option<Vec<usize>>) -> String {
        self.add_request(AddRequest {
            url: input,
            source: Some(DownloadSource::Torrent),
            torrent_files: only_files,
            ..Default::default()
        })
    }

    pub fn add_request(&self, req: AddRequest) -> String {
        let settings = self.settings();
        let url = req.url.trim().to_string();
        let hint = req.headers.get("__content_type").map(String::as_str);
        // Links from the browser say "http" by default; a streaming manifest
        // still needs yt-dlp.
        let source = match req.source {
            Some(DownloadSource::Http) | None => grab::detect_source(&url, hint),
            Some(s) => s,
        };
        let given = req.filename.filter(|n| !n.trim().is_empty());
        let mut item = DownloadItem {
            id: uuid::Uuid::new_v4().to_string(),
            source,
            quality: match source {
                DownloadSource::Ytdlp => req.quality.or_else(|| Some(settings.video_quality.clone())),
                _ => req.quality,
            },
            video: req.video,
            headers: req.headers,
            cookie: req.cookie.filter(|c| !c.is_empty()),
            referrer: req.referrer,
            created_at: util::now_millis(),
            expected_hash: req.hash.as_deref().and_then(hash::parse),
            mirrors: req.mirrors,
            priority: req.priority,
            torrent_files: req.torrent_files,
            name_fixed: given.is_some(),
            dir_fixed: req.dir.is_some(),
            state: if req.paused { DownloadState::Paused } else { DownloadState::Queued },
            ..Default::default()
        };
        let mut name = match (&given, source) {
            (Some(n), _) => util::sanitize_filename(n),
            (None, DownloadSource::Torrent) => torrent::display_name(&url),
            (None, _) => util::derive_filename(&url, None),
        };
        // Give yt-dlp downloads the extension that matches the chosen format.
        if source == DownloadSource::Ytdlp {
            name = media_name(&name, &item);
        }
        item.url = url;
        let dir = req
            .dir
            .map(PathBuf::from)
            .unwrap_or_else(|| target_dir(&settings, &item, &name));
        let id = item.id.clone();
        {
            let mut inner = self.inner.lock().unwrap();
            place(&inner, settings.if_exists == IfExists::Rename, &mut item, &dir, &name);
            inner.order.insert(0, id.clone());
            inner.items.insert(id.clone(), item);
        }
        self.emit_item(&id);
        self.persist();
        self.pump();
        id
    }

    /// Turn pasted text into checked links: finds URLs, expands `[01-20]`
    /// patterns, reads metalinks, and collects the files linked from pages.
    pub async fn grab_links(&self, text: String) -> Vec<grab::Link> {
        let urls = grab::extract_urls(&text)
            .iter()
            .flat_map(|u| grab::expand_pattern(u))
            .take(1000)
            .collect();
        grab::check_all(&self.client(), urls, None).await
    }

    // ---- control ---------------------------------------------------------

    pub fn pause(&self, id: &str) {
        let queued = {
            let mut inner = self.inner.lock().unwrap();
            let Inner { items, running, .. } = &mut *inner;
            if let Some(r) = running.get_mut(id) {
                r.resume_after = false;
                r.control.set(Signal::Pause);
            }
            match items.get_mut(id) {
                Some(i) => {
                    i.auto_paused = false;
                    i.forced = false;
                    let queued = i.state == DownloadState::Queued;
                    if queued {
                        i.state = DownloadState::Paused;
                    }
                    queued
                }
                None => false,
            }
        };
        if queued {
            self.emit_item(id);
            self.persist();
        }
    }

    /// Continue a paused or failed download from where it stopped.
    pub fn resume(&self, id: &str) {
        self.requeue(id, false);
    }

    /// Start now, ignoring the concurrency limits and the schedule.
    pub fn force_start(&self, id: &str) {
        self.requeue(id, true);
    }

    fn requeue(&self, id: &str, force: bool) {
        {
            let mut inner = self.inner.lock().unwrap();
            let Inner { items, running, .. } = &mut *inner;
            let Some(item) = items.get_mut(id) else { return };
            item.forced |= force;
            item.auto_paused = false;
            match item.state {
                DownloadState::Paused | DownloadState::Failed => {
                    item.state = DownloadState::Queued;
                    item.error = None;
                }
                DownloadState::Completed | DownloadState::Queued => {}
                _ => {
                    if let Some(r) = running.get_mut(id) {
                        r.resume_after = r.control.get() == Signal::Pause;
                    }
                }
            }
        }
        self.emit_item(id);
        self.pump();
    }

    /// Retry a failed download, keeping what was already transferred.
    pub fn retry(&self, id: &str) {
        self.resume(id);
    }

    /// Throw away the progress of a stopped download and start from zero.
    pub fn restart(&self, id: &str) {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.running.contains_key(id) {
                return;
            }
            let Some(item) = inner.items.get_mut(id) else { return };
            if item.source == DownloadSource::Torrent {
                return; // A torrent re-checks its data by itself.
            }
            std::fs::remove_file(part_path(item)).ok();
            reset_progress(item);
            item.error = None;
            item.hash_ok = None;
            item.state = DownloadState::Queued;
        }
        self.emit_item(id);
        self.pump();
    }

    pub fn pause_all(&self) {
        for item in self.list() {
            if !item.state.is_terminal() {
                self.pause(&item.id);
            }
        }
    }

    pub fn resume_all(&self) {
        // Oldest first, matching queue order.
        for item in self.list().iter().rev() {
            if item.state == DownloadState::Paused {
                self.resume(&item.id);
            }
        }
    }

    /// Drop finished downloads from the list; their files stay.
    pub fn clear_completed(&self) {
        for item in self.list() {
            if item.state == DownloadState::Completed {
                self.remove(&item.id, false);
            }
        }
    }

    pub fn set_priority(&self, id: &str, priority: i8) {
        self.edit(id, |i| i.priority = priority.clamp(-1, 1));
        self.persist();
    }

    /// Point a stopped download at a fresh link, keeping its progress. Useful
    /// when a temporary link has expired.
    pub fn set_url(&self, id: &str, url: &str) -> Result<(), String> {
        let url = url.trim().to_string();
        let source = grab::detect_source(&url, None);
        if url::Url::parse(&url).is_err() {
            return Err("That isn't a valid link".into());
        }
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.running.contains_key(id) {
                return Err("Pause the download first".into());
            }
            let item = inner.items.get_mut(id).ok_or("No such download")?;
            if item.source != source {
                return Err("The new link is of a different type".into());
            }
            if item.source == DownloadSource::Torrent {
                return Err("A torrent's link can't be changed".into());
            }
            item.url = url;
            // The new server's ETag may differ for the same file; its size is
            // still checked.
            item.validator = None;
        }
        self.emit_item(id);
        self.persist();
        Ok(())
    }

    /// Remove a download; optionally delete its partial or finished file.
    pub fn remove(&self, id: &str, delete_file: bool) {
        let idle = {
            let mut inner = self.inner.lock().unwrap();
            let Some(item) = inner.items.remove(id) else { return };
            inner.order.retain(|x| x != id);
            if let Some(r) = inner.running.get(id) {
                // Its driver cleans up after letting go of the file.
                r.control.set(Signal::Cancel);
                inner.removed.insert(id.to_string(), (item, delete_file));
                None
            } else {
                Some(item)
            }
        };
        if let Some(item) = idle {
            self.discard(item, delete_file);
        }
        self.emit(EngineEvent::DownloadRemoved(id.to_string()));
        self.persist();
        self.pump();
    }

    /// Clean up after a removed download that is no longer running.
    fn discard(&self, item: DownloadItem, delete_file: bool) {
        match item.source {
            DownloadSource::Torrent => {
                let handle = self.inner.lock().unwrap().torrents.remove(&item.id);
                let mgr = self.clone();
                self.rt.spawn(async move {
                    let saved = mgr.torrent_file(&item.id);
                    match handle {
                        Some(h) => {
                            if let Ok(s) = mgr.torrent_session().await {
                                if let Err(e) = s.delete(h.info_hash().into(), delete_file).await {
                                    tracing::warn!("removing torrent: {e:#}");
                                }
                            }
                        }
                        None if delete_file => {
                            if let (Ok(bytes), Some(dir)) =
                                (std::fs::read(&saved), &item.torrent_dir)
                            {
                                torrent::delete_files(&bytes, Path::new(dir), *dir == item.save_path);
                            }
                        }
                        None => {}
                    }
                    std::fs::remove_file(saved).ok();
                });
            }
            _ => {
                let path = PathBuf::from(&item.save_path);
                // A partial file is useless without its entry in the list.
                std::fs::remove_file(part_path(&item)).ok();
                if item.source == DownloadSource::Ytdlp && item.state != DownloadState::Completed {
                    ytdlp::remove_partials(&path);
                }
                // Until it completes, a file at the final path isn't ours.
                if delete_file && item.state == DownloadState::Completed {
                    self.delete_finished(&path);
                }
            }
        }
    }

    fn delete_finished(&self, path: &Path) {
        if self.settings().use_trash {
            #[allow(unused_mut)]
            let mut t = trash::TrashContext::new();
            // The default asks Finder to do it, which needs a permission.
            #[cfg(target_os = "macos")]
            {
                use trash::macos::{DeleteMethod, TrashContextExtMacos};
                t.set_delete_method(DeleteMethod::NsFileManager);
            }
            // Never fall back to deleting for good: that isn't what was asked.
            if let Err(e) = t.delete(path) {
                tracing::warn!("couldn't move {} to the Trash: {e}", path.display());
            }
        } else {
            std::fs::remove_file(path).ok();
        }
    }

    /// Limit one download's speed in bytes/sec (0 = no limit).
    pub fn set_speed_limit(&self, id: &str, rate: u64) {
        self.edit(id, |i| i.speed_limit = rate);
        {
            let mut inner = self.inner.lock().unwrap();
            let video = inner.items.get(id).is_some_and(|i| i.source == DownloadSource::Ytdlp);
            if let Some(r) = inner.running.get_mut(id) {
                r.limiter.set_rate(rate);
                if video {
                    // yt-dlp takes its limit at the start; it continues where
                    // it left off.
                    r.resume_after = true;
                    r.control.set(Signal::Pause);
                }
            }
        }
        self.persist();
    }

    // ---- videos ----------------------------------------------------------

    /// What a video page offers: qualities, subtitles, or a playlist's videos.
    pub async fn lookup_video(
        &self,
        url: &str,
        cookie: Option<String>,
    ) -> Result<ytdlp::VideoInfo, String> {
        let url = url.trim();
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err("That isn't a web address".into());
        }
        let s = self.settings();
        let opts = ytdlp::Options {
            proxy: s.proxy.clone(),
            cookies_browser: s.cookies_browser.clone(),
            cookie,
            ..Default::default()
        };
        let first = ytdlp::lookup(url, &opts).await;
        match &first {
            Err(e) if self.refresh_ytdlp_after(e).await => ytdlp::lookup(url, &opts).await,
            _ => first,
        }
    }

    /// Unpack the helpers shipped with the app, then keep yt-dlp current.
    pub fn spawn_helpers(&self) {
        let mgr = self.clone();
        self.rt.spawn(async move {
            helpers::install_bundled(|| mgr.emit(EngineEvent::HelpersChanged)).await;
            mgr.emit(EngineEvent::HelpersChanged);
            loop {
                if mgr.settings().auto_update_helpers && helpers::check_due() {
                    if let Err(e) = mgr.update_helpers().await {
                        tracing::info!("yt-dlp update check: {e}");
                    }
                }
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }
        });
    }

    /// Update yt-dlp now. Returns the new version, if there was one.
    pub async fn update_helpers(&self) -> Result<Option<String>, String> {
        let r = helpers::update_ytdlp(&self.client()).await;
        if let Ok(Some(_)) = r {
            self.emit(EngineEvent::HelpersChanged);
        }
        r
    }

    /// After an error that suggests yt-dlp is out of date: was a newer one
    /// found, so that trying again makes sense?
    async fn refresh_ytdlp_after(&self, error: &str) -> bool {
        self.settings().auto_update_helpers
            && ytdlp::looks_outdated(error)
            && matches!(self.update_helpers().await, Ok(Some(_)))
    }

    // ---- torrents --------------------------------------------------------

    /// Resolve a torrent's file list *without* downloading it, so the UI can
    /// let the user choose which files to grab. For magnets this fetches
    /// metadata from peers (may take a few seconds).
    pub async fn list_torrent_files(&self, input: String) -> anyhow::Result<torrent::TorrentInfo> {
        let session = self.torrent_session().await?;
        let add = torrent::build_add_torrent(&input).await?;
        let resolve = torrent::resolve(&session, add, None);
        let list = tokio::time::timeout(Duration::from_secs(60), resolve)
            .await
            .map_err(|_| anyhow::anyhow!("timed out fetching torrent metadata"))??;
        let mut info = torrent::info_from_list(&list);
        if info.name.trim().is_empty() {
            info.name = torrent::display_name(&input);
        }
        Ok(info)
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

    /// Where a torrent's metadata is kept, so resuming needs neither the
    /// original `.torrent` file nor peers to resolve a magnet link again.
    fn torrent_file(&self, id: &str) -> PathBuf {
        self.data_dir.join("torrents").join(format!("{id}.torrent"))
    }

    // ---- browser bridge --------------------------------------------------

    pub fn add_detected_media(&self, media: MediaItem) {
        {
            let mut inner = self.inner.lock().unwrap();
            if let Some(existing) = inner.media.iter_mut().find(|m| m.url == media.url) {
                // Sign-ins change; the newest cookies are the ones that work.
                if media.cookie.as_deref().is_some_and(|c| !c.is_empty()) {
                    existing.cookie = media.cookie.clone();
                }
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

    /// Queue a video page under its title.
    pub fn add_video(
        &self,
        url: String,
        title: &str,
        quality: Option<String>,
        video: VideoOptions,
        cookie: Option<String>,
        dir: Option<String>,
    ) -> String {
        let name = util::sanitize_filename(title);
        self.add_request(AddRequest {
            url,
            // The extension is swapped for the chosen format's.
            filename: Some(format!("{name}.mp4")),
            source: Some(DownloadSource::Ytdlp),
            quality,
            video,
            cookie,
            dir,
            ..Default::default()
        })
    }

    pub fn grab_media(&self, vid: &str, quality: Option<String>, video: VideoOptions) {
        let media = {
            let inner = self.inner.lock().unwrap();
            inner.media.iter().find(|m| m.id == vid).cloned()
        };
        if let Some(m) = media {
            self.add_request(AddRequest {
                url: m.url,
                filename: Some(m.file),
                headers: m.headers,
                cookie: m.cookie,
                referrer: m.page_url,
                source: Some(m.source),
                quality,
                video,
                ..Default::default()
            });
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

    // ---- scheduling ------------------------------------------------------

    /// Start queued downloads until a limit is reached.
    fn pump(&self) {
        while let Some(id) = self.next_queued() {
            self.start(id);
        }
    }

    /// The next download to start: forced ones, then by priority, then age.
    fn next_queued(&self) -> Option<String> {
        let s = self.settings();
        let may_run = self.may_run.load(Ordering::SeqCst);
        let inner = self.inner.lock().unwrap();
        let regular = inner
            .running
            .keys()
            .filter(|id| inner.items.get(*id).is_some_and(|i| !i.forced))
            .count();
        let full = regular >= s.max_concurrent.max(1);
        let host_full = |i: &DownloadItem| {
            let host = util::host_of(&i.url);
            s.max_per_host > 0
                && host.is_some()
                && inner
                    .running
                    .keys()
                    .filter_map(|id| inner.items.get(id))
                    .filter(|r| util::host_of(&r.url) == host)
                    .count()
                    >= s.max_per_host
        };
        inner
            .order
            .iter()
            .rev()
            .filter_map(|id| inner.items.get(id))
            .filter(|i| i.state == DownloadState::Queued && !inner.running.contains_key(&i.id))
            .filter(|i| i.forced || (may_run && !full && !host_full(i)))
            // `max_by_key` keeps the last of equals; reverse to keep the oldest.
            .rev()
            .max_by_key(|i| (i.forced, i.priority))
            .map(|i| i.id.clone())
    }

    fn start(&self, id: String) {
        let control: Arc<Control> = Default::default();
        let progress: Arc<Progress> = Default::default();
        let limiter: Arc<Limiter> = Default::default();
        let source = {
            let mut inner = self.inner.lock().unwrap();
            let Some(item) = inner.items.get_mut(&id) else { return };
            item.state = DownloadState::Connecting;
            item.speed = 0;
            let source = item.source;
            limiter.set_rate(item.speed_limit);
            inner.running.insert(
                id.clone(),
                Running {
                    control: control.clone(),
                    progress: progress.clone(),
                    limiter: limiter.clone(),
                    external: source != DownloadSource::Http,
                    resume_after: false,
                },
            );
            source
        };
        self.emit_item(&id);

        let mgr = self.clone();
        self.rt.spawn(async move {
            let outcome = match source {
                DownloadSource::Ytdlp => mgr.drive_ytdlp(&id, &control).await,
                DownloadSource::Torrent => mgr.drive_torrent(&id, &control).await,
                DownloadSource::Http => mgr.drive_http(&id, &control, &progress, &limiter).await,
            };
            mgr.settle(&id, outcome, &progress);
        });
    }

    /// Record how a transfer ended and free its slot.
    fn settle(&self, id: &str, outcome: RunOutcome, progress: &Progress) {
        let (gone, resumed) = {
            let mut inner = self.inner.lock().unwrap();
            let resume = inner.running.remove(id).is_some_and(|r| r.resume_after);
            match inner.items.get_mut(id) {
                None => (inner.removed.remove(id), false),
                Some(item) => {
                    item.speed = 0;
                    item.upload_speed = 0;
                    item.connections = 0;
                    item.note = None;
                    if item.source == DownloadSource::Http && outcome != RunOutcome::Completed {
                        // A stream without ranges keeps no resume state: the
                        // next attempt has to start over.
                        let segs = progress.segments();
                        if !segs.is_empty() {
                            item.segments = segs;
                            item.downloaded = progress.done();
                        }
                    }
                    let mut resumed = false;
                    match &outcome {
                        RunOutcome::Completed => {
                            item.state = DownloadState::Completed;
                            item.segments.clear();
                            item.error = None;
                        }
                        RunOutcome::Failed(e) => {
                            tracing::warn!("{} failed: {e}", item.filename);
                            item.state = DownloadState::Failed;
                            item.error = Some(e.clone());
                        }
                        _ if resume => {
                            item.state = DownloadState::Queued;
                            resumed = true;
                        }
                        _ => item.state = DownloadState::Paused,
                    }
                    if !resumed {
                        item.forced = false;
                    }
                    (None, resumed)
                }
            }
        };
        if let Some((item, delete)) = gone {
            self.discard(item, delete);
        }
        self.emit_item(id);
        self.persist();
        if outcome == RunOutcome::Completed {
            self.after_completion(id);
        }
        self.pump();
        let idle = {
            let inner = self.inner.lock().unwrap();
            inner.running.is_empty()
                && !inner.items.values().any(|i| i.state == DownloadState::Queued || i.auto_paused)
        };
        // Stopping the last download by hand isn't "finished".
        let ended = matches!(outcome, RunOutcome::Completed | RunOutcome::Failed(_));
        if idle && ended && !resumed {
            self.emit(EngineEvent::QueueFinished);
        }
    }

    // ---- HTTP & FTP ------------------------------------------------------

    /// Probe, transfer, verify and finalise one direct download, falling back
    /// to its mirrors.
    async fn drive_http(
        &self,
        id: &str,
        control: &Arc<Control>,
        progress: &Arc<Progress>,
        own_limiter: &Arc<Limiter>,
    ) -> RunOutcome {
        let mut tried = 0;
        loop {
            let out = self.transfer(id, control, progress, own_limiter).await;
            let RunOutcome::Failed(e) = &out else { return out };
            // Move on to the next mirror; the failed URL goes to the back.
            let next = self.edit(id, |i| {
                if tried >= i.mirrors.len() {
                    return false;
                }
                let url = i.mirrors.remove(0);
                let old = std::mem::replace(&mut i.url, url);
                i.mirrors.push(old);
                i.validator = None;
                let segs = progress.segments();
                if !segs.is_empty() {
                    i.segments = segs;
                }
                true
            });
            if next != Some(true) {
                return out;
            }
            tracing::info!("trying the next mirror after: {e}");
            tried += 1;
        }
    }

    async fn transfer(
        &self,
        id: &str,
        control: &Arc<Control>,
        progress: &Arc<Progress>,
        own_limiter: &Arc<Limiter>,
    ) -> RunOutcome {
        let mut restarts = 0;
        let mut single = false;
        let mut hash_retried = false;
        loop {
            let Some(mut item) = self.item(id) else { return RunOutcome::Cancelled };
            let settings = self.settings();
            let is_ftp = item.url.to_ascii_lowercase().starts_with("ftp://");
            let stall = Duration::from_secs(settings.stall_timeout_secs.max(1));
            let headers =
                download::to_header_map(&item.headers, item.cookie.as_deref(), item.referrer.as_deref());

            // Resume only if the partial file is still the one we wrote.
            let part_len = std::fs::metadata(part_path(&item)).map(|m| m.len()).ok();
            let intact = if is_ftp {
                part_len.is_some_and(|l| l >= item.segments.iter().map(|s| s.downloaded).sum())
            } else {
                part_len == Some(item.total_size)
            };
            if !item.segments.is_empty() && !intact {
                self.edit(id, reset_progress);
                continue;
            }
            let mut modified = None;
            if item.segments.is_empty() {
                let probed = self
                    .probe(&item.url, &headers, is_ftp, &settings, control, progress)
                    .await;
                let p = match probed {
                    Ok(p) => p,
                    Err(out) => return out,
                };
                modified = p.modified;
                if let Err(e) = self.accept_probe(id, p, &settings) {
                    return RunOutcome::Failed(e);
                }
                item = match self.item(id) {
                    Some(i) => i,
                    None => return RunOutcome::Cancelled,
                };
                if item.source == DownloadSource::Ytdlp {
                    return self.drive_ytdlp(id, control).await;
                }
            }
            if let Err(e) = self.check_disk_space(&item, &settings) {
                return RunOutcome::Failed(e);
            }

            let ranged = item.resumable && item.total_size > 0 && !single;
            let total = ranged.then_some(item.total_size);
            let n = if is_ftp { 1 } else { settings.max_connections };
            progress.plan(total, n, &item.segments);
            self.edit(id, |i| {
                i.state = DownloadState::Downloading;
                i.segments = progress.segments();
            });

            let job = Arc::new(Job {
                client: self.client(),
                url: item.url.clone(),
                headers,
                part_path: part_path(&item),
                total,
                validator: item.validator.clone().filter(|_| restarts < 2),
                connections: n,
                max_retries: settings.max_retries,
                retry_delay: Duration::from_secs(settings.retry_delay_secs),
                stall,
                progress: progress.clone(),
                control: control.clone(),
                limiter: self.limiter.clone(),
                own_limiter: own_limiter.clone(),
            });
            let out = if is_ftp { ftp::run(job).await } else { download::run(job).await };
            match out {
                RunOutcome::Completed => {}
                RunOutcome::Changed | RunOutcome::NoRanges => {
                    tracing::info!("{}: restarting ({out:?})", item.filename);
                    single |= out == RunOutcome::NoRanges || restarts >= 2;
                    restarts += 1;
                    progress.plan(None, 1, &[]);
                    self.edit(id, reset_progress);
                    continue;
                }
                other => return other,
            }

            // Verify before the file gets its final name.
            if let Some(want) = item.expected_hash.clone().filter(|_| settings.verify_hash) {
                self.edit(id, |i| {
                    i.state = DownloadState::Assembling;
                    i.note = Some("Verifying checksum…".into());
                });
                let (path, algo) = (part_path(&item), want.split(':').next().unwrap_or("").to_string());
                let got = tokio::task::spawn_blocking(move || hash::file_digest(&path, &algo)).await;
                let ok = matches!(&got, Ok(Ok(g)) if *g == want);
                self.edit(id, |i| i.hash_ok = Some(ok));
                if !ok {
                    progress.plan(None, 1, &[]);
                    std::fs::remove_file(part_path(&item)).ok();
                    self.edit(id, reset_progress);
                    if hash_retried {
                        return RunOutcome::Failed("Checksum mismatch: the file is damaged or not the expected one".into());
                    }
                    hash_retried = true;
                    continue;
                }
            }
            return match self.finalize(id, &settings, modified) {
                Ok(()) => RunOutcome::Completed,
                Err(e) => RunOutcome::Failed(e),
            };
        }
    }

    /// Probe with the same retry policy as the transfer itself.
    async fn probe(
        &self,
        url: &str,
        headers: &reqwest::header::HeaderMap,
        is_ftp: bool,
        s: &Settings,
        control: &Control,
        progress: &Progress,
    ) -> Result<download::Probe, RunOutcome> {
        let client = self.client();
        let timeout = Duration::from_secs(s.stall_timeout_secs.max(1));
        let mut failures = 0;
        loop {
            let attempt = async {
                if is_ftp {
                    let size = ftp::probe(url, timeout).await?;
                    Ok(download::Probe { size, resumable: size.is_some(), ..Default::default() })
                } else {
                    download::probe(&client, url, headers, timeout).await
                }
            };
            let fail = tokio::select! {
                sig = control.stopped() => return Err(sig.into()),
                r = attempt => match r {
                    Ok(p) => {
                        progress.set_note(None);
                        return Ok(p);
                    }
                    Err(f) => f,
                }
            };
            failures += 1;
            if !fail.retry || failures > s.max_retries {
                progress.set_note(None);
                return Err(RunOutcome::Failed(fail.message));
            }
            let wait = fail.wait.unwrap_or_else(|| {
                download::backoff(Duration::from_secs(s.retry_delay_secs), failures)
            });
            progress.set_note(Some(download::retry_note(&fail.message, wait, failures, s.max_retries)));
            if let Some(sig) = control.sleep(wait).await {
                return Err(sig.into());
            }
        }
    }

    /// Store what the probe learned: size, name, folder, checksum.
    fn accept_probe(&self, id: &str, p: download::Probe, s: &Settings) -> Result<(), String> {
        let mime = p.content_type.clone().unwrap_or_default();
        {
            let mut inner = self.inner.lock().unwrap();
            let Some(mut item) = inner.items.get(id).cloned() else { return Ok(()) };
            let mut name = item.filename.clone();
            if !item.name_fixed {
                if let Some(n) = &p.filename {
                    name = util::sanitize_filename(n);
                } else if util::split_ext(&name).1.is_empty() {
                    if let Some(ext) = util::ext_for_mime(&mime) {
                        name = format!("{name}.{ext}");
                    }
                }
            }
            if grab::detect_source(&item.url, Some(&mime)) == DownloadSource::Ytdlp {
                // A streaming manifest hiding behind an ordinary link.
                item.source = DownloadSource::Ytdlp;
                name = media_name(&name, &item);
            } else if mime.starts_with("text/html") && p.filename.is_none() {
                let kind = DownloadKind::from_filename(&name);
                if !matches!(kind, DownloadKind::File | DownloadKind::Other | DownloadKind::Document) {
                    return Err("The server sent a web page instead of the file. The link may have \
                                expired or need a login"
                        .into());
                }
            }
            item.total_size = p.size.unwrap_or(0);
            item.resumable = p.resumable;
            item.validator = p.validator;
            if item.expected_hash.is_none() {
                item.expected_hash = p.hash;
            }
            let dir = if item.dir_fixed {
                Path::new(&item.save_path).parent().map(Path::to_path_buf).unwrap_or_default()
            } else {
                target_dir(s, &item, &name)
            };
            if s.if_exists == IfExists::Skip && dir.join(&name).exists() {
                return Err(format!("Skipped: {name} already exists"));
            }
            place(&inner, s.if_exists == IfExists::Rename, &mut item, &dir, &name);
            if item.source == DownloadSource::Ytdlp {
                if let Some(r) = inner.running.get_mut(id) {
                    r.external = true;
                }
            }
            inner.items.insert(id.to_string(), item);
        }
        self.emit_item(id);
        Ok(())
    }

    /// Make sure this download, and the others running, will fit.
    fn check_disk_space(&self, item: &DownloadItem, s: &Settings) -> Result<(), String> {
        let path = Path::new(&item.save_path);
        let Some(free) = util::free_space(path) else { return Ok(()) };
        let left = |i: &DownloadItem| i.total_size.saturating_sub(i.downloaded);
        let others: u64 = {
            let inner = self.inner.lock().unwrap();
            inner
                .running
                .keys()
                .filter(|id| **id != item.id)
                .filter_map(|id| inner.items.get(id))
                .filter(|i| util::same_volume(Path::new(&i.save_path), path))
                .map(left)
                .sum()
        };
        let need = left(item) + others + (s.min_free_space_mb << 20);
        if need > free {
            return Err(format!(
                "Not enough disk space: {} needed, {} free",
                util::human_bytes(need),
                util::human_bytes(free)
            ));
        }
        Ok(())
    }

    /// Move the finished part file into place.
    fn finalize(
        &self,
        id: &str,
        s: &Settings,
        modified: Option<std::time::SystemTime>,
    ) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        let Some(mut item) = inner.items.get(id).cloned() else {
            return Ok(()); // Removed meanwhile; `settle` cleans up.
        };
        let part = part_path(&item);
        let len = std::fs::metadata(&part).map_err(|e| format!("The partial file is gone: {e}"))?.len();
        // Something else may have taken the name since we started.
        let path = PathBuf::from(&item.save_path);
        if s.if_exists != IfExists::Overwrite && path.exists() {
            let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
            let name = item.filename.clone();
            place(&inner, true, &mut item, &dir, &name);
        }
        std::fs::rename(&part, &item.save_path)
            .map_err(|e| format!("Couldn't move the finished file into place: {e}"))?;
        if let Some(t) = modified.filter(|_| s.keep_server_date) {
            std::fs::File::options()
                .write(true)
                .open(&item.save_path)
                .and_then(|f| f.set_modified(t))
                .ok();
        }
        item.total_size = len;
        item.downloaded = len;
        item.segments.clear();
        inner.items.insert(id.to_string(), item);
        Ok(())
    }

    // ---- after completion ------------------------------------------------

    fn after_completion(&self, id: &str) {
        let s = self.settings();
        let Some(item) = self.item(id) else { return };
        let set = if s.auto_extract { self.ready_archive(&item) } else { None };
        let Some((first, parts)) = set else {
            if s.remove_completed {
                self.remove(id, false);
            }
            return;
        };
        let mgr = self.clone();
        self.rt.spawn(async move {
            mgr.edit(&first.id, |i| i.note = Some("Extracting…".into()));
            let res = extract::extract(Path::new(&first.save_path), &s.archive_passwords).await;
            let note = match &res {
                Ok(to) => {
                    if s.delete_archive_after_extract {
                        for p in &parts {
                            std::fs::remove_file(&p.save_path).ok();
                        }
                    }
                    format!("Extracted to {}", to.file_name().unwrap_or_default().to_string_lossy())
                }
                Err(e) => format!("Couldn't extract: {e}"),
            };
            mgr.edit(&first.id, |i| {
                i.note = Some(note);
                if let (Ok(to), true) = (&res, s.delete_archive_after_extract) {
                    // "Open" should lead to what's left.
                    i.save_path = to.to_string_lossy().to_string();
                }
            });
            if res.is_ok() && s.remove_completed {
                for p in &parts {
                    mgr.remove(&p.id, false);
                }
            }
            mgr.persist();
        });
    }

    /// If `item` completes an archive, return its first part and all parts.
    fn ready_archive(&self, item: &DownloadItem) -> Option<(DownloadItem, Vec<DownloadItem>)> {
        let part = extract::part_of(&item.filename)?;
        let dir = Path::new(&item.save_path).parent();
        let parts: Vec<DownloadItem> = self
            .list()
            .into_iter()
            .filter(|i| {
                i.id == item.id
                    || (Path::new(&i.save_path).parent() == dir
                        && extract::part_of(&i.filename)
                            .is_some_and(|p| p.set == part.set && (p.multi || part.multi)))
            })
            .collect();
        if parts.iter().any(|i| i.state != DownloadState::Completed) {
            return None;
        }
        let first = parts
            .iter()
            .find(|i| extract::part_of(&i.filename).is_some_and(|p| p.first))?
            .clone();
        Some((first, parts))
    }

    // ---- yt-dlp ----------------------------------------------------------

    /// Driver for yt-dlp-backed downloads (YouTube and other streaming sites).
    async fn drive_ytdlp(&self, id: &str, control: &Arc<Control>) -> RunOutcome {
        if !helpers::is_ready() {
            self.edit(id, |i| i.note = Some("Setting up the video tools (first launch only)…".into()));
            self.emit_item(id);
            tokio::select! {
                _ = helpers::ready() => {}
                s = control.stopped() => return s.into(),
            }
            self.edit(id, |i| i.note = None);
            self.emit_item(id);
        }
        let (mut failures, mut updated) = (0, false);
        loop {
            let outcome = self.run_ytdlp(id, control).await;
            let RunOutcome::Failed(e) = &outcome else { return outcome };
            if !updated && self.refresh_ytdlp_after(e).await {
                updated = true;
                continue;
            }
            let s = self.settings();
            if failures >= s.max_retries || !ytdlp::is_transient(e) {
                return outcome;
            }
            let wait = Duration::from_secs((s.retry_delay_secs << failures.min(5)).min(60));
            failures += 1;
            self.edit(id, |i| i.note = Some(format!("Connection lost, trying again in {} s", wait.as_secs())));
            self.emit_item(id);
            if let Some(s) = control.sleep(wait).await {
                return s.into();
            }
            self.edit(id, |i| i.note = None);
        }
    }

    async fn run_ytdlp(&self, id: &str, control: &Arc<Control>) -> RunOutcome {
        self.edit(id, |it| {
            it.state = DownloadState::Connecting;
            it.resumable = true;
            it.kind = DownloadKind::from_filename(&it.filename);
        });
        let Some(item) = self.item(id) else { return RunOutcome::Cancelled };
        let s = self.settings();
        let out_path = PathBuf::from(&item.save_path);
        let quality = item.quality.clone().unwrap_or_else(|| "best".into());
        let header = |name: &str| {
            item.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.clone())
        };
        let opts = ytdlp::Options {
            concurrency: s.max_connections,
            limit: match (self.limiter.rate(), item.speed_limit) {
                (0, own) => own,
                (all, 0) => all,
                (all, own) => all.min(own),
            },
            referrer: item.referrer.clone().or_else(|| header("referer")),
            user_agent: header("user-agent"),
            cookie: item.cookie.clone().or_else(|| header("cookie")),
            proxy: s.proxy.clone(),
            overwrite: s.if_exists == IfExists::Overwrite,
            retries: s.max_retries,
            cookies_browser: s.cookies_browser.clone(),
            video: item.video.clone(),
        };
        let mgr = self.clone();
        let id_cb = id.to_string();
        let mut last_emit: Option<Instant> = None;

        let (outcome, produced) =
            ytdlp::run(&item.url, &out_path, &quality, &opts, control.clone(), move |p| {
                {
                    let mut inner = mgr.inner.lock().unwrap();
                    let Some(it) = inner.items.get_mut(&id_cb) else { return };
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
                }
                if p.merging || last_emit.map_or(true, |t| t.elapsed() >= Duration::from_millis(400)) {
                    last_emit = Some(Instant::now());
                    mgr.emit_item(&id_cb);
                }
            })
            .await;

        if outcome != RunOutcome::Completed {
            return outcome;
        }
        // Trust yt-dlp's reported output path; fall back to the guessed path
        // or a stem search only if needed.
        let actual = produced
            .filter(|p| p.exists())
            .or_else(|| out_path.exists().then(|| out_path.clone()))
            .or_else(|| find_produced(&out_path));
        let Some(p) = actual else {
            return RunOutcome::Failed("yt-dlp finished but produced no file".into());
        };
        self.edit(id, |it| {
            it.save_path = p.to_string_lossy().to_string();
            it.filename = p.file_name().unwrap_or_default().to_string_lossy().to_string();
            it.kind = DownloadKind::from_filename(&it.filename);
            if let Ok(meta) = std::fs::metadata(&p) {
                it.total_size = meta.len();
                it.downloaded = meta.len();
            }
        });
        RunOutcome::Completed
    }

    // ---- torrent driver --------------------------------------------------

    /// Driver for BitTorrent downloads (magnet links and `.torrent` files).
    async fn drive_torrent(&self, id: &str, control: &Arc<Control>) -> RunOutcome {
        // Reading metadata from peers can take minutes; stay responsive.
        let opened = tokio::select! {
            s = control.stopped() => return s.into(),
            r = self.open_torrent(id) => r,
        };
        let (session, handle) = match opened {
            Ok(v) => v,
            Err(e) => return RunOutcome::Failed(format!("{e:#}")),
        };

        let mut prev: Option<(u64, u64, Instant)> = None;
        loop {
            match control.get() {
                Signal::Pause => {
                    self.pause_torrent(id, session, handle);
                    return RunOutcome::Paused;
                }
                // `discard` takes it out of the session.
                Signal::Cancel => return RunOutcome::Cancelled,
                Signal::Run => {}
            }
            let stats = handle.stats();
            let now = Instant::now();
            // No rate until there are two samples, or a resumed torrent shows
            // everything it already had as one huge spike.
            let checking = matches!(stats.state, librqbit::TorrentStatsState::Initializing);
            let (down, up) = match prev.filter(|_| !checking) {
                Some((d, u, t)) => {
                    let dt = now.duration_since(t).as_secs_f64().max(0.001);
                    (
                        (stats.progress_bytes.saturating_sub(d) as f64 / dt) as u64,
                        (stats.uploaded_bytes.saturating_sub(u) as f64 / dt) as u64,
                    )
                }
                None => (0, 0),
            };
            prev = (!checking).then_some((stats.progress_bytes, stats.uploaded_bytes, now));
            self.edit(id, |it| {
                it.total_size = stats.total_bytes;
                if !checking {
                    it.downloaded = stats.progress_bytes;
                }
                it.uploaded = stats.uploaded_bytes;
                it.peers =
                    stats.live.as_ref().map_or(0, |l| l.snapshot.peer_stats.live as u32);
                it.speed = down;
                it.upload_speed = up;
                it.note = checking.then(|| "Checking existing files…".to_string());
                it.state = if checking {
                    DownloadState::Connecting
                } else {
                    DownloadState::Downloading
                };
            });
            if stats.finished {
                // With a file selection, only the selected bytes were fetched.
                self.edit(id, |it| {
                    if it.torrent_files.is_none() {
                        it.downloaded = it.total_size;
                    } else {
                        it.total_size = it.downloaded;
                    }
                });
                if !self.settings().torrent_seeding {
                    self.pause_torrent(id, session, handle);
                }
                return RunOutcome::Completed;
            }
            if matches!(stats.state, librqbit::TorrentStatsState::Error) {
                return RunOutcome::Failed(stats.error.unwrap_or_else(|| "Torrent error".into()));
            }
            tokio::select! {
                _ = control.stopped() => {}
                _ = tokio::time::sleep(Duration::from_millis(700)) => {}
            }
        }
    }

    /// Get a torrent running: wake it if the session has it, add it if not.
    async fn open_torrent(
        &self,
        id: &str,
    ) -> anyhow::Result<(torrent::TorrentSession, Arc<librqbit::ManagedTorrent>)> {
        let session = self.torrent_session().await?;
        let known = self.inner.lock().unwrap().torrents.get(id).cloned();
        if let Some(h) = known {
            let usable = !matches!(h.stats().state, librqbit::TorrentStatsState::Error);
            if usable && (!h.is_paused() || session.unpause(&h).await.is_ok()) {
                return Ok((session, h));
            }
            // Broken: drop it from the session and add it afresh.
            session.delete(h.info_hash().into(), false).await.ok();
            self.inner.lock().unwrap().torrents.remove(id);
        }

        let item = self.item(id).ok_or_else(|| anyhow::anyhow!("removed"))?;
        let saved = self.torrent_file(id);
        let add = match std::fs::read(&saved) {
            Ok(bytes) => librqbit::AddTorrent::from_bytes(bytes),
            Err(_) => torrent::build_add_torrent(&item.url).await?,
        };
        let base = Path::new(&item.save_path).parent().map(Path::to_path_buf).unwrap_or_default();
        let list = torrent::resolve(&session, add, Some(&base)).await?;

        // Multi-file torrents get their own folder. Torrents started by older
        // versions put the files straight into the download folder; moving
        // those would mean downloading them again.
        let info = torrent::info_from_list(&list);
        let legacy = item.torrent_dir.is_none() && item.downloaded > 0;
        let name = util::sanitize_filename(if info.name.trim().is_empty() {
            &item.filename
        } else {
            &info.name
        });
        let multi = list.info.files.is_some();
        let dir = match &item.torrent_dir {
            Some(d) => PathBuf::from(d),
            None if multi && !legacy => base.join(&name),
            None => base.clone(),
        };
        if let Some(p) = saved.parent() {
            std::fs::create_dir_all(p)?;
        }
        util::write_atomic(&saved, &list.torrent_bytes)?;
        let duplicate = {
            let inner = self.inner.lock().unwrap();
            inner.torrents.values().any(|t| t.info_hash() == list.info_hash)
        };
        anyhow::ensure!(!duplicate, "This torrent is already in the list");

        let opts = librqbit::AddTorrentOptions {
            output_folder: Some(dir.to_string_lossy().to_string()),
            overwrite: true,
            only_files: item.torrent_files.clone(),
            initial_peers: Some(list.seen_peers),
            trackers: Some(torrent::magnet_trackers(&item.url)),
            ..Default::default()
        };
        let handle = session
            .add_torrent(librqbit::AddTorrent::from_bytes(list.torrent_bytes), Some(opts))
            .await?
            .into_handle()
            .ok_or_else(|| anyhow::anyhow!("could not add torrent"))?;
        {
            let mut inner = self.inner.lock().unwrap();
            inner.torrents.insert(id.to_string(), handle.clone());
        }
        self.edit(id, |it| {
            it.kind = DownloadKind::from_filename(&name);
            it.filename = name.clone();
            let path = if multi && !legacy { dir.clone() } else { dir.join(&name) };
            it.save_path = path.to_string_lossy().to_string();
            it.torrent_dir = Some(dir.to_string_lossy().to_string());
        });
        self.persist();
        Ok((session, handle))
    }

    /// Pause a torrent in the session. One that is still checking its files
    /// can't be paused yet, so wait for that in the background.
    fn pause_torrent(
        &self,
        id: &str,
        session: torrent::TorrentSession,
        handle: Arc<librqbit::ManagedTorrent>,
    ) {
        let (mgr, id) = (self.clone(), id.to_string());
        self.rt.spawn(async move {
            if session.pause(&handle).await.is_ok() || handle.is_paused() {
                return;
            }
            if handle.wait_until_initialized().await.is_err() {
                return;
            }
            let resumed = mgr.inner.lock().unwrap().running.contains_key(&id);
            if !resumed {
                session.pause(&handle).await.ok();
            }
        });
    }

    // ---- background loops ------------------------------------------------

    /// Compute speed, push progress, follow the schedule, persist.
    fn spawn_ticker(&self) {
        let mgr = self.clone();
        self.rt.spawn(async move {
            let mut last: HashMap<String, (u64, Instant, f64)> = HashMap::new();
            let mut ticks: u64 = 0;
            loop {
                tokio::time::sleep(Duration::from_millis(700)).await;
                ticks += 1;
                let mut updates: Vec<DownloadItem> = Vec::new();
                let busy = {
                    let mut inner = mgr.inner.lock().unwrap();
                    let Inner { items, running, .. } = &mut *inner;
                    for (id, r) in running.iter().filter(|(_, r)| !r.external) {
                        let Some(item) = items.get_mut(id) else { continue };
                        item.connections = r.progress.active.load(Ordering::Relaxed) as u32;
                        if item.state != DownloadState::Assembling {
                            item.note = r.progress.note.lock().unwrap().clone();
                        }
                        if item.state == DownloadState::Downloading {
                            let got = r.progress.received.load(Ordering::Relaxed);
                            let now = Instant::now();
                            let (prev, t, ema) = last.get(id).copied().unwrap_or((got, now, -1.0));
                            let dt = now.duration_since(t).as_secs_f64();
                            let rate = if dt > 0.0 { got.saturating_sub(prev) as f64 / dt } else { 0.0 };
                            // Smooth the display, starting from the first sample.
                            let ema = if dt == 0.0 {
                                -1.0
                            } else if ema < 0.0 {
                                rate
                            } else {
                                ema * 0.6 + rate * 0.4
                            };
                            last.insert(id.clone(), (got, now, ema));
                            item.speed = ema.max(0.0) as u64;
                            item.downloaded = r.progress.done();
                            item.segments = r.progress.segments();
                        }
                        updates.push(item.clone());
                    }
                    last.retain(|id, _| running.contains_key(id));
                    !running.is_empty()
                };
                for item in updates {
                    mgr.emit(EngineEvent::DownloadUpdated(item));
                }
                if ticks % 7 == 0 {
                    if busy {
                        mgr.persist();
                    }
                    mgr.apply_schedule();
                }
            }
        });
    }

    /// Pick up .torrent, metalink and link-list files dropped in a folder.
    fn spawn_folder_watch(&self) {
        let mgr = self.clone();
        self.rt.spawn(async move {
            let mut sizes: HashMap<PathBuf, u64> = HashMap::new();
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                let dir = mgr.settings().watch_folder;
                if dir.trim().is_empty() {
                    sizes.clear();
                    continue;
                }
                let mut seen = HashSet::new();
                for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                    let path = e.path();
                    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
                    if !matches!(ext.as_str(), "torrent" | "metalink" | "meta4" | "txt") {
                        continue;
                    }
                    let Ok(len) = e.metadata().map(|m| m.len()) else { continue };
                    seen.insert(path.clone());
                    // Wait until it has stopped growing.
                    if sizes.insert(path.clone(), len) != Some(len) || len == 0 {
                        continue;
                    }
                    let done = PathBuf::from(format!("{}.added", path.display()));
                    match mgr.import_file(&path) {
                        // Renamed so it's added only once.
                        Ok(_) => {
                            let done = util::unique_path(
                                Path::new(&dir),
                                &done.file_name().unwrap_or_default().to_string_lossy(),
                                |p| p.exists(),
                            );
                            if let Err(e) = std::fs::rename(&path, done) {
                                tracing::error!("watch folder isn't writable, disabling it: {e}");
                                let mut s = mgr.settings();
                                s.watch_folder.clear();
                                mgr.set_settings(s).ok();
                            }
                        }
                        Err(e) => tracing::debug!("skipping {}: {e}", path.display()),
                    }
                }
                sizes.retain(|p, _| seen.contains(p));
            }
        });
    }

    /// Add everything listed in a .torrent, metalink or text file. Returns the
    /// number of downloads added.
    pub fn import_file(&self, path: &Path) -> Result<usize, String> {
        let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        if ext == "torrent" {
            // Copy the metadata now: the original may be renamed or deleted.
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            let id = self.add_request(AddRequest {
                url: path.to_string_lossy().to_string(),
                source: Some(DownloadSource::Torrent),
                paused: true,
                ..Default::default()
            });
            let saved = self.torrent_file(&id);
            std::fs::create_dir_all(saved.parent().unwrap()).map_err(|e| e.to_string())?;
            util::write_atomic(&saved, &bytes).map_err(|e| e.to_string())?;
            self.resume(&id);
            return Ok(1);
        }
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let links = if grab::is_metalink(&path.to_string_lossy()) {
            grab::parse_metalink(&text)?
        } else {
            grab::extract_urls(&text)
                .iter()
                .flat_map(|u| grab::expand_pattern(u))
                .map(|url| grab::Link { url, ..Default::default() })
                .collect()
        };
        if links.is_empty() {
            return Err("No links found".into());
        }
        let n = links.len();
        for l in links {
            self.add_link(l, None);
        }
        Ok(n)
    }

    /// Queue a link from the link grabber.
    pub fn add_link(&self, l: grab::Link, dir: Option<String>) -> String {
        // A name from a page's or file's URL may still be bettered by the
        // server's; one from a metalink is authoritative.
        let named = !l.mirrors.is_empty() || l.hash.is_some();
        self.add_request(AddRequest {
            url: l.url,
            filename: Some(l.filename).filter(|_| named),
            mirrors: l.mirrors,
            hash: l.hash,
            referrer: l.referrer,
            source: Some(l.source),
            dir,
            ..Default::default()
        })
    }

    // ---- events & state --------------------------------------------------

    fn emit(&self, ev: EngineEvent) {
        (self.sink)(ev);
    }

    fn emit_item(&self, id: &str) {
        if let Some(item) = self.item(id) {
            self.emit(EngineEvent::DownloadUpdated(item));
        }
    }

    fn persist(&self) {
        // Snapshot under the lock, so an older list can't overwrite a newer.
        let _guard = self.persist_lock.lock().unwrap();
        if let Ok(json) = serde_json::to_vec_pretty(&self.list()) {
            if let Err(e) = util::write_atomic(&self.data_dir.join("downloads.json"), &json) {
                tracing::error!("couldn't save the download list: {e}");
            }
        }
    }
}

/// Forget transferred data, e.g. because the file changed on the server.
fn reset_progress(i: &mut DownloadItem) {
    i.segments.clear();
    i.downloaded = 0;
    i.validator = None;
}

/// The folder a download belongs in: first matching rule, then category.
fn target_dir(s: &Settings, item: &DownloadItem, name: &str) -> PathBuf {
    let base = PathBuf::from(&s.download_dir);
    let host = util::host_of(&item.url).unwrap_or_default();
    let rule = s.folder_rules.iter().find(|r| {
        let (h, p) = (r.host.trim(), r.pattern.trim());
        !r.folder.trim().is_empty()
            && !(h.is_empty() && p.is_empty())
            && (h.is_empty() || util::host_matches(&host, h))
            && (p.is_empty() || util::wildcard(p, name))
    });
    if let Some(r) = rule {
        // `join` keeps an absolute folder as it is.
        return base.join(r.folder.trim());
    }
    if s.category_folders && item.source != DownloadSource::Torrent {
        return base.join(DownloadKind::from_filename(name).folder());
    }
    base
}

/// Give `item` a path in `dir` that no other download uses and, with
/// `avoid_existing`, no file either.
fn place(inner: &Inner, avoid_existing: bool, item: &mut DownloadItem, dir: &Path, name: &str) {
    // Compared case-insensitively: "A.zip" and "a.zip" collide on macOS and
    // Windows.
    let reserved: HashSet<String> = inner
        .items
        .values()
        .chain(inner.removed.values().map(|(i, _)| i))
        .filter(|i| i.id != item.id && i.state != DownloadState::Completed)
        .map(|i| i.save_path.to_lowercase())
        .collect();
    let path = if item.source == DownloadSource::Torrent {
        // Existing files are checked and reused, not avoided.
        dir.join(name)
    } else {
        let own = part_path(item);
        util::unique_path(dir, name, |p| {
            let part = PathBuf::from(format!("{}{PART_SUFFIX}", p.display()));
            reserved.contains(&p.to_string_lossy().to_lowercase())
                || (avoid_existing && p.exists())
                || (part != own && part.exists())
        })
    };
    item.filename = path.file_name().unwrap_or_default().to_string_lossy().to_string();
    item.save_path = path.to_string_lossy().to_string();
    item.kind = DownloadKind::from_filename(&item.filename);
}

/// Swap a media extension for the one the chosen yt-dlp format produces.
fn media_name(name: &str, item: &DownloadItem) -> String {
    const MEDIA: &[&str] =
        &[".mp4", ".m4a", ".mp3", ".webm", ".mkv", ".opus", ".flac", ".mov", ".m3u8", ".mpd", ".html"];
    let (stem, ext) = util::split_ext(name);
    let stem = if MEDIA.contains(&ext.to_ascii_lowercase().as_str()) { stem } else { name };
    format!("{stem}.{}", ytdlp::output_ext(item.quality.as_deref().unwrap_or("best"), &item.video.container))
}

/// Read a JSON state file, falling back to its backup if it's damaged.
fn read_state<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let read = |p: &Path| serde_json::from_slice(&std::fs::read(p).ok()?).ok();
    read(path).or_else(|| {
        let backup = read(&PathBuf::from(format!("{}.bak", path.display())))?;
        tracing::warn!("{} was unreadable; restored its backup", path.display());
        Some(backup)
    })
}

/// Load the download list in its saved order. One bad entry doesn't lose the
/// rest.
fn load_items(data_dir: &Path) -> Vec<DownloadItem> {
    read_state::<Vec<serde_json::Value>>(&data_dir.join("downloads.json"))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).map_err(|e| tracing::warn!("dropped entry: {e}")).ok())
        .collect()
}

/// Find the file yt-dlp actually produced when its extension differs from the
/// expected `out_path` (e.g. audio remuxed to a different container): the
/// newest file in the same directory sharing the same stem.
fn find_produced(out_path: &Path) -> Option<PathBuf> {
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
        mgr.set_settings(s).unwrap();

        mgr.add_detected_media(media_ytdlp("v1"));
        mgr.grab_media("v1", Some("mp3".into()), Default::default());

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
        mgr.set_settings(s).unwrap();

        mgr.add_detected_media(media_ytdlp("v2"));
        mgr.grab_media("v2", Some("720".into()), Default::default());

        let it = mgr
            .list()
            .into_iter()
            .find(|i| i.source == DownloadSource::Ytdlp)
            .expect("a download was created");
        assert_eq!(it.quality.as_deref(), Some("720"));
        assert!(it.filename.ends_with(".mp4"), "was {}", it.filename);
    }
}
