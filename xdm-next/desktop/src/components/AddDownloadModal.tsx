import { useState } from "react";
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
  ListChecks,
} from "lucide-react";
import { useStore } from "../store";
import { api } from "../lib/api";
import type { GrabbedLink, TorrentInfo } from "../types";
import { formatBytes } from "../lib/format";

type Stage = "input" | "loading" | "files" | "checking" | "links";

/** Matches the engine's idea of a link well enough to count them. */
const LINKS = /(?:https?:\/\/|ftp:\/\/|magnet:\?)[^\s"'<>`]+/gi;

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
  initial,
  onClose,
}: {
  initial: string;
  onClose: () => void;
}) {
  const addUrl = useStore((s) => s.addUrl);
  const addTorrent = useStore((s) => s.addTorrent);
  const settings = useStore((s) => s.settings);
  const saveSettings = useStore((s) => s.saveSettings);

  const [url, setUrl] = useState(initial);
  const [filename, setFilename] = useState("");
  const [stage, setStage] = useState<Stage>("input");
  const [info, setInfo] = useState<TorrentInfo | null>(null);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [error, setError] = useState<string | null>(null);

  const [hash, setHash] = useState("");
  const [links, setLinks] = useState<GrabbedLink[]>([]);
  const [folder, setFolder] = useState("");

  const trimmed = url.trim();
  const found = trimmed.match(LINKS) ?? [];
  const isTorrent =
    found.length <= 1 &&
    !/\s(?=\S*:)/.test(trimmed) &&
    (/^magnet:/i.test(trimmed) || /\.torrent(\?|$)/i.test(trimmed));
  const looksValid = isTorrent || found.length > 0;
  // Lists, number ranges and metalinks need expanding first.
  const isList =
    !isTorrent &&
    (found.length > 1 ||
      /\[\d+-\d+\]/.test(trimmed) ||
      /\.(metalink|meta4)(\?|$)/i.test(trimmed));

  const changeFolder = async () => {
    const dir = await api.pickFolder(settings?.download_dir);
    if (dir && settings) await saveSettings({ ...settings, download_dir: dir });
  };
  const pickFile = async () => {
    const path = await api.pickLinkFile();
    if (!path) return;
    if (/\.torrent$/i.test(path)) {
      setUrl(path);
      return;
    }
    try {
      await api.importFile(path);
      onClose();
    } catch (e: any) {
      setError(String(e?.message || e));
    }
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

  const checkLinks = async () => {
    setError(null);
    setStage("checking");
    try {
      const got = await api.grabLinks(trimmed);
      setLinks(got);
      setSelected(new Set(got.flatMap((l, i) => (l.error ? [] : [i]))));
      setStage("links");
    } catch (e: any) {
      setError(String(e?.message || e));
      setStage("input");
    }
  };

  const start = async () => {
    if (!looksValid) return;
    if (isTorrent) beginTorrent();
    else if (isList) checkLinks();
    else {
      try {
        await addUrl(found[0]!, filename.trim() || undefined, hash.trim() || undefined);
        onClose();
      } catch (e: any) {
        setError(String(e?.message || e));
      }
    }
  };

  const downloadLinks = async () => {
    await api.addLinks(
      links.filter((_, i) => selected.has(i)),
      folder.trim() || undefined
    );
    onClose();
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

  // Stage: looking up pasted links.
  if (stage === "checking") {
    return (
      <Shell onClose={onClose}>
        <Header title="New Download" icon={<ListChecks size={16} className="text-brand-400" />} onClose={onClose} />
        <div className="flex flex-col items-center gap-3 px-6 py-12 text-center">
          <Loader2 size={28} className="animate-spin text-brand-400" />
          <p className="text-sm font-medium text-ink-200">Checking links…</p>
          <p className="max-w-sm text-xs text-ink-500">
            Looking up names and sizes, and the files linked from web pages.
          </p>
        </div>
      </Shell>
    );
  }

  // Stage: choose which of the found links to download.
  if (stage === "links") {
    const size = links
      .filter((_, i) => selected.has(i))
      .reduce((s, l) => s + l.size, 0);
    const online = links.flatMap((l, i) => (l.error ? [] : [i]));
    return (
      <Shell onClose={onClose}>
        <Header
          title="Select links"
          icon={<ListChecks size={16} className="text-brand-400" />}
          onBack={() => setStage("input")}
          onClose={onClose}
        />
        <div className="flex items-center gap-3 border-b border-ink-800 px-5 py-3 text-xs text-ink-500">
          <span>
            {links.length} found · {online.length} available
          </span>
          <button onClick={() => setSelected(new Set(online))} className="text-brand-400 hover:text-brand-300">
            All
          </button>
          <button onClick={() => setSelected(new Set())} className="text-brand-400 hover:text-brand-300">
            None
          </button>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto p-2">
          {links.length === 0 && (
            <p className="px-3 py-8 text-center text-sm text-ink-400">No links found.</p>
          )}
          {links.map((l, i) => (
            <button
              key={l.url}
              disabled={!!l.error}
              onClick={() => toggle(i)}
              className="flex w-full items-center gap-3 rounded-lg px-3 py-2 text-left transition enabled:hover:bg-ink-800 disabled:cursor-not-allowed"
            >
              {l.error ? (
                <TriangleAlert size={17} className="shrink-0 text-rose-400" />
              ) : selected.has(i) ? (
                <CheckSquare size={17} className="shrink-0 text-brand-400" />
              ) : (
                <Square size={17} className="shrink-0 text-ink-500" />
              )}
              <span className="min-w-0 flex-1" title={l.url}>
                <span className={`block truncate text-sm ${l.error ? "text-ink-500" : "text-ink-100"}`}>
                  {l.filename}
                </span>
                {l.error && <span className="block truncate text-xs text-rose-400">{l.error}</span>}
              </span>
              <span className="shrink-0 font-mono text-xs tabular-nums text-ink-500">
                {l.error ? "" : l.source === "ytdlp" ? "Video" : l.size ? formatBytes(l.size) : "?"}
              </span>
            </button>
          ))}
        </div>
        <div className="flex items-center gap-3 border-t border-ink-800 bg-ink-900/50 px-5 py-4">
          <input
            value={folder}
            onChange={(e) => setFolder(e.target.value)}
            placeholder="Subfolder (optional)"
            className="min-w-0 flex-1 rounded-lg border border-ink-700 bg-ink-900 px-3 py-2 text-sm text-ink-100 placeholder:text-ink-500 outline-none focus:border-brand-500/60"
          />
          <button
            onClick={downloadLinks}
            disabled={selected.size === 0}
            className="flex shrink-0 items-center gap-2 rounded-lg bg-gradient-to-b from-brand-500 to-brand-600 px-4 py-2 text-sm font-semibold text-white shadow-glow transition hover:from-brand-400 hover:to-brand-500 disabled:cursor-not-allowed disabled:opacity-40 disabled:shadow-none"
          >
            <Download size={15} />
            Download {selected.size}
            {size > 0 && ` (${formatBytes(size)})`}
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
              Links
            </label>
            <button
              onClick={pickFile}
              className="flex items-center gap-1 text-xs font-medium text-brand-400 transition hover:text-brand-300"
            >
              <FolderOpen size={12} />
              Open torrent, metalink or list…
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
              placeholder={"https://example.com/file.zip\nhttps://example.com/part[01-20].rar\nmagnet:?xt=…"}
              rows={4}
              className="w-full resize-none rounded-lg border border-ink-700 bg-ink-900 py-2.5 pl-9 pr-3 text-sm text-ink-100 placeholder:text-ink-500 outline-none transition focus:border-brand-500/60 focus:ring-2 focus:ring-brand-500/20"
            />
          </div>
          {isList && (
            <p className="mt-1.5 flex items-center gap-1.5 text-xs text-brand-400">
              <ListChecks size={12} />
              You’ll be able to choose from the links found.
            </p>
          )}
          {error && stage === "input" && (
            <p className="mt-1.5 flex items-center gap-1.5 text-xs text-rose-400">
              <TriangleAlert size={12} />
              {error}
            </p>
          )}
          {isTorrent && (
            <p className="mt-1.5 flex items-center gap-1.5 text-xs text-brand-400">
              <Magnet size={12} />
              BitTorrent — you’ll be able to choose which files to download.
            </p>
          )}
        </div>

        {!isTorrent && !isList && (
          <div>
            <label className="mb-1.5 block text-xs font-medium text-ink-300">
              Checksum <span className="text-ink-500">(optional)</span>
            </label>
            <input
              value={hash}
              onChange={(e) => setHash(e.target.value)}
              placeholder="MD5, SHA-1, SHA-256, SHA-512 or CRC32"
              spellCheck={false}
              className="w-full rounded-lg border border-ink-700 bg-ink-900 px-3 py-2.5 font-mono text-sm text-ink-100 placeholder:font-sans placeholder:text-ink-500 outline-none transition focus:border-brand-500/60 focus:ring-2 focus:ring-brand-500/20"
            />
          </div>
        )}

        {!isTorrent && !isList && (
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
        {!isTorrent && !isList && (
          <button
            onClick={checkLinks}
            disabled={!looksValid}
            title="Look up the name and size, or find the files on a web page"
            className="rounded-lg px-4 py-2 text-sm font-medium text-ink-300 transition hover:bg-ink-800 hover:text-ink-100 disabled:opacity-40"
          >
            Check link
          </button>
        )}
        <button
          onClick={start}
          disabled={!looksValid}
          className="flex items-center gap-2 rounded-lg bg-gradient-to-b from-brand-500 to-brand-600 px-4 py-2 text-sm font-semibold text-white shadow-glow transition hover:from-brand-400 hover:to-brand-500 disabled:cursor-not-allowed disabled:opacity-40 disabled:shadow-none"
        >
          {isTorrent ? (
            <Magnet size={15} />
          ) : isList ? (
            <ListChecks size={15} />
          ) : (
            <Download size={15} />
          )}
          {isTorrent ? "Choose files" : isList ? "Check links" : "Download"}
        </button>
      </div>
    </Shell>
  );
}
