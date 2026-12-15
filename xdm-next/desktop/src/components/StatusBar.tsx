import { useState } from "react";
import { ArrowDown, Gauge, Loader2, TriangleAlert } from "lucide-react";
import { useStore } from "../store";
import { formatBytes, formatSpeed } from "../lib/format";
import { matches } from "../lib/downloads";
import { SpeedLimit } from "./SpeedLimit";

export function StatusBar() {
  const { downloads, filter, search, selected, settings, helpers, saveSettings, openSettings, notify } =
    useStore();
  const [limiting, setLimiting] = useState(false);
  const running = downloads.filter((d) => d.state === "downloading");
  const speed = running.reduce((n, d) => n + d.speed, 0);
  const shown = downloads.filter((d) => matches(d, filter, search));
  const picked = downloads.filter((d) => selected.includes(d.id));
  const size = (list: typeof downloads) => formatBytes(list.reduce((n, d) => n + d.total_size, 0));
  const limit = settings?.speed_limit ?? 0;
  const missing = helpers?.ready && helpers.helpers.some((h) => h.origin === "missing");

  return (
    <footer className="relative flex h-7 shrink-0 items-center gap-4 border-t border-ink-700 bg-ink-950 px-3 text-xs tabular-nums text-ink-400">
      {filter !== "settings" && filter !== "media" && (
        <span>
          {picked.length > 1
            ? `${picked.length} selected, ${size(picked)}`
            : `${shown.length} download${shown.length === 1 ? "" : "s"}${shown.length ? `, ${size(shown)}` : ""}`}
        </span>
      )}
      {helpers && !helpers.ready && (
        <span className="flex items-center gap-1.5">
          <Loader2 size={12} className="animate-spin" /> Setting up the video tools, first launch only
        </span>
      )}
      {missing && (
        <button onClick={() => openSettings("videos")} className="flex items-center gap-1.5 text-amber-400 hover:underline">
          <TriangleAlert size={12} /> A video tool is missing
        </button>
      )}
      <span className="ml-auto flex items-center gap-1.5 text-ink-200" aria-live="off">
        {running.length > 0 && (
          <>
            <ArrowDown size={12} className="text-brand-400" />
            {running.length} downloading, {formatSpeed(speed)}
          </>
        )}
      </span>
      <button
        onClick={() => setLimiting(!limiting)}
        aria-expanded={limiting}
        className={`flex items-center gap-1.5 rounded px-1.5 py-0.5 hover:bg-ink-800 hover:text-ink-100 ${
          limit ? "text-brand-400" : ""
        }`}
      >
        <Gauge size={13} /> {limit ? `Limit ${formatSpeed(limit)}` : "No speed limit"}
      </button>
      {limiting && settings && (
        <>
          <div className="fixed inset-0 z-30" onClick={() => setLimiting(false)} />
          <div
            onKeyDown={(e) => e.key === "Escape" && setLimiting(false)}
            className="absolute bottom-8 right-2 z-30 w-[340px] space-y-2 rounded-lg border border-ink-700 bg-ink-850 p-3 shadow-panel"
          >
            <div className="text-[13px] font-medium text-ink-100">Limit all downloads together</div>
            <SpeedLimit
              label="Limit all downloads"
              value={limit}
              onChange={(v) => saveSettings({ ...settings, speed_limit: v }).catch(notify)}
            />
          </div>
        </>
      )}
    </footer>
  );
}
