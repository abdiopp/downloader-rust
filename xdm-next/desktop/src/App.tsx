import { useEffect, useState } from "react";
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
  const [addOpen, setAddOpen] = useState(false);

  useEffect(() => {
    init();
  }, [init]);

  return (
    <div className="flex h-full flex-col overflow-hidden bg-ink-950 text-ink-100">
      <TitleBar />
      <div className="flex min-h-0 flex-1">
        <Sidebar onAdd={() => setAddOpen(true)} />
        <main className="flex min-w-0 flex-1 flex-col bg-ink-900">
          {filter === "settings" ? (
            <SettingsView />
          ) : filter === "videos" ? (
            <>
              <Toolbar onAdd={() => setAddOpen(true)} />
              <VideosView />
            </>
          ) : (
            <>
              <Toolbar onAdd={() => setAddOpen(true)} />
              {ready ? (
                <DownloadList onAdd={() => setAddOpen(true)} />
              ) : (
                <div className="flex flex-1 items-center justify-center text-ink-400">
                  Loading…
                </div>
              )}
            </>
          )}
        </main>
      </div>
      <AddDownloadModal open={addOpen} onClose={() => setAddOpen(false)} />
    </div>
  );
}
