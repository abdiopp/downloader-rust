import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { MoreHorizontal } from "lucide-react";
import type { DownloadItem } from "../types";
import { api } from "../lib/api";

const WIDTH = 220;

interface Entry {
  label: string;
  run: () => void;
  danger?: boolean;
  /** Leave the menu open after a click. */
  stay?: boolean;
  checked?: boolean;
}

/** The "…" menu of a download row. */
export function RowMenu({
  item,
  onReplaceLink,
}: {
  item: DownloadItem;
  onReplaceLink: () => void;
}) {
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  const [confirming, setConfirming] = useState(false);

  useEffect(() => {
    if (!at) return;
    const close = () => setAt(null);
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && close();
    // The menu is fixed on screen, so it must not outlive a scroll.
    window.addEventListener("scroll", close, true);
    window.addEventListener("resize", close);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("resize", close);
      window.removeEventListener("keydown", onKey);
    };
  }, [at]);

  const stopped = item.state === "paused" || item.state === "failed";
  const done = item.state === "completed";
  const torrent = item.source === "torrent";
  const priority = item.priority ?? 0;

  const groups: Entry[][] = [
    stopped || item.state === "queued"
      ? [{ label: "Start now", run: () => api.forceStart(item.id) }]
      : [],
    done
      ? []
      : [1, 0, -1].map((p) => ({
          label: `${["Low", "Normal", "High"][p + 1]} priority`,
          checked: priority === p,
          run: () => api.setPriority(item.id, p),
        })),
    [
      { label: "Copy link", run: () => void navigator.clipboard?.writeText(item.url) },
      ...(stopped && !torrent ? [{ label: "Replace link…", run: onReplaceLink }] : []),
      ...((stopped || done) && !torrent
        ? [{ label: "Download again from scratch", run: () => api.restart(item.id) }]
        : []),
    ],
    done
      ? [
          confirming
            ? { label: "Really delete?", danger: true, run: () => api.remove(item.id, true) }
            : { label: "Delete file", danger: true, stay: true, run: () => setConfirming(true) },
        ]
      : [],
  ].filter((g) => g.length > 0);

  const open = (e: React.MouseEvent) => {
    setConfirming(false);
    const r = e.currentTarget.getBoundingClientRect();
    const height = groups.flat().length * 32 + groups.length * 9;
    const below = r.bottom + 4 + height < window.innerHeight;
    setAt({ x: r.right - WIDTH, y: below ? r.bottom + 4 : Math.max(8, r.top - height - 4) });
  };

  return (
    <>
      <button
        onClick={open}
        title="More"
        aria-label="More actions"
        aria-haspopup="menu"
        aria-expanded={!!at}
        className="grid h-8 w-8 place-items-center rounded-lg text-ink-300 transition hover:bg-ink-700 hover:text-ink-100"
      >
        <MoreHorizontal size={16} />
      </button>
      {at &&
        createPortal(
        <div className="fixed inset-0 z-40" onClick={() => setAt(null)}>
          <div
            role="menu"
            style={{ left: at.x, top: at.y, width: WIDTH }}
            className="fixed divide-y divide-ink-700 rounded-xl border border-ink-700 bg-ink-850 shadow-panel"
          >
            {groups.map((g, i) => (
              <div key={i} className="p-1">
                {g.map((m) => (
                  <button
                    key={m.label}
                    role="menuitem"
                    onClick={(e) => {
                      if (m.stay) e.stopPropagation();
                      m.run();
                    }}
                    className={`flex h-8 w-full items-center justify-between rounded-lg px-2.5 text-left text-sm hover:bg-ink-750 ${
                      m.danger ? "text-rose-400" : "text-ink-200"
                    }`}
                  >
                    {m.label}
                    {m.checked && <span className="text-brand-400">✓</span>}
                  </button>
                ))}
              </div>
            ))}
          </div>
        </div>,
        document.body
      )}
    </>
  );
}
