import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { DownloadItem } from "../types";
import { api } from "../lib/api";
import { useStore } from "../store";
import { canResume, isBusy, isDone } from "../lib/downloads";

interface Entry {
  label: string;
  run: () => void;
  danger?: boolean;
  checked?: boolean;
}

/** The menu of the selected rows. */
export function RowMenu({
  at,
  items,
  onClose,
}: {
  at: { x: number; y: number };
  items: DownloadItem[];
  onClose: () => void;
}) {
  const { askRemove, notify } = useStore.getState();
  const box = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ left: at.x, top: at.y });

  // Keep the whole menu on screen, and start the keyboard on its first entry.
  useEffect(() => {
    const r = box.current!.getBoundingClientRect();
    setPos({
      left: Math.max(8, Math.min(at.x, window.innerWidth - r.width - 8)),
      top: Math.max(8, Math.min(at.y, window.innerHeight - r.height - 8)),
    });
    box.current!.querySelector("button")?.focus();
  }, [at]);
  useEffect(() => {
    window.addEventListener("resize", onClose);
    return () => window.removeEventListener("resize", onClose);
  }, [onClose]);

  if (!items.length) return null;
  const one = items.length === 1 ? items[0] : null;
  const each = (list: DownloadItem[], f: (d: DownloadItem) => Promise<unknown>) => () =>
    list.forEach((d) => f(d).catch(notify));
  const resumable = items.filter(canResume);
  const busy = items.filter(isBusy);
  const open = items.filter((d) => !isDone(d));
  const restartable = items.filter((d) => !isBusy(d) && d.source !== "torrent");

  const groups: Entry[][] = [
    one && isDone(one)
      ? [
          { label: "Open", run: each([one], (d) => api.openPath(d.save_path)) },
          { label: "Show in folder", run: each([one], (d) => api.revealItem(d.save_path)) },
        ]
      : [],
    [
      ...(resumable.length ? [{ label: "Resume", run: each(resumable, (d) => api.resume(d.id)) }] : []),
      ...(busy.length ? [{ label: "Pause", run: each(busy, (d) => api.pause(d.id)) }] : []),
      ...(one && (canResume(one) || one.state === "queued")
        ? [{ label: "Start now, ahead of the queue", run: each([one], (d) => api.forceStart(d.id)) }]
        : []),
      ...(restartable.length
        ? [{ label: "Download again from scratch", run: each(restartable, (d) => api.restart(d.id)) }]
        : []),
    ],
    open.length
      ? [1, 0, -1].map((p) => ({
          label: `${["Low", "Normal", "High"][p + 1]} priority`,
          checked: open.every((d) => (d.priority ?? 0) === p),
          run: each(open, (d) => api.setPriority(d.id, p)),
        }))
      : [],
    [
      {
        label: one ? "Copy link" : "Copy links",
        run: () => navigator.clipboard?.writeText(items.map((d) => d.url).join("\n")).catch(notify),
      },
      ...(one && canResume(one) && one.source !== "torrent"
        ? [{ label: "Replace expired link…", run: () => replaceLink(one.id) }]
        : []),
    ],
    [{ label: "Delete…", danger: true, run: () => askRemove(items.map((d) => d.id)) }],
  ].filter((g) => g.length > 0);

  const onKeyDown = (e: React.KeyboardEvent) => {
    const all = [...box.current!.querySelectorAll("button")];
    const i = all.indexOf(document.activeElement as HTMLButtonElement);
    if (e.key === "Escape") onClose();
    else if (e.key === "ArrowDown") all[(i + 1) % all.length].focus();
    else if (e.key === "ArrowUp") all[(i - 1 + all.length) % all.length].focus();
    else return;
    e.preventDefault();
    e.stopPropagation();
  };

  return createPortal(
    <div
      className="fixed inset-0 z-40"
      onClick={onClose}
      onContextMenu={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <div
        ref={box}
        role="menu"
        onKeyDown={onKeyDown}
        style={pos}
        className="fixed min-w-56 divide-y divide-ink-700 rounded-lg border border-ink-700 bg-ink-850 shadow-panel"
      >
        {groups.map((g, i) => (
          <div key={i} className="p-1">
            {g.map((m) => (
              <button
                key={m.label}
                role="menuitem"
                onClick={m.run}
                className={`flex h-7 w-full items-center justify-between gap-4 rounded px-2.5 text-left text-[13px] outline-none hover:bg-ink-750 focus:bg-ink-750 ${
                  m.danger ? "text-rose-400" : "text-ink-100"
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
  );
}

/** Replacing a link happens in the details pane, next to the current one. */
function replaceLink(id: string) {
  const s = useStore.getState();
  s.select([id]);
  s.showDetails("info");
  // The field may only just be appearing.
  setTimeout(() => document.getElementById("replace-link")?.focus(), 50);
}
