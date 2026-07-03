import { useState } from "react";
import { X, Film, Music, Check, Download } from "lucide-react";
import type { MediaItem } from "../types";

interface QualityOption {
  key: string;
  label: string;
  detail: string;
  audio?: boolean;
}

const VIDEO_OPTIONS: QualityOption[] = [
  { key: "best", label: "Best available", detail: "Highest resolution · MP4" },
  { key: "2160", label: "2160p", detail: "4K Ultra HD · MP4" },
  { key: "1440", label: "1440p", detail: "2K QHD · MP4" },
  { key: "1080", label: "1080p", detail: "Full HD · MP4" },
  { key: "720", label: "720p", detail: "HD · MP4" },
  { key: "480", label: "480p", detail: "SD · MP4" },
  { key: "360", label: "360p", detail: "Low · MP4" },
];

const AUDIO_OPTIONS: QualityOption[] = [
  { key: "m4a", label: "M4A", detail: "Audio only · best", audio: true },
];

export function QualityDialog({
  media,
  onClose,
  onConfirm,
}: {
  media: MediaItem | null;
  onClose: () => void;
  onConfirm: (id: string, quality: string) => void;
}) {
  const [selected, setSelected] = useState("best");
  if (!media) return null;

  const Row = ({ opt }: { opt: QualityOption }) => {
    const active = selected === opt.key;
    return (
      <button
        onClick={() => setSelected(opt.key)}
        className={`flex w-full items-center gap-3 rounded-lg border px-3 py-2.5 text-left transition ${
          active
            ? "border-brand-500/60 bg-brand-500/10"
            : "border-ink-700 bg-ink-900 hover:border-ink-600"
        }`}
      >
        <div
          className={`grid h-8 w-8 shrink-0 place-items-center rounded-lg ${
            opt.audio ? "bg-violet-500/10 text-violet-400" : "bg-rose-500/10 text-rose-400"
          }`}
        >
          {opt.audio ? <Music size={15} /> : <Film size={15} />}
        </div>
        <div className="min-w-0 flex-1">
          <div className="text-sm font-medium text-ink-100">{opt.label}</div>
          <div className="text-xs text-ink-500">{opt.detail}</div>
        </div>
        {active && <Check size={16} className="shrink-0 text-brand-400" />}
      </button>
    );
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 backdrop-blur-sm"
      onClick={onClose}
    >
      <div
        className="flex max-h-[86vh] w-[min(520px,92vw)] animate-fade-in flex-col overflow-hidden rounded-2xl border border-ink-700 bg-ink-850 shadow-panel"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-start justify-between gap-3 border-b border-ink-800 px-5 py-4">
          <div className="min-w-0">
            <h2 className="text-sm font-semibold text-ink-100">Choose quality</h2>
            <p className="mt-0.5 truncate text-xs text-ink-500" title={media.text}>
              {media.text}
            </p>
          </div>
          <button
            onClick={onClose}
            className="grid h-7 w-7 shrink-0 place-items-center rounded-lg text-ink-400 hover:bg-ink-800 hover:text-ink-100"
          >
            <X size={16} />
          </button>
        </div>

        <div className="min-h-0 flex-1 space-y-1.5 overflow-y-auto px-5 py-4">
          <div className="mb-1 text-[11px] font-semibold uppercase tracking-wide text-ink-500">
            Video
          </div>
          {VIDEO_OPTIONS.map((o) => (
            <Row key={o.key} opt={o} />
          ))}
          <div className="mb-1 mt-3 text-[11px] font-semibold uppercase tracking-wide text-ink-500">
            Audio only
          </div>
          {AUDIO_OPTIONS.map((o) => (
            <Row key={o.key} opt={o} />
          ))}
        </div>

        <div className="flex items-center justify-between gap-2 border-t border-ink-800 bg-ink-900/50 px-5 py-4">
          <span className="text-xs text-ink-500">
            Downloaded in parallel & muxed with ffmpeg
          </span>
          <div className="flex gap-2">
            <button
              onClick={onClose}
              className="rounded-lg px-4 py-2 text-sm font-medium text-ink-300 transition hover:bg-ink-800 hover:text-ink-100"
            >
              Cancel
            </button>
            <button
              onClick={() => onConfirm(media.id, selected)}
              className="flex items-center gap-2 rounded-lg bg-gradient-to-b from-brand-500 to-brand-600 px-4 py-2 text-sm font-semibold text-white shadow-glow transition hover:from-brand-400 hover:to-brand-500"
            >
              <Download size={15} />
              Download
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
