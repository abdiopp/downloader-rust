// Unified backend API. When running inside Tauri, calls go over IPC to the
// Rust engine. In a plain browser (Vite preview / design review), a fully
// simulated in-memory backend keeps the UI interactive.

import type {
  DownloadItem,
  GrabbedLink,
  HelpersInfo,
  MediaItem,
  Settings,
  TorrentInfo,
  VideoInfo,
  VideoOptions,
} from "../types";

export const IS_TAURI =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

type Unlisten = () => void;

export interface Backend {
  getDownloads(): Promise<DownloadItem[]>;
  getMedia(): Promise<MediaItem[]>;
  addUrl(url: string, filename?: string, hash?: string): Promise<string>;
  grabLinks(text: string): Promise<GrabbedLink[]>;
  addLinks(links: GrabbedLink[], folder?: string): Promise<void>;
  importFile(path: string): Promise<number>;
  addTorrent(input: string, onlyFiles?: number[]): Promise<string>;
  listTorrentFiles(input: string): Promise<TorrentInfo>;
  /** Pick a .torrent, metalink or text file of links. */
  pickLinkFile(): Promise<string | null>;
  pause(id: string): Promise<void>;
  resume(id: string): Promise<void>;
  retry(id: string): Promise<void>;
  restart(id: string): Promise<void>;
  forceStart(id: string): Promise<void>;
  setPriority(id: string, priority: number): Promise<void>;
  setUrl(id: string, url: string): Promise<void>;
  pauseAll(): Promise<void>;
  resumeAll(): Promise<void>;
  clearCompleted(): Promise<void>;
  remove(id: string, deleteFile: boolean): Promise<void>;
  grabMedia(id: string, quality?: string, options?: VideoOptions): Promise<void>;
  lookupVideo(url: string): Promise<VideoInfo>;
  addVideos(
    videos: { url: string; title: string }[],
    quality: string,
    options: VideoOptions,
    folder?: string
  ): Promise<void>;
  /** Limit one download, in bytes/sec (0 = no limit). */
  setLimit(id: string, rate: number): Promise<void>;
  getHelpers(): Promise<HelpersInfo>;
  /** Returns the new version, or null if yt-dlp was up to date. */
  updateHelpers(): Promise<string | null>;
  /** Put the browser extension in a lasting folder and show it. */
  showExtension(): Promise<string>;
  setWindowTheme(theme: "light" | "dark" | null): Promise<void>;
  clearMedia(): Promise<void>;
  getSettings(): Promise<Settings>;
  setSettings(s: Settings): Promise<void>;
  bridgePort(): Promise<number>;
  pickFolder(current?: string): Promise<string | null>;
  openPath(path: string): Promise<void>;
  revealItem(path: string): Promise<void>;
  onDownloadUpdated(cb: (d: DownloadItem) => void): Unlisten;
  onDownloadRemoved(cb: (id: string) => void): Unlisten;
  onMediaChanged(cb: () => void): Unlisten;
  onSettingsChanged(cb: (s: Settings) => void): Unlisten;
  onClipboardLinks(cb: (text: string) => void): Unlisten;
  onHelpersChanged(cb: () => void): Unlisten;
  /** Files dropped on the window. */
  onFilesDropped(cb: (paths: string[]) => void): Unlisten;
}

// ---------------------------------------------------------------------------
// Tauri-backed implementation
// ---------------------------------------------------------------------------

function createTauriBackend(): Backend {
  // Imported lazily so the browser mock never touches Tauri modules.
  const invoke = (window as any).__TAURI_INTERNALS__.invoke as (
    cmd: string,
    args?: Record<string, unknown>
  ) => Promise<any>;

  const listen = async (event: string, handler: (e: any) => void) => {
    const { listen } = await import("@tauri-apps/api/event");
    return listen(event, handler);
  };
  const subscribe = (event: string, cb: (payload: any) => void): Unlisten => {
    let un: Unlisten = () => {};
    listen(event, (e) => cb(e.payload)).then((f) => (un = f));
    return () => un();
  };

  return {
    getDownloads: () => invoke("get_downloads"),
    getMedia: () => invoke("get_media"),
    addUrl: (url, filename, hash) => invoke("add_url", { url, filename, hash }),
    grabLinks: (text) => invoke("grab_links", { text }),
    addLinks: (links, folder) => invoke("add_links", { links, package: folder }),
    importFile: (path) => invoke("import_file", { path }),
    addTorrent: (input, onlyFiles) =>
      invoke("add_torrent", { input, onlyFiles: onlyFiles ?? null }),
    listTorrentFiles: (input) => invoke("list_torrent_files", { input }),
    async pickLinkFile() {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const res = await open({
        multiple: false,
        filters: [
          {
            name: "Torrent, metalink or link list",
            extensions: ["torrent", "metalink", "meta4", "txt"],
          },
        ],
      });
      return typeof res === "string" ? res : null;
    },
    pause: (id) => invoke("pause_download", { id }),
    resume: (id) => invoke("resume_download", { id }),
    retry: (id) => invoke("retry_download", { id }),
    restart: (id) => invoke("restart_download", { id }),
    forceStart: (id) => invoke("force_start", { id }),
    setPriority: (id, priority) => invoke("set_priority", { id, priority }),
    setUrl: (id, url) => invoke("set_url", { id, url }),
    pauseAll: () => invoke("pause_all"),
    resumeAll: () => invoke("resume_all"),
    clearCompleted: () => invoke("clear_completed"),
    remove: (id, deleteFile) =>
      invoke("remove_download", { id, deleteFile }),
    grabMedia: (id, quality, options) => invoke("grab_media", { id, quality, options }),
    lookupVideo: (url) => invoke("lookup_video", { url }),
    addVideos: (videos, quality, options, folder) =>
      invoke("add_videos", { videos, quality, options, folder }),
    setLimit: (id, rate) => invoke("set_download_limit", { id, rate }),
    getHelpers: () => invoke("get_helpers"),
    updateHelpers: () => invoke("update_helpers"),
    showExtension: () => invoke("show_extension"),
    async setWindowTheme(theme) {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      await getCurrentWindow().setTheme(theme);
    },
    clearMedia: () => invoke("clear_media"),
    getSettings: () => invoke("get_settings"),
    setSettings: (settings) => invoke("set_settings", { settings }),
    bridgePort: () => invoke("bridge_port"),
    async pickFolder(current) {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const res = await open({
        directory: true,
        multiple: false,
        defaultPath: current,
      });
      return typeof res === "string" ? res : null;
    },
    async openPath(path) {
      // Uses a custom command backed by the opener Rust API (no IPC path scope).
      await invoke("open_file", { path });
    },
    async revealItem(path) {
      await invoke("reveal_file", { path });
    },
    onDownloadUpdated: (cb) => subscribe("download-updated", cb),
    onDownloadRemoved: (cb) => subscribe("download-removed", cb),
    onMediaChanged: (cb) => subscribe("media-changed", () => cb()),
    onSettingsChanged: (cb) => subscribe("settings-changed", cb),
    onClipboardLinks: (cb) => subscribe("clipboard-links", cb),
    onHelpersChanged: (cb) => subscribe("helpers-changed", () => cb()),
    onFilesDropped: (cb) => subscribe("tauri://drag-drop", (p) => cb(p.paths ?? [])),
  };
}

// ---------------------------------------------------------------------------
// Browser mock implementation (simulated engine)
// ---------------------------------------------------------------------------

function createMockBackend(): Backend {
  const updatedCbs = new Set<(d: DownloadItem) => void>();
  const removedCbs = new Set<(id: string) => void>();
  const mediaCbs = new Set<() => void>();
  let uid = 100;

  const now = Date.now();
  // Build N contiguous segments for a total size (mirrors the Rust planner).
  const mkSegs = (total: number, n: number) =>
    Array.from({ length: n }, (_, i) => {
      const per = Math.floor(total / n);
      const start = i * per;
      const end = i === n - 1 ? total - 1 : start + per - 1;
      return { start, end, downloaded: 0 };
    });
  const mk = (p: Partial<DownloadItem>): DownloadItem => ({
    id: String(uid++),
    url: "https://example.com/file",
    filename: "file",
    save_path: "/Users/you/Downloads/file",
    kind: "file",
    state: "queued",
    total_size: 0,
    downloaded: 0,
    resumable: true,
    segments: [],
    headers: {},
    created_at: now,
    speed: 0,
    ...p,
  });

  const downloads: DownloadItem[] = [
    mk({
      filename: "Ubuntu 24.04 Desktop.iso",
      save_path: "/Users/you/Downloads/ubuntu-24.04-desktop.iso",
      kind: "archive",
      state: "downloading",
      total_size: 4_800_000_000,
      downloaded: 1_650_000_000,
      speed: 11_500_000,
      resumable: true,
      segments: mkSegs(4_800_000_000, 8),
      created_at: now - 90_000,
    }),
    mk({
      filename: "Big Buck Bunny 1080p.mp4",
      save_path: "/Users/you/Downloads/big-buck-bunny-1080p.mp4",
      kind: "video",
      state: "downloading",
      total_size: 355_000_000,
      downloaded: 88_000_000,
      speed: 4_200_000,
      resumable: true,
      segments: mkSegs(355_000_000, 8),
      created_at: now - 40_000,
    }),
    mk({
      filename: "ubuntu-24.04.1-desktop-amd64.iso",
      save_path: "/Users/you/Downloads/ubuntu-24.04.1-desktop-amd64.iso",
      kind: "other",
      source: "torrent",
      state: "downloading",
      total_size: 6_100_000_000,
      downloaded: 2_400_000_000,
      speed: 8_800_000,
      resumable: true,
      peers: 37,
      uploaded: 640_000_000,
      upload_speed: 2_100_000,
      created_at: now - 120_000,
    }),
    mk({
      filename: "Design System.fig",
      save_path: "/Users/you/Downloads/design-system.fig",
      kind: "file",
      state: "paused",
      total_size: 128_000_000,
      downloaded: 51_000_000,
      resumable: true,
      created_at: now - 3_600_000,
    }),
    mk({
      filename: "annual-report-2025.pdf",
      save_path: "/Users/you/Downloads/annual-report-2025.pdf",
      kind: "document",
      state: "completed",
      total_size: 8_400_000,
      downloaded: 8_400_000,
      created_at: now - 7_200_000,
    }),
    mk({
      filename: "node-v22.11.0.pkg",
      save_path: "/Users/you/Downloads/node-v22.11.0.pkg",
      kind: "program",
      state: "completed",
      total_size: 78_000_000,
      downloaded: 78_000_000,
      created_at: now - 86_400_000,
    }),
    mk({
      filename: "dataset.tar.gz",
      save_path: "/Users/you/Downloads/dataset.tar.gz",
      kind: "archive",
      state: "failed",
      total_size: 512_000_000,
      downloaded: 210_000_000,
      error: "Connection reset by peer",
      created_at: now - 5_400_000,
    }),
  ];

  const media: MediaItem[] = [
    {
      id: "v1",
      text: "Tech House Cabling Ended Up Being a HARD Choice",
      file: "tech-house-cabling.mp4",
      size: 0,
      url: "https://www.youtube.com/watch?v=AQZl-78pnEQ",
      source: "ytdlp",
      headers: {},
    },
    {
      id: "m1",
      text: "How Rust Async Works — 1080p mp4 · 214 MB",
      file: "how-rust-async-works-1080p.mp4",
      size: 214_000_000,
      url: "https://video.example.com/hls/master.m3u8",
      source: "http",
      headers: {},
    },
    {
      id: "m2",
      text: "Lofi beats to code to — audio m4a · 6.1 MB",
      file: "lofi-beats.m4a",
      size: 6_100_000,
      url: "https://audio.example.com/track.m4a",
      headers: {},
    },
  ];

  let settings: Settings = {
    max_connections: 8,
    max_concurrent: 4,
    download_dir: "/Users/you/Downloads",
    speed_limit: 0,
    bridge_enabled: true,
    monitoring_enabled: true,
    theme: "system",
    use_trash: true,
    video_quality: "best",
    cookies_browser: "",
    auto_update_helpers: true,
    torrent_port: 6881,
    torrent_enable_dht: true,
    torrent_enable_upnp: true,
    torrent_download_limit: 0,
    torrent_upload_limit: 0,
    torrent_seeding: true,
    torrent_add_default_trackers: true,
    torrent_cache_mb: 64,
    run_in_background: true,
    notify_on_download_start: true,
    notify_on_download_finish: true,
    max_per_host: 0,
    max_retries: 5,
    retry_delay_secs: 3,
    stall_timeout_secs: 30,
    min_free_space_mb: 256,
    proxy: "",
    if_exists: "rename",
    verify_hash: true,
    keep_server_date: false,
    remove_completed: false,
    category_folders: false,
    folder_rules: [],
    auto_extract: false,
    delete_archive_after_extract: false,
    archive_passwords: [],
    resume_on_startup: false,
    schedule_enabled: false,
    schedule: [],
    watch_folder: "",
    clipboard_monitor: false,
    on_finish: "nothing",
    prevent_sleep: true,
  };

  const emit = (d: DownloadItem) => updatedCbs.forEach((cb) => cb({ ...d }));

  // Simulate ongoing transfers.
  setInterval(() => {
    for (const d of downloads) {
      if (d.state !== "downloading") continue;
      const step = d.speed * 0.7 * (0.85 + Math.random() * 0.3);
      d.downloaded = Math.min(d.total_size, d.downloaded + step);
      d.speed = Math.max(500_000, d.speed * (0.92 + Math.random() * 0.16));
      // Advance each parallel connection at its own pace.
      if (d.segments && d.segments.length > 1) {
        const prog = d.total_size ? d.downloaded / d.total_size : 0;
        d.segments.forEach((sg, i) => {
          const size = sg.end - sg.start + 1;
          const pace = 0.55 + 0.9 * (((i * 3 + 2) % 7) / 7);
          sg.downloaded = Math.min(size, Math.round(size * Math.min(1, prog * pace)));
        });
      }
      // Torrents also show live peers + upload.
      if (d.source === "torrent") {
        d.peers = Math.max(1, Math.round((d.peers || 20) + (Math.random() * 6 - 3)));
        d.upload_speed = Math.max(0, (d.upload_speed || 1_000_000) * (0.9 + Math.random() * 0.2));
        d.uploaded = (d.uploaded || 0) + (d.upload_speed || 0) * 0.7;
      }
      if (d.downloaded >= d.total_size) {
        d.downloaded = d.total_size;
        d.state = "completed";
        d.speed = 0;
        d.segments = [];
      }
      emit(d);
    }
  }, 700);

  const find = (id: string) => downloads.find((d) => d.id === id);

  const backend: Backend = {
    async getDownloads() {
      return downloads.map((d) => ({ ...d }));
    },
    async getMedia() {
      return media.map((m) => ({ ...m }));
    },
    async addUrl(url, filename) {
      const name = filename || url.split("/").pop() || "download";
      const d = mk({
        url,
        filename: name,
        save_path: `${settings.download_dir}/${name}`,
        kind: "file",
        state: "downloading",
        total_size: 40_000_000 + Math.floor(Math.random() * 400_000_000),
        speed: 3_000_000 + Math.random() * 8_000_000,
        created_at: Date.now(),
      });
      downloads.unshift(d);
      emit(d);
      return d.id;
    },
    async addTorrent(input, onlyFiles) {
      const dn = /dn=([^&]+)/.exec(input);
      const name = dn
        ? decodeURIComponent(dn[1].replace(/\+/g, " "))
        : input.split("/").pop()?.replace(/\.torrent$/, "") || "Torrent";
      const total = onlyFiles
        ? onlyFiles.length * 400_000_000
        : 900_000_000 + Math.floor(Math.random() * 4_000_000_000);
      const d = mk({
        url: input,
        filename: name,
        save_path: `${settings.download_dir}/${name}`,
        kind: "other",
        source: "torrent",
        state: "connecting",
        total_size: 0,
        speed: 0,
        peers: 0,
        uploaded: 0,
        upload_speed: 0,
        created_at: Date.now(),
      });
      downloads.unshift(d);
      emit(d);
      setTimeout(() => {
        d.state = "downloading";
        d.total_size = total;
        d.speed = 5_000_000 + Math.random() * 9_000_000;
        d.peers = 8 + Math.floor(Math.random() * 30);
        d.upload_speed = 800_000;
        emit(d);
      }, 1400);
      return d.id;
    },
    async listTorrentFiles(input) {
      // Simulate a multi-file torrent (e.g. a season pack).
      const dn = /dn=([^&]+)/.exec(input);
      const name = dn
        ? decodeURIComponent(dn[1].replace(/\+/g, " "))
        : input.split("/").pop()?.replace(/\.torrent$/, "") || "Torrent";
      await new Promise((r) => setTimeout(r, 900));
      const files = Array.from({ length: 8 }, (_, i) => ({
        index: i,
        path: `${name}/Episode ${String(i + 1).padStart(2, "0")}.mkv`,
        length: 420_000_000 + Math.floor(Math.random() * 300_000_000),
      }));
      files.push({ index: 8, path: `${name}/README.txt`, length: 2_400 });
      return {
        name,
        total_size: files.reduce((s, f) => s + f.length, 0),
        files,
      };
    },
    async grabLinks(text) {
      await new Promise((r) => setTimeout(r, 700));
      const urls = text.match(/(?:https?|ftp):\/\/\S+/g) ?? [];
      return urls.map((url, i) => ({
        url,
        filename: url.split("/").pop() || "download",
        size: 12_000_000 * (i + 1),
        kind: "file",
        source: "http",
        error: url.includes("gone") ? "HTTP 404 – file not found" : null,
      }));
    },
    async addLinks(links) {
      for (const l of links) await backend.addUrl(l.url, l.filename);
    },
    async importFile() {
      return 1;
    },
    async pickLinkFile() {
      return "/Users/you/Downloads/example.torrent";
    },
    async pause(id) {
      const d = find(id);
      if (d) {
        d.state = "paused";
        d.speed = 0;
        emit(d);
      }
    },
    async resume(id) {
      const d = find(id);
      if (d) {
        d.state = "downloading";
        d.speed = 5_000_000;
        emit(d);
      }
    },
    async retry(id) {
      const d = find(id);
      if (d) {
        d.state = "downloading";
        d.downloaded = 0;
        d.error = null;
        d.speed = 5_000_000;
        emit(d);
      }
    },
    restart: (id) => backend.retry(id),
    forceStart: (id) => backend.resume(id),
    async setPriority(id, priority) {
      const d = find(id);
      if (d) {
        d.priority = priority;
        emit(d);
      }
    },
    async setUrl(id, url) {
      const d = find(id);
      if (d) {
        d.url = url;
        emit(d);
      }
    },
    async pauseAll() {
      for (const d of downloads) if (d.state === "downloading") await backend.pause(d.id);
    },
    async resumeAll() {
      for (const d of downloads) if (d.state === "paused") await backend.resume(d.id);
    },
    async clearCompleted() {
      for (const d of downloads.filter((d) => d.state === "completed"))
        await backend.remove(d.id, false);
    },
    async remove(id) {
      const i = downloads.findIndex((d) => d.id === id);
      if (i >= 0) {
        downloads.splice(i, 1);
        removedCbs.forEach((cb) => cb(id));
      }
    },
    async grabMedia(id, quality) {
      const m = media.find((x) => x.id === id);
      if (!m) return;
      const isAudio = quality === "mp3" || quality === "m4a";
      const file = isAudio
        ? m.file.replace(/\.\w+$/, `.${quality}`)
        : m.file;
      const d = mk({
        url: m.url,
        filename: file,
        save_path: `${settings.download_dir}/${file}`,
        kind: isAudio ? "audio" : "video",
        source: "ytdlp",
        state: "connecting",
        total_size: isAudio ? 6_000_000 : 180_000_000,
        speed: 0,
        created_at: Date.now(),
      });
      downloads.unshift(d);
      emit(d);
      // Simulate yt-dlp: brief connect, then transfer.
      setTimeout(() => {
        d.state = "downloading";
        d.speed = isAudio ? 3_000_000 : 9_000_000;
        emit(d);
      }, 1200);
    },
    async lookupVideo(url) {
      await new Promise((r) => setTimeout(r, 900));
      const base = { url, duration: 634, live: false, has_audio: true, thumbnail: null };
      if (/playlist/.test(url))
        return {
          ...base,
          title: "Rust in practice",
          uploader: "Example Channel",
          qualities: [],
          subtitles: [],
          playlist: true,
          entries: Array.from({ length: 9 }, (_, i) => ({
            url: `${url}&v=${i}`,
            title: `Part ${i + 1}: ownership, borrowing and other everyday tools`,
            duration: 300 + i * 47,
          })),
        };
      if (/private/.test(url)) throw "This video is private";
      return {
        ...base,
        title: "Big Buck Bunny, the whole film restored in 60 frames a second",
        uploader: "Blender",
        qualities: [
          { height: 2160, fps: 60, size: 1_130_000_000 },
          { height: 1440, fps: 60, size: 560_000_000 },
          { height: 1080, fps: 60, size: 260_000_000 },
          { height: 720, fps: 60, size: 140_000_000 },
          { height: 480, fps: 30, size: 62_000_000 },
          { height: 360, fps: 30, size: 0 },
        ],
        subtitles: [
          { code: "en", name: "English", auto: false },
          { code: "fr", name: "French", auto: false },
          { code: "de-orig", name: "German (Original)", auto: true },
        ],
        playlist: false,
        entries: [],
      };
    },
    async addVideos(videos) {
      for (const v of videos) {
        const id = await backend.addUrl(v.url, `${v.title}.mp4`);
        const d = find(id)!;
        d.kind = "video";
        d.source = "ytdlp";
        emit(d);
      }
    },
    async setLimit(id, rate) {
      const d = find(id);
      if (d) {
        d.speed_limit = rate;
        if (rate && d.state === "downloading") d.speed = Math.min(d.speed, rate);
        emit(d);
      }
    },
    async getHelpers() {
      return {
        ready: true,
        helpers: [
          { name: "yt-dlp", origin: "own", version: "2026.12.12" },
          { name: "ffmpeg", origin: "own", version: "9.1" },
          { name: "deno", origin: "own", version: "2.9.9" },
        ],
      };
    },
    async updateHelpers() {
      await new Promise((r) => setTimeout(r, 800));
      return null;
    },
    async showExtension() {
      return "/Users/you/Library/Application Support/xdm-next/browser-extension";
    },
    async setWindowTheme() {},
    async clearMedia() {
      media.length = 0;
      mediaCbs.forEach((cb) => cb());
    },
    async getSettings() {
      return { ...settings };
    },
    async setSettings(s) {
      settings = { ...s };
    },
    async bridgePort() {
      return 8597;
    },
    async pickFolder() {
      return settings.download_dir;
    },
    async openPath() {},
    async revealItem() {},
    onDownloadUpdated(cb) {
      updatedCbs.add(cb);
      return () => updatedCbs.delete(cb);
    },
    onDownloadRemoved(cb) {
      removedCbs.add(cb);
      return () => removedCbs.delete(cb);
    },
    onMediaChanged(cb) {
      mediaCbs.add(cb);
      return () => mediaCbs.delete(cb);
    },
    onSettingsChanged: () => () => {},
    onClipboardLinks: () => () => {},
    onHelpersChanged: () => () => {},
    onFilesDropped: () => () => {},
  };
  return backend;
}

export const api: Backend = IS_TAURI
  ? createTauriBackend()
  : createMockBackend();
