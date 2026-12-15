import { Search } from "lucide-react";
import { useStore } from "../store";
import { IS_TAURI } from "../lib/api";
import { IS_MAC } from "../lib/downloads";

/** The brand mark: a rounded gradient square with a download glyph. */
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
  const search = useStore((s) => s.search);
  const setSearch = useStore((s) => s.setSearch);

  return (
    <header
      data-tauri-drag-region
      className="flex h-11 shrink-0 items-center gap-2 bg-ink-950 pr-3"
      // Room for the window buttons, which macOS draws over the page.
      style={{ paddingLeft: IS_MAC && IS_TAURI ? 82 : 14 }}
    >
      <BrandMark size={20} />
      <span data-tauri-drag-region className="text-[13px] font-semibold text-ink-100">
        XDM Next
      </span>
      <div className="relative ml-auto">
        <Search
          size={14}
          className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-ink-500"
        />
        <input
          id="search"
          type="search"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          onKeyDown={(e) => e.key === "Escape" && (setSearch(""), e.currentTarget.blur())}
          placeholder="Search downloads"
          aria-label="Search downloads"
          className="h-7 w-60 rounded-md border border-ink-700 bg-ink-900 pl-8 pr-2 text-[13px] text-ink-100 outline-none placeholder:text-ink-500 focus:border-brand-500"
        />
      </div>
    </header>
  );
}
