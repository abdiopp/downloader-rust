import {
  Film,
  Music,
  FileText,
  FileArchive,
  Image as ImageIcon,
  Package,
  File,
  Pause,
  Play,
  RotateCw,
  FolderOpen,
  Trash2,
  CircleCheck,
  TriangleAlert,
  Magnet,
  ArrowUp,
  Users,
  ShieldCheck,
} from "lucide-react";
import { useState } from "react";
import type { DownloadItem, DownloadKind } from "../types";
import { useStore } from "../store";
import { api } from "../lib/api";
import { RowMenu } from "./RowMenu";
import {
  formatBytes,
  formatSpeed,
  formatEta,
  progressOf,
  etaSeconds,
  timeAgo,
} from "../lib/format";

const KIND_STYLE: Record<DownloadKind, { icon: typeof File; color: string }> = {
  video: { icon: Film, color: "text-rose-400 bg-rose-500/10" },
  audio: { icon: Music, color: "text-violet-400 bg-violet-500/10" },
  document: { icon: FileText, color: "text-sky-400 bg-sky-500/10" },
  archive: { icon: FileArchive, color: "text-amber-400 bg-amber-500/10" },
  image: { icon: ImageIcon, color: "text-emerald-400 bg-emerald-500/10" },
  program: { icon: Package, color: "text-brand-400 bg-brand-500/10" },
  file: { icon: File, color: "text-ink-300 bg-ink-700/40" },
  other: { icon: File, color: "text-ink-300 bg-ink-700/40" },
};

function IconButton({
  onClick,
  title,
  children,
  danger,
}: {
  onClick: () => void;
  title: string;
  children: React.ReactNode;
  danger?: boolean;
}) {
  return (
    <button
      onClick={onClick}
      title={title}
      className={`grid h-8 w-8 place-items-center rounded-lg text-ink-300 transition hover:bg-ink-700 ${
        danger ? "hover:text-rose-400" : "hover:text-ink-100"
      }`}
    >
      {children}
    </button>
  );
}

export function DownloadRow({ item }: { item: DownloadItem }) {
  const { pause, resume, retry, remove } = useStore();
  const [link, setLink] = useState<string | null>(null);
  const isTorrent = item.source === "torrent";
  const base = KIND_STYLE[item.kind] ?? KIND_STYLE.file;
  const Icon = isTorrent ? Magnet : base.icon;
  const color = isTorrent ? "text-brand-400 bg-brand-500/10" : base.color;

  const pct = progressOf(item.downloaded, item.total_size);
  const isDownloading = item.state === "downloading";
  const isBusy =
    item.state === "downloading" ||
    item.state === "connecting" ||
    item.state === "queued" ||
    item.state === "assembling";
  const eta = etaSeconds(item.downloaded, item.total_size, item.speed);
  const segs = item.segments ?? [];
  const multi = segs.length > 1;

  const statusLine = () => {
    // Retries, checksum runs and the like explain themselves.
    if (isBusy && item.note) return <span className="text-amber-400">{item.note}</span>;
    switch (item.state) {
      case "connecting":
        return (
          <span className="text-ink-400">
            {item.source === "ytdlp" ? "Resolving video…" : "Connecting…"}
          </span>
        );
      case "queued":
        return <span className="text-ink-400">
            {item.priority === 1 ? "Queued · high priority" : item.priority === -1 ? "Queued · low priority" : "Queued"}
          </span>;
      case "assembling":
        return <span className="text-brand-400">Processing…</span>;
      case "downloading":
        return (
          <span className="text-ink-400">
            <span className="text-ink-200">{formatBytes(item.downloaded)}</span>
            {item.total_size > 0 && ` of ${formatBytes(item.total_size)}`}
            <span className="mx-1.5 text-ink-600">·</span>
            <span className="text-brand-400">{formatSpeed(item.speed)}</span>
            {eta != null && (
              <>
                <span className="mx-1.5 text-ink-600">·</span>
                {formatEta(eta)} left
              </>
            )}
            {!!item.connections && item.connections > 1 && (
              <>
                <span className="mx-1.5 text-ink-600">·</span>
                {item.connections} connections
              </>
            )}
            {isTorrent && (
              <>
                {!!item.upload_speed && (
                  <span className="ml-1.5 inline-flex items-center gap-0.5 text-emerald-400">
                    <ArrowUp size={11} />
                    {formatSpeed(item.upload_speed)}
                  </span>
                )}
                <span className="ml-1.5 inline-flex items-center gap-0.5 text-ink-400">
                  <Users size={11} />
                  {item.peers ?? 0}
                </span>
              </>
            )}
          </span>
        );
      case "paused":
        return (
          <span className="text-ink-400">
            {item.auto_paused ? "Waiting for schedule" : "Paused"} · {formatBytes(item.downloaded)}
            {item.total_size > 0 && ` of ${formatBytes(item.total_size)}`}
          </span>
        );
      case "completed":
        return (
          <span className="flex items-center gap-1.5 text-ink-400">
            <CircleCheck size={13} className="text-emerald-400" />
            {formatBytes(item.total_size)} · {timeAgo(item.created_at)}
            {item.hash_ok && (
              <span className="inline-flex items-center gap-1 text-emerald-400" title={item.expected_hash ?? ""}>
                <ShieldCheck size={13} />
                Checksum OK
              </span>
            )}
            {item.note && <span>· {item.note}</span>}
          </span>
        );
      case "failed":
        return (
          <span className="flex items-center gap-1.5 text-rose-400">
            <TriangleAlert size={13} />
            {item.error || "Download failed"}
          </span>
        );
    }
  };

  const onRemove = () => remove(item.id, item.state !== "completed");
  const replaceLink = () =>
    api
      .setUrl(item.id, link ?? "")
      .then(() => {
        setLink(null);
        resume(item.id);
      })
      .catch((e) => alert(`Couldn't replace the link:\n${e}`));
  const openFile = () =>
    api.openPath(item.save_path).catch((e) => alert(`Couldn't open file:\n${e}`));
  const revealFile = () =>
    api
      .revealItem(item.save_path)
      .catch((e) => alert(`Couldn't reveal file:\n${e}`));

  return (
    <div className="group animate-fade-in rounded-xl border border-ink-800 bg-ink-850 p-3 transition hover:border-ink-700 hover:bg-ink-800">
      <div className="flex items-center gap-3">
        <div className={`grid h-11 w-11 shrink-0 place-items-center rounded-xl ${color}`}>
          <Icon size={20} />
        </div>

        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <p className="truncate text-sm font-medium text-ink-100" title={item.filename}>
              {item.filename}
            </p>
            {item.total_size > 0 && isBusy && (
              <span className="shrink-0 font-mono text-xs tabular-nums text-ink-400">
                {Math.round(pct * 100)}%
              </span>
            )}
          </div>
          <div className="mt-0.5 truncate text-xs">{statusLine()}</div>
        </div>

        {/* Row actions */}
        <div className="flex shrink-0 items-center gap-0.5 opacity-0 transition focus-within:opacity-100 group-hover:opacity-100">
          {isBusy && (
            <IconButton title="Pause" onClick={() => pause(item.id)}>
              <Pause size={16} />
            </IconButton>
          )}
          {item.state === "paused" && (
            <IconButton title="Resume" onClick={() => resume(item.id)}>
              <Play size={16} />
            </IconButton>
          )}
          {item.state === "failed" && (
            <IconButton title="Retry" onClick={() => retry(item.id)}>
              <RotateCw size={16} />
            </IconButton>
          )}
          {item.state === "completed" && (
            <>
              <IconButton title="Open file" onClick={openFile}>
                <Play size={16} />
              </IconButton>
              <IconButton title="Show in folder" onClick={revealFile}>
                <FolderOpen size={16} />
              </IconButton>
            </>
          )}
          <RowMenu item={item} onReplaceLink={() => setLink("")} />
          <IconButton title="Remove" onClick={onRemove} danger>
            <Trash2 size={16} />
          </IconButton>
        </div>
      </div>

      {link !== null && (
        <form
          className="mt-2.5 flex items-center gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            replaceLink();
          }}
        >
          <input
            autoFocus
            value={link}
            onChange={(e) => setLink(e.target.value)}
            placeholder="New link to the same file; progress is kept"
            className="min-w-0 flex-1 rounded-lg border border-ink-700 bg-ink-900 px-3 py-1.5 text-sm text-ink-100 placeholder:text-ink-500 outline-none focus:border-brand-500/60"
          />
          <button
            type="button"
            onClick={() => setLink(null)}
            className="rounded-lg px-3 py-1.5 text-sm text-ink-300 hover:bg-ink-700"
          >
            Cancel
          </button>
          <button
            disabled={!link.trim()}
            className="rounded-lg bg-brand-500 px-3 py-1.5 text-sm font-semibold text-white hover:bg-brand-400 disabled:opacity-40"
          >
            Resume
          </button>
        </form>
      )}

      {/* Progress bar for anything not completed. Multi-connection downloads
          show one mini bar per parallel segment (like IDM). */}
      {item.state !== "completed" &&
        (multi ? (
          <div className="mt-2.5 space-y-1">
            {/* Aggregate total progress */}
            <div className="h-2 w-full overflow-hidden rounded-full bg-ink-750">
              <div
                className={`h-full rounded-full bg-gradient-to-r from-brand-500 to-brand-400 transition-[width] duration-300 ${
                  item.state === "paused" ? "opacity-50" : ""
                }`}
                style={{ width: `${Math.max(2, pct * 100)}%` }}
              />
            </div>
            {/* Per-connection segments */}
            <div
              className="flex gap-px"
              title="Parts of the file, by progress"
            >
              {segs.map((s, i) => {
                const size = Math.max(1, s.end - s.start + 1);
                const p = Math.min(1, s.downloaded / size);
                return (
                  <div
                    key={i}
                    className="h-1 overflow-hidden rounded-full bg-ink-750"
                    style={{ flex: `${size} 1 0` }}
                  >
                    <div
                      className={`h-full rounded-full bg-brand-400/70 transition-[width] duration-300 ${
                        item.state === "paused" ? "opacity-50" : ""
                      }`}
                      style={{ width: `${p * 100}%` }}
                    />
                  </div>
                );
              })}
            </div>
          </div>
        ) : (
          <div className="mt-2.5 h-1.5 w-full overflow-hidden rounded-full bg-ink-750">
            {item.total_size > 0 ? (
              <div
                className={`h-full rounded-full bg-gradient-to-r from-brand-500 to-brand-400 transition-[width] duration-500 ${
                  item.state === "paused" ? "opacity-50" : ""
                }`}
                style={{ width: `${Math.max(2, pct * 100)}%` }}
              />
            ) : (
              isDownloading && (
                <div className="relative h-full w-full overflow-hidden rounded-full">
                  <div className="shimmer absolute inset-0" />
                </div>
              )
            )}
          </div>
        ))}
    </div>
  );
}
