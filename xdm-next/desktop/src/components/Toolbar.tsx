import { Search, Plus } from "lucide-react";
import { useStore } from "../store";
import type { FilterKey } from "../types";

const TITLES: Record<FilterKey, string> = {
  all: "All Downloads",
  active: "Active",
  completed: "Completed",
  paused: "Paused & Failed",
  videos: "Detected Media",
  settings: "Settings",
};

export function Toolbar({ onAdd }: { onAdd: () => void }) {
  const filter = useStore((s) => s.filter);
  const search = useStore((s) => s.search);
  const setSearch = useStore((s) => s.setSearch);

  return (
    <div className="flex h-14 shrink-0 items-center gap-3 border-b border-ink-800 px-5">
      <h1 className="text-[15px] font-semibold tracking-tight text-ink-100">
        {TITLES[filter]}
      </h1>

      <div className="ml-auto flex items-center gap-2">
        {filter !== "videos" && (
          <div className="relative">
            <Search
              size={15}
              className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-ink-500"
            />
            <input
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="Search downloads"
              className="w-56 rounded-lg border border-ink-700 bg-ink-850 py-1.5 pl-8 pr-3 text-sm text-ink-100 placeholder:text-ink-500 outline-none transition focus:border-brand-500/60 focus:ring-2 focus:ring-brand-500/20"
            />
          </div>
        )}
        <button
          onClick={onAdd}
          className="flex items-center gap-1.5 rounded-lg border border-ink-700 bg-ink-800 px-3 py-1.5 text-sm font-medium text-ink-100 transition hover:border-ink-600 hover:bg-ink-750"
        >
          <Plus size={15} />
          Add
        </button>
      </div>
    </div>
  );
}
