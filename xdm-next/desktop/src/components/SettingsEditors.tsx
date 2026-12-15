import { Plus, Trash2 } from "lucide-react";
import type { FolderRule, ScheduleEntry } from "../types";
import { Choice, TextField } from "./fields";

function AddButton({ onClick, children }: { onClick: () => void; children: React.ReactNode }) {
  return (
    <button
      onClick={onClick}
      className="flex items-center gap-1.5 text-xs font-medium text-brand-400 hover:text-brand-300"
    >
      <Plus size={13} />
      {children}
    </button>
  );
}

function RemoveButton({ onClick }: { onClick: () => void }) {
  return (
    <button
      onClick={onClick}
      aria-label="Remove"
      className="ml-auto grid h-7 w-7 shrink-0 place-items-center rounded-md text-ink-400 hover:bg-ink-750 hover:text-rose-400"
    >
      <Trash2 size={14} />
    </button>
  );
}

const replace = <T,>(list: T[], i: number, patch: Partial<T>) =>
  list.map((x, k) => (k === i ? { ...x, ...patch } : x));

/** "From this site / matching this name → that folder." */
export function FolderRules({
  rules,
  onChange,
}: {
  rules: FolderRule[];
  onChange: (r: FolderRule[]) => void;
}) {
  return (
    <div className="space-y-2 px-4 py-3">
      <div className="flex items-center justify-between">
        <div>
          <div className="text-sm text-ink-100">Folder rules</div>
          <div className="mt-0.5 text-xs text-ink-500">
            The first match wins. Give a site, a name pattern, or both.
          </div>
        </div>
        <AddButton onClick={() => onChange([...rules, { host: "", pattern: "", folder: "" }])}>
          Add rule
        </AddButton>
      </div>
      {rules.map((r, i) => (
        <div key={i} className="flex items-center gap-2 text-xs text-ink-500">
          <TextField
            className="w-0 flex-1"
            value={r.host}
            placeholder="example.com"
            onCommit={(host) => onChange(replace(rules, i, { host }))}
          />
          <TextField
            className="w-0 flex-1"
            value={r.pattern}
            placeholder="*.iso"
            onCommit={(pattern) => onChange(replace(rules, i, { pattern }))}
          />
          →
          <TextField
            className="w-0 flex-1"
            value={r.folder}
            placeholder="Folder"
            onCommit={(folder) => onChange(replace(rules, i, { folder }))}
          />
          <RemoveButton onClick={() => onChange(rules.filter((_, k) => k !== i))} />
        </div>
      ))}
    </div>
  );
}

const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const LIMITS: [number, string][] = [
  [250_000, "250 KB/s"],
  [1_000_000, "1 MB/s"],
  [5_000_000, "5 MB/s"],
  [0, "Unlimited"],
];

const toTime = (m: number) =>
  `${String(Math.floor(m / 60)).padStart(2, "0")}:${String(m % 60).padStart(2, "0")}`;
const fromTime = (t: string) => {
  const [h, m] = t.split(":").map(Number);
  return h * 60 + m;
};

/** Weekly time windows. */
export function ScheduleEditor({
  entries,
  onChange,
}: {
  entries: ScheduleEntry[];
  onChange: (e: ScheduleEntry[]) => void;
}) {
  const set = (i: number, patch: Partial<ScheduleEntry>) => onChange(replace(entries, i, patch));
  const add = (action: ScheduleEntry["action"]) =>
    onChange([
      ...entries,
      { enabled: true, days: 127, start: 0, end: 360, action, limit: 1_000_000 },
    ]);
  const time = (i: number, key: "start" | "end") => (
    <input
      type="time"
      aria-label={key === "start" ? "From" : "Until"}
      value={toTime(entries[i][key])}
      onChange={(e) => e.target.value && set(i, { [key]: fromTime(e.target.value) })}
      className="rounded-lg border border-ink-700 bg-ink-900 px-2 py-1 text-sm text-ink-100 outline-none focus:border-brand-500/60"
    />
  );
  return (
    <div className="space-y-3 px-4 py-3">
      {entries.map((e, i) => (
        <div key={i} className="space-y-2 rounded-lg border border-ink-800 bg-ink-900/40 p-3">
          <div className="flex flex-wrap items-center gap-2 text-xs text-ink-400">
            <span className="text-sm text-ink-100">
              {e.action === "download" ? "Download only from" : "Limit speed from"}
            </span>
            {time(i, "start")} to {time(i, "end")}
            {e.end <= e.start && <span>next day</span>}
            <RemoveButton onClick={() => onChange(entries.filter((_, k) => k !== i))} />
          </div>
          <div className="flex flex-wrap items-center gap-1">
            {DAYS.map((d, bit) => {
              const on = (e.days & (1 << bit)) !== 0;
              return (
                <button
                  key={d}
                  aria-pressed={on}
                  onClick={() => set(i, { days: e.days ^ (1 << bit) })}
                  className={`rounded-md px-2 py-1 text-xs font-medium ${
                    on ? "bg-brand-500 text-white" : "bg-ink-800 text-ink-400 hover:text-ink-200"
                  }`}
                >
                  {d}
                </button>
              );
            })}
          </div>
          {e.action === "limit" && (
            <Choice value={e.limit} options={LIMITS} onChange={(limit) => set(i, { limit })} />
          )}
        </div>
      ))}
      <div className="flex gap-4">
        <AddButton onClick={() => add("download")}>Download window</AddButton>
        <AddButton onClick={() => add("limit")}>Speed limit window</AddButton>
      </div>
    </div>
  );
}
