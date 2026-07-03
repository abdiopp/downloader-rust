import { useEffect, useState } from "react";
import {
  Link2,
  FolderOpen,
  X,
  Download,
  Magnet,
  Loader2,
  CheckSquare,
  Square,
  ArrowLeft,
  TriangleAlert,
} from "lucide-react";
import { useStore } from "../store";
import { api } from "../lib/api";
import type { TorrentInfo } from "../types";
import { formatBytes } from "../lib/format";

type Stage = "input" | "loading" | "files";

function Shell({
  onClose,
  children,
}: {
  onClose: () => void;
  children: React.ReactNode;
}) {
  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 backdrop-blur-sm"
      onClick={onClose}
    >
      <div
        className="flex max-h-[88vh] w-[min(600px,92vw)] animate-fade-in flex-col overflow-hidden rounded-2xl border border-ink-700 bg-ink-850 shadow-panel"
        onClick={(e) => e.stopPropagation()}
      >
        {children}
      </div>
    </div>
  );
}

function Header({
  title,
  icon,
  onBack,
  onClose,
}: {
  title: string;
  icon: React.ReactNode;
  onBack?: () => void;
  onClose: () => void;
}) {
  return (
    <div className="flex items-center justify-between border-b border-ink-800 px-5 py-4">
      <h2 className="flex items-center gap-2 text-sm font-semibold text-ink-100">
        {onBack ? (
          <button
            onClick={onBack}
            className="grid h-6 w-6 place-items-center rounded-md text-ink-400 hover:bg-ink-800 hover:text-ink-100"
          >
            <ArrowLeft size={15} />
          </button>
        ) : (
          icon
        )}
        {title}
      </h2>
      <button
        onClick={onClose}
        className="grid h-7 w-7 place-items-center rounded-lg text-ink-400 hover:bg-ink-800 hover:text-ink-100"
      >
        <X size={16} />
      </button>
    </div>
  );
}

export function AddDownloadModal({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const addUrl = useStore((s) => s.addUrl);
  const addTorrent = useStore((s) => s.addTorrent);
  const settings = useStore((s) => s.settings);
  const saveSettings = useStore((s) => s.saveSettings);

  const [url, setUrl] = useState("");
  const [filename, setFilename] = useState("");
  const [stage, setStage] = useState<Stage>("input");
  const [info, setInfo] = useState<TorrentInfo | null>(null);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (open) {
      setUrl("");
      setFilename("");
      setStage("input");
      setInfo(null);
      setSelected(new Set());
      setError(null);
    }
  }, [open]);

  if (!open) return null;

  const trimmed = url.trim();
  const isTorrent =
    /^magnet:/i.test(trimmed) || /\.torrent(\?|$)/i.test(trimmed);
  const looksValid = isTorrent || /^(https?|ftp):\/\/\S+/i.test(trimmed);

  const changeFolder = async () => {
    const dir = await api.pickFolder(settings?.download_dir);
    if (dir && settings) await saveSettings({ ...settings, download_dir: dir });
  };
  const pickTorrent = async () => {
    const path = await api.pickTorrentFile();
    if (path) setUrl(path);
  };

  // ---- actions -----------------------------------------------------------
  const beginTorrent = async () => {
    setError(null);
    setStage("loading");
    try {
      const ti = await api.listTorrentFiles(trimmed);
      if (ti.files.length <= 1) {
        await addTorrent(trimmed); // single file — nothing to choose
        onClose();
        return;
      }
      setInfo(ti);
      setSelected(new Set(ti.files.map((f) => f.index)));
      setStage("files");
    } catch (e: any) {
      setError(String(e?.message || e));
    }
  };

  const start = () => {
    if (!looksValid) return;
    if (isTorrent) beginTorrent();
    else {
      addUrl(trimmed, filename.trim() || undefined);
      onClose();
    }
  };

  const downloadSelected = async () => {
    if (!info || selected.size === 0) return;
    const indices = [...selected].sort((a, b) => a - b);
    const all = indices.length === info.files.length;
    await addTorrent(trimmed, all ? undefined : indices);
    onClose();
  };

  const addAll = async () => {
    await addTorrent(trimmed);
    onClose();
  };

  const toggle = (i: number) =>
    setSelected((prev) => {
      const n = new Set(prev);
      if (n.has(i)) n.delete(i);
      else n.add(i);
      return n;
    });

  const selectedSize = info
    ? info.files
        .filter((f) => selected.has(f.index))
        .reduce((s, f) => s + f.length, 0)
    : 0;

  // ---- render ------------------------------------------------------------

  // Stage: fetching torrent metadata (or an error while doing so).
  if (stage === "loading") {
    return (
      <Shell onClose={onClose}>
        <Header title="New Download" icon={<Magnet size={16} className="text-brand-400" />} onClose={onClose} />
        <div className="flex flex-col items-center justify-center gap-3 px-6 py-12 text-center">
          {error ? (
            <>
              <div className="grid h-12 w-12 place-items-center rounded-2xl bg-rose-500/10">
                <TriangleAlert size={24} className="text-rose-400" />
              </div>
              <p className="text-sm font-medium text-ink-200">
                Couldn’t read the torrent
              </p>
              <p className="max-w-sm text-xs text-ink-500">{error}</p>
              <div className="mt-2 flex gap-2">
                <button
                  onClick={() => setStage("input")}
                  className="rounded-lg px-4 py-2 text-sm font-medium text-ink-300 hover:bg-ink-800 hover:text-ink-100"
                >
                  Back
                </button>
                <button
                  onClick={addAll}
                  className="rounded-lg bg-gradient-to-b from-brand-500 to-brand-600 px-4 py-2 text-sm font-semibold text-white shadow-glow hover:from-brand-400 hover:to-brand-500"
                >
                  Download all files
                </button>
              </div>
            </>
          ) : (
            <>
              <Loader2 size={28} className="animate-spin text-brand-400" />
              <p className="text-sm font-medium text-ink-200">
                Fetching torrent info…
              </p>
              <p className="max-w-sm text-xs text-ink-500">
                Reading metadata from peers. This can take a few seconds for
                magnet links.
              </p>
            </>
          )}
        </div>
      </Shell>
    );
  }

  // Stage: choose which files to download.
  if (stage === "files" && info) {
    return (
      <Shell onClose={onClose}>
        <Header
          title="Select files"
          icon={<Magnet size={16} className="text-brand-400" />}
          onBack={() => setStage("input")}
          onClose={onClose}
        />
        <div className="border-b border-ink-800 px-5 py-3">
          <p className="truncate text-sm font-medium text-ink-100" title={info.name}>
            {info.name}
          </p>
          <div className="mt-1 flex items-center gap-3 text-xs text-ink-500">
            <span>
              {info.files.length} files · {formatBytes(info.total_size)}
            </span>
            <span className="text-ink-700">·</span>
            <button
              onClick={() => setSelected(new Set(info.files.map((f) => f.index)))}
              className="text-brand-400 hover:text-brand-300"
            >
              All
            </button>
            <button
              onClick={() => setSelected(new Set())}
              className="text-brand-400 hover:text-brand-300"
            >
              None
            </button>
          </div>
        </div>

        <div className="min-h-0 flex-1 overflow-y-auto p-2">
          {info.files.map((f) => {
            const on = selected.has(f.index);
            return (
              <button
                key={f.index}
                onClick={() => toggle(f.index)}
                className="flex w-full items-center gap-3 rounded-lg px-3 py-2 text-left transition hover:bg-ink-800"
              >
                {on ? (
                  <CheckSquare size={17} className="shrink-0 text-brand-400" />
                ) : (
                  <Square size={17} className="shrink-0 text-ink-500" />
                )}
                <span
                  className={`min-w-0 flex-1 truncate text-sm ${
                    on ? "text-ink-100" : "text-ink-400"
                  }`}
                  title={f.path}
                >
                  {f.path}
                </span>
                <span className="shrink-0 font-mono text-xs tabular-nums text-ink-500">
                  {formatBytes(f.length)}
                </span>
              </button>
            );
          })}
        </div>

        <div className="flex items-center justify-between gap-2 border-t border-ink-800 bg-ink-900/50 px-5 py-4">
          <span className="text-xs text-ink-400">
            {selected.size} of {info.files.length} · {formatBytes(selectedSize)}
          </span>
          <button
            onClick={downloadSelected}
            disabled={selected.size === 0}
            className="flex items-center gap-2 rounded-lg bg-gradient-to-b from-brand-500 to-brand-600 px-4 py-2 text-sm font-semibold text-white shadow-glow transition hover:from-brand-400 hover:to-brand-500 disabled:cursor-not-allowed disabled:opacity-40 disabled:shadow-none"
          >
            <Download size={15} />
            Download {selected.size} file{selected.size !== 1 ? "s" : ""}
          </button>
        </div>
      </Shell>
    );
  }

  // Stage: URL / magnet input.
  return (
    <Shell onClose={onClose}>
      <Header title="New Download" icon={<Download size={16} className="text-brand-400" />} onClose={onClose} />
      <div className="space-y-4 p-5">
        <div>
          <div className="mb-1.5 flex items-center justify-between">
            <label className="block text-xs font-medium text-ink-300">
              URL or magnet link
            </label>
            <button
              onClick={pickTorrent}
              className="flex items-center gap-1 text-xs font-medium text-brand-400 transition hover:text-brand-300"
            >
              <Magnet size={12} />
              Add .torrent file
            </button>
          </div>
          <div className="relative">
            {isTorrent ? (
              <Magnet size={15} className="pointer-events-none absolute left-3 top-3 text-brand-400" />
            ) : (
              <Link2 size={15} className="pointer-events-none absolute left-3 top-3 text-ink-500" />
            )}
            <textarea
              autoFocus
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) start();
              }}
              placeholder="https://example.com/file.zip  ·  magnet:?xt=…"
              rows={2}
              className="w-full resize-none rounded-lg border border-ink-700 bg-ink-900 py-2.5 pl-9 pr-3 text-sm text-ink-100 placeholder:text-ink-500 outline-none transition focus:border-brand-500/60 focus:ring-2 focus:ring-brand-500/20"
            />
          </div>
          {isTorrent && (
            <p className="mt-1.5 flex items-center gap-1.5 text-xs text-brand-400">
              <Magnet size={12} />
              BitTorrent — you’ll be able to choose which files to download.
            </p>
          )}
        </div>

        {!isTorrent && (
          <div>
            <label className="mb-1.5 block text-xs font-medium text-ink-300">
              Save as <span className="text-ink-500">(optional)</span>
            </label>
            <input
              value={filename}
              onChange={(e) => setFilename(e.target.value)}
              placeholder="Leave blank to use the server filename"
              className="w-full rounded-lg border border-ink-700 bg-ink-900 px-3 py-2.5 text-sm text-ink-100 placeholder:text-ink-500 outline-none transition focus:border-brand-500/60 focus:ring-2 focus:ring-brand-500/20"
            />
          </div>
        )}

        <div>
          <label className="mb-1.5 block text-xs font-medium text-ink-300">
            Destination
          </label>
          <button
            onClick={changeFolder}
            className="flex w-full items-center gap-2 rounded-lg border border-ink-700 bg-ink-900 px-3 py-2.5 text-left text-sm text-ink-200 transition hover:border-ink-600"
          >
            <FolderOpen size={15} className="shrink-0 text-ink-400" />
            <span className="flex-1 truncate">
              {settings?.download_dir || "Downloads"}
            </span>
            <span className="shrink-0 text-xs text-brand-400">Change</span>
          </button>
        </div>
      </div>

      <div className="flex items-center justify-end gap-2 border-t border-ink-800 bg-ink-900/50 px-5 py-4">
        <button
          onClick={onClose}
          className="rounded-lg px-4 py-2 text-sm font-medium text-ink-300 transition hover:bg-ink-800 hover:text-ink-100"
        >
          Cancel
        </button>
        <button
          onClick={start}
          disabled={!looksValid}
          className="flex items-center gap-2 rounded-lg bg-gradient-to-b from-brand-500 to-brand-600 px-4 py-2 text-sm font-semibold text-white shadow-glow transition hover:from-brand-400 hover:to-brand-500 disabled:cursor-not-allowed disabled:opacity-40 disabled:shadow-none"
        >
          {isTorrent ? <Magnet size={15} /> : <Download size={15} />}
          {isTorrent ? "Choose files" : "Download"}
        </button>
      </div>
    </Shell>
  );
}
