import { useEffect } from "react";
import { ClipboardPaste, X } from "lucide-react";
import { useStore } from "./store";
import { TitleBar } from "./components/TitleBar";
import { Sidebar } from "./components/Sidebar";
import { Toolbar } from "./components/Toolbar";
import { DownloadList } from "./components/DownloadList";
import { VideosView } from "./components/VideosView";
import { SettingsView } from "./components/SettingsView";
import { AddDownloadModal } from "./components/AddDownloadModal";

export default function App() {
  const init = useStore((s) => s.init);
  const ready = useStore((s) => s.ready);
  const filter = useStore((s) => s.filter);
  const adding = useStore((s) => s.adding);
  const openAdd = useStore((s) => s.openAdd);
  const closeAdd = useStore((s) => s.closeAdd);
  const clipboard = useStore((s) => s.clipboard);
  const dismissClipboard = useStore((s) => s.dismissClipboard);
  const add = () => openAdd();

  useEffect(() => {
    init();
  }, [init]);

  return (
    <div className="flex h-full flex-col overflow-hidden bg-ink-950 text-ink-100">
      <TitleBar />
      <div className="flex min-h-0 flex-1">
        <Sidebar onAdd={add} />
        <main className="flex min-w-0 flex-1 flex-col bg-ink-900">
          {filter === "settings" ? (
            <SettingsView />
          ) : filter === "videos" ? (
            <>
              <Toolbar onAdd={add} />
              <VideosView />
            </>
          ) : (
            <>
              <Toolbar onAdd={add} />
              {ready ? (
                <DownloadList onAdd={add} />
              ) : (
                <div className="flex flex-1 items-center justify-center text-ink-400">
                  Loading…
                </div>
              )}
            </>
          )}
        </main>
      </div>
      {clipboard && adding === null && (
        <div className="fixed bottom-5 left-1/2 z-40 flex w-[min(520px,90vw)] -translate-x-1/2 animate-fade-in items-center gap-3 rounded-xl border border-ink-700 bg-ink-850 p-3 shadow-panel">
          <ClipboardPaste size={18} className="shrink-0 text-brand-400" />
          <div className="min-w-0 flex-1">
            <p className="text-sm font-medium text-ink-100">Link copied</p>
            <p className="truncate text-xs text-ink-400">{clipboard.trim()}</p>
          </div>
          <button
            onClick={() => openAdd(clipboard)}
            className="shrink-0 rounded-lg bg-brand-500 px-3 py-1.5 text-sm font-semibold text-white hover:bg-brand-400"
          >
            Download…
          </button>
          <button
            onClick={dismissClipboard}
            aria-label="Dismiss"
            className="grid h-7 w-7 shrink-0 place-items-center rounded-lg text-ink-400 hover:bg-ink-800 hover:text-ink-100"
          >
            <X size={15} />
          </button>
        </div>
      )}
      {adding !== null && <AddDownloadModal initial={adding} onClose={closeAdd} />}
    </div>
  );
}
