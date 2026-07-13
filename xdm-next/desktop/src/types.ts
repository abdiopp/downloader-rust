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
}

export type FilterKey =
  | "all"
  | "active"
  | "completed"
  | "paused"
  | "videos"
  | "settings";
