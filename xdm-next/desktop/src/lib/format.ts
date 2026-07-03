/** Human-readable byte size, e.g. 1536 -> "1.5 KB". */
export function formatBytes(n: number, digits = 1): string {
  if (!n || n < 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB", "PB"];
  let size = n;
  let u = 0;
  while (size >= 1024 && u < units.length - 1) {
    size /= 1024;
    u += 1;
  }
  return `${u === 0 ? size : size.toFixed(digits)} ${units[u]}`;
}

/** Transfer rate, e.g. "2.4 MB/s". */
export function formatSpeed(bytesPerSec: number): string {
  if (!bytesPerSec) return "—";
  return `${formatBytes(bytesPerSec)}/s`;
}

/** Seconds -> compact duration, e.g. 3725 -> "1h 2m". */
export function formatEta(seconds: number | null | undefined): string {
  if (seconds == null || !isFinite(seconds) || seconds <= 0) return "—";
  const s = Math.floor(seconds);
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m ${s % 60}s`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}h ${m % 60}m`;
  const d = Math.floor(h / 24);
  return `${d}d ${h % 24}h`;
}

/** Fraction complete in 0..1. */
export function progressOf(downloaded: number, total: number): number {
  if (!total) return 0;
  return Math.min(1, Math.max(0, downloaded / total));
}

/** Estimated seconds remaining given current speed. */
export function etaSeconds(
  downloaded: number,
  total: number,
  speed: number
): number | null {
  if (!speed || !total || downloaded >= total) return null;
  return (total - downloaded) / speed;
}

/** Relative time, e.g. "3m ago". */
export function timeAgo(millis: number): string {
  const diff = Date.now() - millis;
  const s = Math.floor(diff / 1000);
  if (s < 60) return "just now";
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m ago`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}h ago`;
  const d = Math.floor(h / 24);
  return `${d}d ago`;
}
