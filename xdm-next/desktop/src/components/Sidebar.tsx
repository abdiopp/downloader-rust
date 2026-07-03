import {
  Plus,
  ListChecks,
  ArrowDownToLine,
  CircleCheck,
  CirclePause,
  Film,
  Settings as SettingsIcon,
} from "lucide-react";
import { useStore } from "../store";
import type { DownloadItem, FilterKey } from "../types";
import { formatSpeed } from "../lib/format";

const isActive = (d: DownloadItem) =>
  d.state === "downloading" ||
  d.state === "connecting" ||
  d.state === "queued" ||
  d.state === "assembling";

interface NavDef {
  key: FilterKey;
  label: string;
  icon: typeof ListChecks;
  count?: (d: DownloadItem[], mediaCount: number) => number;
}

const NAV: NavDef[] = [
  { key: "all", label: "All Downloads", icon: ListChecks, count: (d) => d.length },
  {
    key: "active",
    label: "Active",
    icon: ArrowDownToLine,
    count: (d) => d.filter(isActive).length,
  },
  {
    key: "completed",
    label: "Completed",
    icon: CircleCheck,
    count: (d) => d.filter((x) => x.state === "completed").length,
  },
  {
    key: "paused",
    label: "Paused",
    icon: CirclePause,
    count: (d) => d.filter((x) => x.state === "paused" || x.state === "failed").length,
  },
  {
    key: "videos",
    label: "Detected Media",
    icon: Film,
    count: (_d, m) => m,
  },
];

export function Sidebar({ onAdd }: { onAdd: () => void }) {
  const filter = useStore((s) => s.filter);
  const setFilter = useStore((s) => s.setFilter);
  const downloads = useStore((s) => s.downloads);
  const media = useStore((s) => s.media);

  const totalSpeed = downloads
    .filter((d) => d.state === "downloading")
    .reduce((sum, d) => sum + d.speed, 0);

  return (
    <aside className="flex w-60 shrink-0 flex-col border-r border-ink-800 bg-ink-950">
      <div className="p-3">
        <button
          onClick={onAdd}
          className="no-drag flex w-full items-center justify-center gap-2 rounded-lg bg-gradient-to-b from-brand-500 to-brand-600 px-3 py-2.5 text-sm font-semibold text-white shadow-glow transition hover:from-brand-400 hover:to-brand-500 active:scale-[0.98]"
        >
          <Plus size={16} strokeWidth={2.5} />
          New Download
        </button>
      </div>

      <div className="px-4 pb-1.5 pt-1 text-[10px] font-semibold uppercase tracking-wider text-ink-500">
        Library
      </div>
      <nav className="flex-1 space-y-0.5 px-2">
        {NAV.map((item) => {
          const active = filter === item.key;
          const count = item.count?.(downloads, media.length) ?? 0;
          return (
            <button
              key={item.key}
              onClick={() => setFilter(item.key)}
              className={`group relative flex w-full items-center gap-3 rounded-lg px-3 py-2 text-sm transition ${
                active
                  ? "bg-brand-500/10 text-ink-100"
                  : "text-ink-300 hover:bg-ink-850 hover:text-ink-100"
              }`}
            >
              {active && (
                <span className="absolute left-0 top-1/2 h-5 w-[3px] -translate-y-1/2 rounded-r-full bg-brand-500" />
              )}
              <item.icon
                size={17}
                className={active ? "text-brand-400" : "text-ink-400 group-hover:text-ink-200"}
              />
              <span className="flex-1 text-left">{item.label}</span>
              {count > 0 && (
                <span
                  className={`rounded-full px-2 py-0.5 text-[11px] font-medium tabular-nums ${
                    active ? "bg-brand-500/20 text-brand-300" : "bg-ink-800 text-ink-400"
                  }`}
                >
                  {count}
                </span>
              )}
            </button>
          );
        })}
      </nav>

      <div className="px-2 pb-2">
        <button
          onClick={() => setFilter("settings")}
          className={`group relative flex w-full items-center gap-3 rounded-lg px-3 py-2 text-sm transition ${
            filter === "settings"
              ? "bg-brand-500/10 text-ink-100"
              : "text-ink-300 hover:bg-ink-850 hover:text-ink-100"
          }`}
        >
          {filter === "settings" && (
            <span className="absolute left-0 top-1/2 h-5 w-[3px] -translate-y-1/2 rounded-r-full bg-brand-500" />
          )}
          <SettingsIcon
            size={17}
            className={filter === "settings" ? "text-brand-400" : "text-ink-400 group-hover:text-ink-200"}
          />
          Settings
        </button>
      </div>

      <div className="border-t border-ink-800 px-4 py-3">
        <div className="text-[11px] uppercase tracking-wide text-ink-500">
          Total speed
        </div>
        <div className="mt-0.5 font-mono text-sm text-brand-400">
          {totalSpeed > 0 ? formatSpeed(totalSpeed) : "Idle"}
        </div>
      </div>
    </aside>
  );
}
