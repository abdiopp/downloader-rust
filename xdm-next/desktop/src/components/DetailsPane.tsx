import { useState } from "react";
import { FolderOpen, Play } from "lucide-react";
import { useStore, type DetailsTab } from "../store";
import type { DownloadItem } from "../types";
import { api } from "../lib/api";
import { canResume, etaOf, isBusy, isDone } from "../lib/downloads";
import { formatBytes, formatEta, formatSpeed, progressOf } from "../lib/format";
import { Bar, statusText } from "./DownloadList";
import { Button } from "./Modal";
import { SpeedLimit } from "./SpeedLimit";

const TABS: [DetailsTab, string][] = [
  ["progress", "Progress"],
  ["connections", "Connections"],
  ["info", "Details"],
];

export function DetailsPane() {
  const { downloads, selected, detailsTab, showDetails } = useStore();
  const id = selected[selected.length - 1];
  const item = downloads.find((d) => d.id === id);

  return (
    <section
      aria-label="Download details"
      className="flex h-56 shrink-0 flex-col border-t border-ink-700 bg-ink-850"
    >
      {!item ? (
        <p className="m-auto text-[13px] text-ink-400">Select a download to see its details.</p>
      ) : (
        <>
          <div className="flex items-center gap-1 border-b border-ink-700 px-3">
            <div role="tablist" className="flex">
              {TABS.map(([key, label]) => (
                <button
                  key={key}
                  role="tab"
                  aria-selected={detailsTab === key}
                  onClick={() => showDetails(key)}
                  className={`-mb-px border-b-2 px-3 py-2 text-[13px] ${
                    detailsTab === key
                      ? "border-brand-500 font-medium text-ink-100"
                      : "border-transparent text-ink-400 hover:text-ink-100"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>
            <span className="ml-auto truncate pl-4 text-xs text-ink-400">
              {selected.length > 1 ? `${selected.length} selected, showing the last` : item.filename}
            </span>
          </div>
          <div role="tabpanel" className="min-h-0 flex-1 overflow-y-auto px-4 py-3">
            {detailsTab === "progress" && <Progress item={item} />}
            {detailsTab === "connections" && <Connections item={item} />}
            {detailsTab === "info" && <Info key={item.id} item={item} />}
          </div>
        </>
      )}
    </section>
  );
}

function Facts({ rows }: { rows: [string, React.ReactNode][] }) {
  return (
    <dl className="grid grid-cols-[max-content_minmax(0,1fr)] gap-x-4 gap-y-1 text-[13px]">
      {rows.map(([k, v]) => (
        <div key={k} className="contents">
          <dt className="text-ink-400">{k}</dt>
          <dd className="min-w-0 break-words tabular-nums text-ink-100">{v}</dd>
        </div>
      ))}
    </dl>
  );
}

function Progress({ item }: { item: DownloadItem }) {
  const notify = useStore((s) => s.notify);
  const eta = etaOf(item);
  const pct = progressOf(item.downloaded, item.total_size) * 100;
  const rows: [string, React.ReactNode][] = [
    ["Status", <span className={item.state === "failed" ? "text-rose-400" : ""}>{item.state === "downloading" ? "Receiving data" : statusText(item)}</span>],
    [
      "Downloaded",
      `${formatBytes(item.downloaded)}${item.total_size ? ` of ${formatBytes(item.total_size)} (${pct.toFixed(1)}%)` : ""}`,
    ],
  ];
  if (item.state === "downloading") {
    rows.push(["Speed", formatSpeed(item.speed)], ["Time left", eta == null ? "Unknown" : formatEta(eta)]);
  }
  if (!isDone(item)) rows.push(["Can resume", item.resumable ? "Yes" : "No, pausing starts it over"]);
  if (item.source === "torrent") {
    rows.push(["Peers", item.peers ?? 0], ["Uploaded", `${formatBytes(item.uploaded ?? 0)} (${formatSpeed(item.upload_speed ?? 0)})`]);
  }

  return (
    <div className="space-y-3">
      {!isDone(item) && <Bar item={item} className="h-2.5" />}
      <div className="flex gap-8">
        <div className="min-w-0 flex-1">
          <Facts rows={rows} />
        </div>
        {isDone(item) ? (
          <div className="flex shrink-0 items-start gap-2">
            <Button onClick={() => api.openPath(item.save_path).catch(notify)}>
              <Play size={14} /> Open
            </Button>
            <Button onClick={() => api.revealItem(item.save_path).catch(notify)}>
              <FolderOpen size={14} /> Show in folder
            </Button>
          </div>
        ) : (
          <div className="w-[330px] shrink-0 space-y-3">
            <SpeedGraph id={item.id} />
            {item.source !== "torrent" && (
              <div className="space-y-1">
                <div className="text-xs text-ink-400">Limit this download</div>
                <SpeedLimit
                  label="Limit this download"
                  value={item.speed_limit ?? 0}
                  onChange={(v) => api.setLimit(item.id, v).catch(notify)}
                />
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

const NONE: number[] = [];

/** The last minute or so of speed. */
function SpeedGraph({ id }: { id: string }) {
  const samples = useStore((s) => s.speeds[id]) ?? NONE;
  if (samples.length < 2) return null;
  const [w, h] = [330, 44];
  const top = Math.max(...samples, 1);
  const points = samples.map((v, i) => `${((i / (samples.length - 1)) * w).toFixed(1)},${(h - 1 - (v / top) * (h - 4)).toFixed(1)}`);
  return (
    <figure className="text-xs text-ink-400">
      <figcaption className="mb-1">Speed, peak {formatSpeed(top)}</figcaption>
      <svg viewBox={`0 0 ${w} ${h}`} width={w} height={h} role="img" aria-label={`Recent speed, peak ${formatSpeed(top)}`} className="border-b border-ink-700 text-brand-500">
        <polygon points={`0,${h} ${points.join(" ")} ${w},${h}`} fill="currentColor" opacity="0.14" />
        <polyline points={points.join(" ")} fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinejoin="round" />
      </svg>
    </figure>
  );
}

function Connections({ item }: { item: DownloadItem }) {
  const segs = item.segments ?? [];
  if (!segs.length) {
    const why = isDone(item)
      ? "This download is finished."
      : item.source === "torrent"
        ? `Torrents come from peers: ${item.peers ?? 0} connected now.`
        : item.source === "ytdlp"
          ? "The video helper manages its own connections."
          : "This file comes over a single connection.";
    return <p className="text-[13px] text-ink-400">{why}</p>;
  }
  const size = (s: (typeof segs)[number]) => Math.max(1, s.end - s.start + 1);
  return (
    <div className="space-y-3">
      <div>
        <div className="mb-1.5 text-xs text-ink-400">Where each connection is in the file</div>
        <div className="flex h-4 gap-px overflow-hidden rounded bg-ink-600" aria-hidden>
          {segs.map((s) => (
            <div key={s.start} className="min-w-0 bg-ink-750" style={{ flex: `${size(s)} 1 0` }}>
              <div
                className="h-full bg-brand-500 transition-[width] duration-500"
                style={{ width: `${Math.min(100, (s.downloaded / size(s)) * 100)}%` }}
              />
            </div>
          ))}
        </div>
      </div>
      <table className="w-full text-left text-[13px] tabular-nums">
        <thead className="text-xs text-ink-400">
          <tr>
            <th className="w-12 py-1 font-normal">No.</th>
            <th className="font-normal">Downloaded</th>
            <th className="font-normal">Part size</th>
            <th className="font-normal">Progress</th>
          </tr>
        </thead>
        <tbody className="text-ink-100">
          {segs.map((s, i) => (
            <tr key={s.start} className="border-t border-ink-800">
              <td className="py-1 text-ink-400">{i + 1}</td>
              <td>{formatBytes(s.downloaded)}</td>
              <td>{formatBytes(size(s))}</td>
              <td>
                {s.downloaded >= size(s)
                  ? "Complete"
                  : `${Math.floor((s.downloaded / size(s)) * 100)}%`}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function Info({ item }: { item: DownloadItem }) {
  const notify = useStore((s) => s.notify);
  const [link, setLink] = useState("");
  const rows: [string, React.ReactNode][] = [
    ["Address", <span className="select-text break-all">{item.url}</span>],
    ["Saved to", <span className="select-text break-all">{item.save_path}</span>],
    ["Added", new Date(item.created_at).toLocaleString()],
  ];
  if (item.referrer) rows.push(["From page", <span className="select-text break-all">{item.referrer}</span>]);
  if (item.expected_hash) {
    const result = item.hash_ok == null ? "not checked yet" : item.hash_ok ? "matches" : "doesn't match";
    rows.push(["Checksum", <span className="select-text break-all">{`${item.expected_hash} (${result})`}</span>]);
  }
  if (item.error) rows.push(["Error", <span className="select-text text-rose-400">{item.error}</span>]);

  return (
    <div className="space-y-3">
      <Facts rows={rows} />
      {canResume(item) && !isBusy(item) && item.source !== "torrent" && (
        <form
          className="flex max-w-2xl gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            api
              .setUrl(item.id, link.trim())
              .then(() => (setLink(""), api.resume(item.id)))
              .catch(notify);
          }}
        >
          <input
            id="replace-link"
            value={link}
            onChange={(e) => setLink(e.target.value)}
            aria-label="New link to the same file"
            placeholder="Link expired? Paste a new one to the same file; progress is kept"
            className="min-w-0 flex-1 rounded-md border border-ink-700 bg-ink-900 px-2.5 py-1.5 text-[13px] text-ink-100 outline-none placeholder:text-ink-500 focus:border-brand-500"
          />
          <Button disabled={!link.trim()}>Replace and resume</Button>
        </form>
      )}
    </div>
  );
}
