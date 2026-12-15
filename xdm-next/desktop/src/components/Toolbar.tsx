import {
  CalendarClock,
  CirclePause,
  CirclePlay,
  CircleStop,
  Film,
  Link2,
  ListX,
  Magnet,
  PanelBottom,
  Settings,
  Trash2,
  type LucideIcon,
} from "lucide-react";
import { useStore } from "../store";
import { api } from "../lib/api";
import { canResume, isBusy, isDone } from "../lib/downloads";

function Tool({
  icon: Icon,
  label,
  title,
  color,
  disabled,
  pressed,
  onClick,
}: {
  icon: LucideIcon;
  label: string;
  title?: string;
  color: string;
  disabled?: boolean;
  pressed?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      onClick={onClick}
      disabled={disabled}
      aria-pressed={pressed}
      title={title ?? label}
      className={`flex h-[58px] min-w-[68px] flex-col items-center justify-center gap-1 rounded-lg px-2 text-ink-200 transition-colors enabled:hover:bg-ink-800 enabled:active:bg-ink-750 disabled:text-ink-600 ${
        pressed ? "bg-ink-800" : ""
      }`}
    >
      <Icon size={23} strokeWidth={1.75} className={disabled ? "" : color} />
      <span className="whitespace-nowrap text-[11.5px]">{label}</span>
    </button>
  );
}

const Divider = () => <span aria-hidden className="mx-1 h-9 w-px shrink-0 bg-ink-700" />;

export function Toolbar() {
  const { downloads, selected, filter, details, settingsTab } = useStore();
  const { openAdd, openVideo, openSettings, setFilter, askRemove, toggleDetails, notify } =
    useStore.getState();

  const picked = downloads.filter((d) => selected.includes(d.id));
  // With nothing selected, Resume and Stop act on everything.
  const resumable = picked.length ? picked.filter(canResume) : downloads.filter((d) => d.state === "paused");
  const busy = (picked.length ? picked : downloads).filter(isBusy);
  const settings = filter === "settings";
  const scheduling = settings && settingsTab === "automation";

  const addTorrent = async () => {
    const path = await api.pickLinkFile().catch(() => null);
    if (!path) return;
    if (/\.torrent$/i.test(path)) openAdd(path);
    else api.importFile(path).catch(notify);
  };

  return (
    <div
      role="toolbar"
      aria-label="Downloads"
      className="flex shrink-0 items-center gap-0.5 overflow-x-auto border-b border-ink-700 bg-ink-950 px-2 pb-1.5"
    >
      <Tool icon={Link2} label="Add URL" color="text-emerald-400" onClick={() => openAdd()} />
      <Tool
        icon={Film}
        label="Add video"
        title="Download a video, its sound or a playlist from a web page"
        color="text-rose-400"
        onClick={() => openVideo({ url: "" })}
      />
      <Tool
        icon={Magnet}
        label="Add torrent"
        title="Open a .torrent, metalink or link list file"
        color="text-violet-400"
        onClick={addTorrent}
      />
      <Divider />
      <Tool
        icon={CirclePlay}
        label={picked.length ? "Resume" : "Resume all"}
        color="text-emerald-400"
        disabled={!resumable.length}
        onClick={() =>
          picked.length ? resumable.forEach((d) => api.resume(d.id)) : api.resumeAll()
        }
      />
      <Tool
        icon={picked.length ? CirclePause : CircleStop}
        label={picked.length ? "Pause" : "Pause all"}
        color="text-amber-400"
        disabled={!busy.length}
        onClick={() => (picked.length ? busy.forEach((d) => api.pause(d.id)) : api.pauseAll())}
      />
      <Tool
        icon={Trash2}
        label="Delete"
        color="text-rose-400"
        disabled={!picked.length}
        onClick={() => askRemove(selected)}
      />
      <Tool
        icon={ListX}
        label="Clear finished"
        title="Take finished downloads off the list (the files stay)"
        color="text-sky-400"
        disabled={!downloads.some(isDone)}
        onClick={() => api.clearCompleted()}
      />
      <Divider />
      <Tool
        icon={CalendarClock}
        label="Scheduler"
        color="text-brand-400"
        pressed={scheduling}
        onClick={() => (scheduling ? setFilter("all") : openSettings("automation"))}
      />
      <Tool
        icon={Settings}
        label="Settings"
        color="text-sky-400"
        pressed={settings && !scheduling}
        onClick={() => (settings && !scheduling ? setFilter("all") : openSettings())}
      />
      <span className="flex-1" />
      <Tool
        icon={PanelBottom}
        label="Details"
        title="Show or hide the details of the selected download"
        color="text-ink-300"
        pressed={details}
        onClick={toggleDetails}
      />
    </div>
  );
}
