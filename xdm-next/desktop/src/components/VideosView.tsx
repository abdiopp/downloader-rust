import { useState } from "react";
import { Film, Download, Trash2, Puzzle, SlidersHorizontal } from "lucide-react";
import { useStore } from "../store";
import { formatBytes } from "../lib/format";
import { QualityDialog } from "./QualityDialog";
import type { MediaItem } from "../types";

export function VideosView() {
  const media = useStore((s) => s.media);
  const grabMedia = useStore((s) => s.grabMedia);
  const clearMedia = useStore((s) => s.clearMedia);
  const [picker, setPicker] = useState<MediaItem | null>(null);

  if (media.length === 0) {
    return (
      <div className="flex flex-1 flex-col items-center justify-center gap-4 px-8 text-center">
        <div className="grid h-16 w-16 place-items-center rounded-2xl bg-ink-850">
          <Puzzle size={28} className="text-brand-400" />
        </div>
        <div className="max-w-md">
          <p className="text-sm font-medium text-ink-200">
            No media detected yet
          </p>
          <p className="mt-1 text-xs leading-relaxed text-ink-500">
            Install the XDM Next browser extension, then play a video or audio
            stream in your browser. Detected media appears here and in the
            extension popup, ready to grab in the best available quality.
          </p>
        </div>
      </div>
    );
  }

  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <div className="flex items-center justify-between px-5 pt-4">
        <p className="text-xs text-ink-500">
          {media.length} item{media.length !== 1 && "s"} detected by the browser
          extension
        </p>
        <button
          onClick={clearMedia}
          className="flex items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-xs text-ink-400 transition hover:bg-ink-800 hover:text-ink-100"
        >
          <Trash2 size={13} />
          Clear
        </button>
      </div>

      <div className="flex flex-col gap-2 p-4 pt-3">
        {media.map((m) => (
          <div
            key={m.id}
            className="group flex animate-fade-in items-center gap-3 rounded-xl border border-ink-800 bg-ink-850 p-3 transition hover:border-ink-700 hover:bg-ink-800"
          >
            <div className="grid h-11 w-11 shrink-0 place-items-center rounded-xl bg-rose-500/10 text-rose-400">
              <Film size={20} />
            </div>
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2">
                <p className="truncate text-sm font-medium text-ink-100" title={m.text}>
                  {m.text}
                </p>
                {m.source === "ytdlp" && (
                  <span className="shrink-0 rounded-full bg-brand-500/15 px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-brand-400">
                    yt-dlp
                  </span>
                )}
              </div>
              <p className="mt-0.5 truncate text-xs text-ink-500">
                {m.source === "ytdlp"
                  ? "Best available quality · muxed to MP4"
                  : `${m.size > 0 ? formatBytes(m.size) : "Stream"} · ${m.file}`}
              </p>
            </div>
            {m.source === "ytdlp" ? (
              <button
                onClick={() => setPicker(m)}
                className="flex shrink-0 items-center gap-1.5 rounded-lg bg-gradient-to-b from-brand-500 to-brand-600 px-3 py-1.5 text-sm font-semibold text-white shadow-glow transition hover:from-brand-400 hover:to-brand-500"
              >
                <SlidersHorizontal size={14} />
                Quality
              </button>
            ) : (
              <button
                onClick={() => grabMedia(m.id)}
                className="flex shrink-0 items-center gap-1.5 rounded-lg bg-gradient-to-b from-brand-500 to-brand-600 px-3 py-1.5 text-sm font-semibold text-white shadow-glow transition hover:from-brand-400 hover:to-brand-500"
              >
                <Download size={14} />
                Grab
              </button>
            )}
          </div>
        ))}
      </div>

      <QualityDialog
        media={picker}
        onClose={() => setPicker(null)}
        onConfirm={(id, quality) => {
          grabMedia(id, quality);
          setPicker(null);
        }}
      />
    </div>
  );
}
