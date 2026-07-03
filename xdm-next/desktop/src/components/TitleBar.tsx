import { useEffect, useState } from "react";
import { api } from "../lib/api";

const isMac =
  typeof navigator !== "undefined" && /Mac/.test(navigator.platform);

/** The XDM Next brand mark: a rounded gradient square with a download glyph. */
export function BrandMark({ size = 22 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 100 100" aria-hidden>
      <defs>
        <linearGradient id="bm" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#ff8d3d" />
          <stop offset="1" stopColor="#f54a2c" />
        </linearGradient>
      </defs>
      <rect width="100" height="100" rx="26" fill="url(#bm)" />
      <g fill="#fff">
        <rect x="43" y="24" width="14" height="34" rx="3" />
        <path d="M32 50 L50 70 L68 50 Z" />
        <rect x="30" y="72" width="40" height="9" rx="3" />
      </g>
    </svg>
  );
}

export function TitleBar() {
  const [port, setPort] = useState<number | null>(null);

  useEffect(() => {
    api.bridgePort().then(setPort).catch(() => setPort(null));
  }, []);

  return (
    <header
      className="drag flex h-11 shrink-0 items-center justify-between border-b border-ink-800 bg-ink-950/80 backdrop-blur"
      style={{ paddingLeft: isMac ? 78 : 14 }}
    >
      <div className="flex items-center gap-2">
        <BrandMark size={20} />
        <span className="text-[13px] font-semibold tracking-tight text-ink-100">
          XDM <span className="text-brand-400">Next</span>
        </span>
      </div>
      <div className="no-drag flex items-center gap-1.5 rounded-full border border-ink-800 bg-ink-900/60 py-1 pl-2 pr-2.5 mr-4 text-[11px] text-ink-300">
        <span className="relative flex h-2 w-2">
          <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-emerald-400/60" />
          <span className="relative inline-flex h-2 w-2 rounded-full bg-emerald-400" />
        </span>
        <span>Bridge{port ? ` · :${port}` : ""}</span>
      </div>
    </header>
  );
}
