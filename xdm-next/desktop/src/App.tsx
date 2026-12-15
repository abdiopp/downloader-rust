import { useEffect } from "react";
import { ClipboardPaste, X } from "lucide-react";
import { useStore } from "./store";
import { api } from "./lib/api";
import { TitleBar } from "./components/TitleBar";
import { Toolbar } from "./components/Toolbar";
import { Sidebar } from "./components/Sidebar";
import { DownloadList } from "./components/DownloadList";
import { DetailsPane } from "./components/DetailsPane";
import { StatusBar } from "./components/StatusBar";
import { VideosView } from "./components/VideosView";
import { SettingsView } from "./components/SettingsView";
import { AddDownloadModal } from "./components/AddDownloadModal";
import { VideoDialog } from "./components/VideoDialog";
import { RemoveDialog } from "./components/RemoveDialog";

/** Follow the chosen theme, or the system's. */
function useTheme(theme: string | undefined) {
  useEffect(() => {
    if (!theme) return;
    const system = matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark = theme === "dark" || (theme !== "light" && system.matches);
      document.documentElement.dataset.theme = dark ? "dark" : "light";
      localStorage.setItem("theme", document.documentElement.dataset.theme);
    };
    apply();
    system.addEventListener("change", apply);
    // The window frame follows; `null` hands it back to the system.
    api.setWindowTheme(theme === "dark" || theme === "light" ? theme : null).catch(() => {});
    return () => system.removeEventListener("change", apply);
  }, [theme]);
}

export default function App() {
  const { init, ready, filter, adding, video, removing, clipboard, toast, details, settings } = useStore();
  const { openAdd, closeAdd, dismissClipboard } = useStore.getState();

  useEffect(() => {
    init();
  }, [init]);
  useTheme(settings?.theme);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey)) return;
      if (e.key === "n") useStore.getState().openAdd();
      else if (e.key === "f") document.getElementById("search")?.focus();
      else if (e.key === ",") useStore.getState().openSettings();
      else return;
      e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <div className="flex h-full flex-col overflow-hidden bg-ink-950 text-ink-100">
      <TitleBar />
      <Toolbar />
      <div className="flex min-h-0 flex-1">
        <Sidebar />
        <main className="flex min-w-0 flex-1 flex-col bg-ink-900">
          {filter === "settings" ? (
            <SettingsView />
          ) : filter === "media" ? (
            <VideosView />
          ) : ready ? (
            <>
              <DownloadList />
              {details && <DetailsPane />}
            </>
          ) : null}
        </main>
      </div>
      <StatusBar />

      {toast && (
        <div
          role="status"
          className="fixed bottom-10 left-1/2 z-[60] max-w-[70vw] -translate-x-1/2 animate-fade-in rounded-lg bg-ink-100 px-4 py-2 text-[13px] text-ink-900 shadow-panel"
        >
          {toast}
        </div>
      )}
      {clipboard && adding === null && (
        <div className="fixed bottom-10 right-4 z-40 flex animate-fade-in items-center gap-3 rounded-lg border border-ink-700 bg-ink-850 p-3 shadow-panel">
          <ClipboardPaste size={17} className="text-brand-400" />
          <div className="max-w-64">
            <p className="text-[13px] font-medium">Links copied</p>
            <p className="truncate text-xs text-ink-400">{clipboard.trim().split("\n")[0]}</p>
          </div>
          <button
            onClick={() => openAdd(clipboard)}
            className="rounded-md bg-brand-500 px-3 py-1.5 text-[13px] font-medium text-white hover:bg-brand-600"
          >
            Add
          </button>
          <button onClick={dismissClipboard} aria-label="Dismiss" className="text-ink-400 hover:text-ink-100">
            <X size={15} />
          </button>
        </div>
      )}
      {adding !== null && <AddDownloadModal initial={adding} onClose={closeAdd} />}
      {video && <VideoDialog key={video.url + video.mediaId} request={video} />}
      {removing && <RemoveDialog ids={removing} />}
    </div>
  );
}
