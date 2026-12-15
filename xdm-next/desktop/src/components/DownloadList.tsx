import { useEffect, useMemo, useRef, useState } from "react";
import { ArrowDown, ArrowUp, CircleCheck, CirclePause, Clock3, Download, Loader2, ShieldCheck, TriangleAlert } from "lucide-react";
import { useStore, type SortKey } from "../store";
import type { DownloadItem } from "../types";
import { api } from "../lib/api";
import { canResume, categoryOf, etaOf, isBusy, isDone, matches, sorted } from "../lib/downloads";
import { formatBytes, formatEta, formatSpeed, progressOf, timeAgo } from "../lib/format";
import { RowMenu } from "./RowMenu";

const COLUMNS: { key: SortKey; label: string; right?: boolean }[] = [
  { key: "name", label: "File name" },
  { key: "size", label: "Size", right: true },
  { key: "status", label: "Status" },
  { key: "eta", label: "Time left", right: true },
  { key: "speed", label: "Speed", right: true },
  { key: "added", label: "Added", right: true },
];
const GRID = "grid grid-cols-[minmax(160px,1fr)_84px_minmax(150px,210px)_84px_92px_84px] items-center gap-3 px-3";

/** One short phrase for where a download stands. */
export function statusText(d: DownloadItem): string {
  if (isBusy(d) && d.note) return d.note;
  switch (d.state) {
    case "queued":
      return d.priority ? `Queued, ${d.priority > 0 ? "high" : "low"} priority` : "Queued";
    case "connecting":
      return d.source === "ytdlp" ? "Reading the page…" : "Connecting…";
    case "downloading":
      return d.total_size ? `${(progressOf(d.downloaded, d.total_size) * 100).toFixed(1)}%` : "Downloading";
    case "assembling":
      return "Finishing up…";
    case "paused":
      return d.auto_paused ? "Waiting for schedule" : "Paused";
    case "failed":
      return d.error || "Failed";
    case "completed":
      return d.hash_ok ? "Complete, verified" : "Complete";
  }
}

export function Bar({ item, className = "h-1" }: { item: DownloadItem; className?: string }) {
  const pct = progressOf(item.downloaded, item.total_size) * 100;
  const unknown = item.state === "assembling" || (isBusy(item) && !item.total_size);
  return (
    <div
      role="progressbar"
      aria-label={item.filename}
      aria-valuenow={unknown ? undefined : Math.round(pct)}
      className={`relative w-full overflow-hidden rounded-full bg-ink-750 ${className}`}
    >
      {unknown && item.state !== "queued" ? (
        <div className="shimmer absolute inset-0" />
      ) : (
        <div
          className={`h-full rounded-full transition-[width] duration-500 ${
            item.state === "downloading" ? "bg-brand-500" : "bg-ink-500"
          }`}
          style={{ width: `${pct}%` }}
        />
      )}
    </div>
  );
}

function StatusIcon({ d }: { d: DownloadItem }) {
  const size = 14;
  if (d.state === "completed")
    return d.hash_ok ? (
      <ShieldCheck size={size} className="shrink-0 text-emerald-400" />
    ) : (
      <CircleCheck size={size} className="shrink-0 text-emerald-400" />
    );
  if (d.state === "failed") return <TriangleAlert size={size} className="shrink-0 text-rose-400" />;
  if (d.state === "paused") return <CirclePause size={size} className="shrink-0 text-amber-400" />;
  if (d.state === "queued") return <Clock3 size={size} className="shrink-0 text-ink-400" />;
  if (d.state === "downloading") return <Download size={size} className="shrink-0 text-brand-400" />;
  return <Loader2 size={size} className="shrink-0 animate-spin text-brand-400" />;
}

export function DownloadList() {
  const { downloads, filter, search, sort, selected } = useStore();
  const { sortBy, select, openAdd, askRemove, notify } = useStore.getState();
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const anchor = useRef<string | null>(null);
  const body = useRef<HTMLDivElement>(null);

  const items = useMemo(
    () => sorted(downloads.filter((d) => matches(d, filter, search)), sort),
    [downloads, filter, search, sort]
  );
  const ids = items.map((d) => d.id);
  const chosen = new Set(selected);

  const pick = (id: string, e: { shiftKey: boolean; metaKey: boolean; ctrlKey: boolean }) => {
    const from = anchor.current ? ids.indexOf(anchor.current) : -1;
    if (e.shiftKey && from >= 0) {
      const to = ids.indexOf(id);
      const range = ids.slice(Math.min(from, to), Math.max(from, to) + 1);
      select([...range.filter((x) => x !== id), id]);
      return;
    }
    anchor.current = id;
    if (e.metaKey || e.ctrlKey)
      select(chosen.has(id) ? selected.filter((x) => x !== id) : [...selected, id]);
    else select([id]);
  };
  const activate = (d: DownloadItem) => {
    if (isDone(d)) api.openPath(d.save_path).catch(notify);
    else if (canResume(d)) api.resume(d.id);
    else api.pause(d.id);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    const at = ids.indexOf(selected[selected.length - 1]);
    const current = items[at];
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      const next = ids[Math.min(ids.length - 1, Math.max(0, at + (e.key === "ArrowDown" ? 1 : -1)))];
      if (next) {
        pick(next, { shiftKey: e.shiftKey, metaKey: false, ctrlKey: false });
        document.getElementById(`row-${next}`)?.scrollIntoView({ block: "nearest" });
      }
    } else if (e.key === "a" && (e.metaKey || e.ctrlKey)) select(ids);
    else if (e.key === "Enter" && current) activate(current);
    else if (e.key === " " && current && !isDone(current)) activate(current);
    else if ((e.key === "Delete" || e.key === "Backspace") && selected.length) askRemove(selected);
    else if (e.key === "Escape") select([]);
    else return;
    e.preventDefault();
  };

  // Keep the keyboard in the list when the view changes.
  useEffect(() => {
    if (document.activeElement === document.body) body.current?.focus({ preventScroll: true });
  }, [filter]);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div role="row" className={`${GRID} h-8 shrink-0 border-b border-ink-700 bg-ink-850 text-xs text-ink-400`}>
        {COLUMNS.map((c) => {
          const on = sort.key === c.key;
          const Arrow = sort.desc ? ArrowDown : ArrowUp;
          return (
            <button
              key={c.key}
              role="columnheader"
              aria-sort={on ? (sort.desc ? "descending" : "ascending") : "none"}
              onClick={() => sortBy(c.key)}
              className={`flex h-full items-center gap-1 whitespace-nowrap hover:text-ink-100 ${
                c.right ? "justify-end" : ""
              } ${on ? "font-medium text-ink-100" : ""}`}
            >
              {c.label}
              {on && <Arrow size={12} />}
            </button>
          );
        })}
      </div>

      <div
        ref={body}
        tabIndex={0}
        role="listbox"
        aria-label="Downloads"
        aria-multiselectable
        aria-activedescendant={selected.length ? `row-${selected[selected.length - 1]}` : undefined}
        onKeyDown={onKeyDown}
        onClick={(e) => e.target === e.currentTarget && select([])}
        className="min-h-0 flex-1 overflow-y-auto outline-none"
      >
        {items.length === 0 && <Empty filtered={downloads.length > 0} onAdd={() => openAdd()} />}
        {items.map((d) => {
          const category = categoryOf(d);
          const on = chosen.has(d.id);
          const eta = etaOf(d);
          const running = d.state === "downloading";
          return (
            <div
              key={d.id}
              id={`row-${d.id}`}
              role="option"
              aria-selected={on}
              onMouseDown={(e) => e.shiftKey && e.preventDefault()}
              onClick={(e) => pick(d.id, e)}
              onDoubleClick={() => activate(d)}
              onContextMenu={(e) => {
                e.preventDefault();
                if (!on) pick(d.id, { shiftKey: false, metaKey: false, ctrlKey: false });
                setMenu({ x: e.clientX, y: e.clientY });
              }}
              className={`list-row ${GRID} h-[34px] border-b border-ink-800 text-[13px] ${
                on ? "bg-brand-500/15" : "hover:bg-ink-850"
              }`}
            >
              <span className="flex min-w-0 items-center gap-2" title={d.filename}>
                <category.icon size={16} className={`shrink-0 ${category.color}`} />
                <span className="truncate text-ink-100">{d.filename}</span>
              </span>
              <span className="text-right tabular-nums text-ink-300">
                {d.total_size ? formatBytes(d.total_size) : ""}
              </span>
              <span className="flex min-w-0 items-center gap-2" title={statusText(d)}>
                <StatusIcon d={d} />
                <span
                  className={`tabular-nums ${running && d.total_size ? "w-11 shrink-0" : "truncate"} ${
                    d.state === "failed" ? "text-rose-400" : "text-ink-300"
                  }`}
                >
                  {statusText(d)}
                </span>
                {running && d.total_size > 0 && <Bar item={d} className="h-1.5" />}
              </span>
              <span className="text-right tabular-nums text-ink-300">{eta != null && formatEta(eta)}</span>
              <span className="text-right tabular-nums text-ink-100">
                {running && d.speed > 0 && formatSpeed(d.speed)}
              </span>
              <span className="whitespace-nowrap text-right text-ink-400">{timeAgo(d.created_at)}</span>
            </div>
          );
        })}
      </div>
      {menu && (
        <RowMenu at={menu} items={items.filter((d) => chosen.has(d.id))} onClose={() => setMenu(null)} />
      )}
    </div>
  );
}

function Empty({ filtered, onAdd }: { filtered: boolean; onAdd: () => void }) {
  return (
    <div className="pointer-events-none flex h-full flex-col items-center justify-center gap-1.5 p-6 text-center">
      <span className="mb-1 grid h-11 w-11 place-items-center rounded-full border-2 border-ink-600 text-ink-400">
        <ArrowDown size={20} />
      </span>
      <p className="text-sm font-medium text-ink-100">
        {filtered ? "Nothing here" : "No downloads yet"}
      </p>
      <p className="text-[13px] text-ink-400">
        {filtered
          ? "No downloads match this category or search."
          : "Paste a link, drop a torrent file on this window, or send one from your browser."}
      </p>
      {!filtered && (
        <button
          onClick={onAdd}
          className="pointer-events-auto mt-2 rounded-md bg-brand-500 px-3.5 py-1.5 text-[13px] font-medium text-white hover:bg-brand-600"
        >
          Add a download
        </button>
      )}
    </div>
  );
}
