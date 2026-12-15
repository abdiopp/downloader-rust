import { useState } from "react";
import { ChevronRight, CircleCheck, CircleDashed, Film, Layers, type LucideIcon } from "lucide-react";
import { useStore } from "../store";
import type { FilterKey, Group } from "../types";
import { CATEGORIES, matches } from "../lib/downloads";

const GROUPS: { key: Group; label: string; icon: LucideIcon }[] = [
  { key: "all", label: "All downloads", icon: Layers },
  { key: "unfinished", label: "Unfinished", icon: CircleDashed },
  { key: "finished", label: "Finished", icon: CircleCheck },
];

function Item({
  label,
  icon: Icon,
  color = "text-ink-400",
  count,
  active,
  indent,
  open,
  onToggle,
  onClick,
}: {
  label: string;
  icon: LucideIcon;
  color?: string;
  count: number;
  active: boolean;
  indent?: boolean;
  open?: boolean;
  onToggle?: () => void;
  onClick: () => void;
}) {
  return (
    <div
      className={`flex h-7 items-center rounded-md ${
        active ? "bg-brand-500/15 text-ink-100" : "text-ink-300 hover:bg-ink-800 hover:text-ink-100"
      }`}
    >
      {onToggle ? (
        <button
          onClick={onToggle}
          aria-expanded={open}
          aria-label={`${open ? "Hide" : "Show"} categories of ${label}`}
          className="grid h-7 w-6 shrink-0 place-items-center text-ink-500 hover:text-ink-100"
        >
          <ChevronRight size={13} className={`transition-transform ${open ? "rotate-90" : ""}`} />
        </button>
      ) : (
        <span className={indent ? "w-9 shrink-0" : "w-6 shrink-0"} />
      )}
      <button
        onClick={onClick}
        aria-current={active || undefined}
        className="flex h-full min-w-0 flex-1 items-center gap-2 pr-2 text-left text-[13px]"
      >
        <Icon size={15} className={`shrink-0 ${color}`} />
        <span className="flex-1 truncate">{label}</span>
        {count > 0 && <span className="text-xs tabular-nums text-ink-500">{count}</span>}
      </button>
    </div>
  );
}

export function Sidebar() {
  const { filter, setFilter, downloads, media } = useStore();
  const [open, setOpen] = useState<Record<Group, boolean>>({
    all: true,
    unfinished: false,
    finished: false,
  });
  const count = (f: FilterKey) => downloads.filter((d) => matches(d, f)).length;

  return (
    <nav
      aria-label="Categories"
      className="w-52 shrink-0 space-y-px overflow-y-auto border-r border-ink-700 bg-ink-950 p-2"
    >
      {GROUPS.map((g) => (
        <div key={g.key} className="space-y-px">
          <Item
            label={g.label}
            icon={g.icon}
            count={count(g.key)}
            active={filter === g.key}
            open={open[g.key]}
            onToggle={() => setOpen((o) => ({ ...o, [g.key]: !o[g.key] }))}
            onClick={() => setFilter(g.key)}
          />
          {open[g.key] &&
            CATEGORIES.map((c) => {
              const key: FilterKey = `${g.key}:${c.key}`;
              return (
                <Item
                  key={key}
                  indent
                  label={c.label}
                  icon={c.icon}
                  color={c.color}
                  count={count(key)}
                  active={filter === key}
                  onClick={() => setFilter(key)}
                />
              );
            })}
        </div>
      ))}
      <div className="!mt-2 border-t border-ink-700 pt-2">
        <Item
          label="Found in browser"
          icon={Film}
          color="text-rose-400"
          count={media.length}
          active={filter === "media"}
          onClick={() => setFilter("media")}
        />
      </div>
    </nav>
  );
}
