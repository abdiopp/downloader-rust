import { Inbox, Plus } from "lucide-react";
import { useStore } from "../store";
import { DownloadRow } from "./DownloadRow";
import type { DownloadItem } from "../types";

const isActive = (d: DownloadItem) =>
  ["downloading", "connecting", "queued", "assembling"].includes(d.state);

function matches(d: DownloadItem, filter: string, search: string): boolean {
  const byFilter =
    filter === "all"
      ? true
      : filter === "active"
      ? isActive(d)
      : filter === "completed"
      ? d.state === "completed"
      : filter === "paused"
      ? d.state === "paused" || d.state === "failed"
      : true;
  const bySearch =
    !search || d.filename.toLowerCase().includes(search.toLowerCase());
  return byFilter && bySearch;
}

export function DownloadList({ onAdd }: { onAdd?: () => void }) {
  const downloads = useStore((s) => s.downloads);
  const filter = useStore((s) => s.filter);
  const search = useStore((s) => s.search);

  const items = downloads.filter((d) => matches(d, filter, search));

  if (items.length === 0) {
    return (
      <div className="flex flex-1 flex-col items-center justify-center gap-4 text-center">
        <div className="grid h-16 w-16 place-items-center rounded-2xl border border-ink-800 bg-ink-850">
          <Inbox size={28} className="text-ink-500" />
        </div>
        <div>
          <p className="text-sm font-medium text-ink-200">
            {search ? "No matching downloads" : "Nothing here yet"}
          </p>
          <p className="mt-0.5 text-xs text-ink-500">
            {search
              ? "Try a different search term."
              : "Add a URL, magnet link, or use the browser extension."}
          </p>
        </div>
        {!search && onAdd && (
          <button
            onClick={onAdd}
            className="mt-1 flex items-center gap-2 rounded-lg bg-gradient-to-b from-brand-500 to-brand-600 px-4 py-2 text-sm font-semibold text-white shadow-glow transition hover:from-brand-400 hover:to-brand-500 active:scale-[0.98]"
          >
            <Plus size={15} strokeWidth={2.5} />
            New Download
          </button>
        )}
      </div>
    );
  }

  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <div className="flex flex-col gap-2 p-4">
        {items.map((d) => (
          <DownloadRow key={d.id} item={d} />
        ))}
      </div>
    </div>
  );
}
