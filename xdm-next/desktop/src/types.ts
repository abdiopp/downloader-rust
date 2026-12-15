// Types mirror the serde output of the Rust engine (snake_case fields).

export type DownloadState =
  | "queued"
  | "connecting"
  | "downloading"
  | "assembling"
  | "paused"
  | "completed"
  | "failed";

export type DownloadKind =
  | "file"
  | "video"
  | "audio"
  | "document"
  | "archive"
  | "image"
  | "program"
  | "other";

export type DownloadSource = "http" | "ytdlp" | "torrent";

export interface Segment {
  start: number;
  end: number;
  downloaded: number;
}

export interface DownloadItem {
  id: string;
  url: string;
  filename: string;
  save_path: string;
  kind: DownloadKind;
  state: DownloadState;
  source?: DownloadSource;
  total_size: number;
  downloaded: number;
  resumable: boolean;
  segments: Segment[];
  headers: Record<string, string>;
  cookie?: string | null;
  referrer?: string | null;
  created_at: number;
  speed: number;
  error?: string | null;
  peers?: number;
  uploaded?: number;
  upload_speed?: number;
  expected_hash?: string | null;
  hash_ok?: boolean | null;
  mirrors?: string[];
  priority?: number;
  forced?: boolean;
  auto_paused?: boolean;
  connections?: number;
  note?: string | null;
  quality?: string | null;
  speed_limit?: number;
}

/** A link found and checked by the link grabber. */
export interface GrabbedLink {
  url: string;
  filename: string;
  size: number;
  kind: DownloadKind;
  source: DownloadSource;
  error?: string | null;
  hash?: string | null;
  mirrors?: string[];
  referrer?: string | null;
}

export interface FolderRule {
  host: string;
  pattern: string;
  folder: string;
}

export interface ScheduleEntry {
  enabled: boolean;
  /** Bit 0 = Monday … bit 6 = Sunday. */
  days: number;
  /** Minutes after midnight. */
  start: number;
  end: number;
  action: "download" | "limit";
  limit: number;
}

export interface MediaItem {
  id: string;
  text: string;
  file: string;
  size: number;
  url: string;
  source?: DownloadSource;
  content_type?: string | null;
  page_url?: string | null;
  cookie?: string | null;
  headers: Record<string, string>;
}

export interface TorrentFile {
  index: number;
  path: string;
  length: number;
}

export interface TorrentInfo {
  name: string;
  total_size: number;
  files: TorrentFile[];
}

export interface Settings {
  max_connections: number;
  max_concurrent: number;
  download_dir: string;
  speed_limit: number;
  bridge_enabled: boolean;
  monitoring_enabled: boolean;
  theme: string;
  torrent_port: number;
  torrent_enable_dht: boolean;
  torrent_enable_upnp: boolean;
  torrent_download_limit: number;
  torrent_upload_limit: number;
  torrent_seeding: boolean;
  torrent_add_default_trackers: boolean;
  torrent_cache_mb: number;
  run_in_background: boolean;
  notify_on_download_start: boolean;
  notify_on_download_finish: boolean;
  max_per_host: number;
  max_retries: number;
  retry_delay_secs: number;
  stall_timeout_secs: number;
  min_free_space_mb: number;
  proxy: string;
  if_exists: "rename" | "overwrite" | "skip";
  verify_hash: boolean;
  keep_server_date: boolean;
  remove_completed: boolean;
  category_folders: boolean;
  folder_rules: FolderRule[];
  use_trash: boolean;
  video_quality: string;
  cookies_browser: string;
  auto_update_helpers: boolean;
  auto_extract: boolean;
  delete_archive_after_extract: boolean;
  archive_passwords: string[];
  resume_on_startup: boolean;
  schedule_enabled: boolean;
  schedule: ScheduleEntry[];
  watch_folder: string;
  clipboard_monitor: boolean;
  on_finish: "nothing" | "sleep" | "shutdown" | "quit";
  prevent_sleep: boolean;
}

/** What the list shows: a group, optionally narrowed to one category. */
export type Group = "all" | "unfinished" | "finished";
export type Category = "archive" | "document" | "audio" | "program" | "video" | "image" | "torrent";
export type FilterKey = Group | `${Group}:${Category}` | "media" | "settings";

export interface VideoOptions {
  container: string;
  subtitles: string[];
  embed_thumbnail: boolean;
}

/** What a video page has to offer. */
export interface VideoInfo {
  url: string;
  title: string;
  uploader?: string | null;
  duration: number;
  thumbnail?: string | null;
  live: boolean;
  has_audio: boolean;
  qualities: { height: number; fps: number; size: number }[];
  subtitles: { code: string; name: string; auto: boolean }[];
  playlist: boolean;
  entries: { url: string; title: string; duration: number }[];
}

export interface HelpersInfo {
  ready: boolean;
  helpers: {
    name: string;
    origin: "own" | "system" | "missing";
    version?: string | null;
    path?: string | null;
  }[];
}
