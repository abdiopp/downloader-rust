// What the list, the toolbar and the menus need to know about downloads.
import {
  CirclePlay,
  File,
  FileArchive,
  FileText,
  Image,
  Magnet,
  Music,
  Package,
  type LucideIcon,
} from "lucide-react";
import type { Category, DownloadItem, FilterKey } from "../types";
import type { Sort } from "../store";
import { etaSeconds } from "./format";

export const CATEGORIES: { key: Category; label: string; icon: LucideIcon; color: string }[] = [
  { key: "archive", label: "Compressed", icon: FileArchive, color: "text-amber-400" },
  { key: "document", label: "Documents", icon: FileText, color: "text-sky-400" },
  { key: "audio", label: "Music", icon: Music, color: "text-violet-400" },
  { key: "program", label: "Programs", icon: Package, color: "text-brand-400" },
  { key: "video", label: "Video", icon: CirclePlay, color: "text-rose-400" },
  { key: "image", label: "Images", icon: Image, color: "text-emerald-400" },
  { key: "torrent", label: "Torrents", icon: Magnet, color: "text-violet-400" },
];

const PLAIN = { label: "File", icon: File, color: "text-ink-400" };

export const categoryOf = (d: DownloadItem) =>
  CATEGORIES.find((c) => c.key === (d.source === "torrent" ? "torrent" : d.kind)) ?? PLAIN;

export const isBusy = (d: DownloadItem) =>
  ["queued", "connecting", "downloading", "assembling"].includes(d.state);
export const canResume = (d: DownloadItem) => d.state === "paused" || d.state === "failed";
export const isDone = (d: DownloadItem) => d.state === "completed";

export function matches(d: DownloadItem, filter: FilterKey, search = ""): boolean {
  const [group, category] = filter.split(":");
  if (group === "finished" && !isDone(d)) return false;
  if (group === "unfinished" && isDone(d)) return false;
  if (category && (d.source === "torrent" ? "torrent" : d.kind) !== category) return false;
  const q = search.trim().toLowerCase();
  return !q || d.filename.toLowerCase().includes(q) || d.url.toLowerCase().includes(q);
}

export const etaOf = (d: DownloadItem) =>
  d.state === "downloading" ? etaSeconds(d.downloaded, d.total_size, d.speed) : null;

const ORDER = ["downloading", "assembling", "connecting", "queued", "paused", "failed", "completed"];

export function sorted(list: DownloadItem[], { key, desc }: Sort): DownloadItem[] {
  const value = (d: DownloadItem): number => {
    switch (key) {
      case "size":
        return d.total_size;
      case "status":
        return -ORDER.indexOf(d.state);
      case "speed":
        return d.state === "downloading" ? d.speed : -1;
      case "eta":
        return etaOf(d) ?? -1;
      default:
        return d.created_at;
    }
  };
  const by =
    key === "name"
      ? (a: DownloadItem, b: DownloadItem) =>
          a.filename.localeCompare(b.filename, undefined, { numeric: true })
      : (a: DownloadItem, b: DownloadItem) => value(a) - value(b);
  // Ties keep the engine's order, so rows don't swap places while running.
  return [...list].sort((a, b) => (desc ? by(b, a) : by(a, b)));
}

/** "Delete" moves files to the Trash here and the Recycle Bin on Windows. */
export const TRASH = /Win/i.test(navigator.userAgent) ? "Recycle Bin" : "Trash";
export const IS_MAC = /Mac/i.test(navigator.userAgent);
