import { Film, Puzzle } from "lucide-react";
import { useStore } from "../store";
import { api } from "../lib/api";
import { formatBytes } from "../lib/format";
import { Button } from "./Modal";

/** Videos and sound the browser extension noticed. */
export function VideosView() {
  const { media, clearMedia, openVideo, notify } = useStore();

  if (media.length === 0) {
    return (
      <div className="flex flex-1 flex-col items-center justify-center gap-1.5 px-8 text-center">
        <Puzzle size={30} strokeWidth={1.5} className="mb-1 text-ink-400" />
        <p className="text-sm font-medium text-ink-100">Nothing found in your browser yet</p>
        <p className="max-w-md text-[13px] text-ink-400">
          With the browser extension added, videos and music you play show up here, ready to download.
        </p>
        <Button className="mt-2" onClick={() => useStore.getState().openSettings("browser")}>
          Add the extension
        </Button>
      </div>
    );
  }

  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <div className="sticky top-0 flex h-9 items-center justify-between border-b border-ink-700 bg-ink-850 px-3 text-xs text-ink-400">
        {media.length} found in your browser
        <button onClick={clearMedia} className="rounded px-2 py-1 hover:bg-ink-750 hover:text-ink-100">
          Clear
        </button>
      </div>
      {media.map((m) => {
        const page = m.source === "ytdlp";
        return (
          <div key={m.id} className="flex h-12 items-center gap-3 border-b border-ink-800 px-3 hover:bg-ink-850">
            <Film size={17} className="shrink-0 text-rose-400" />
            <div className="min-w-0 flex-1">
              <p className="truncate text-[13px] text-ink-100" title={m.text}>
                {m.text}
              </p>
              <p className="truncate text-xs text-ink-400">
                {page ? "Choose the quality next" : `${m.size > 0 ? `${formatBytes(m.size)}, ` : ""}${m.file}`}
              </p>
            </div>
            <Button
              onClick={() =>
                page ? openVideo({ url: m.url, title: m.text, mediaId: m.id }) : api.grabMedia(m.id).catch(notify)
              }
            >
              Download{page && "…"}
            </Button>
          </div>
        );
      })}
    </div>
  );
}
