import { create } from "zustand";
import type { DownloadItem, FilterKey, HelpersInfo, MediaItem, Settings } from "./types";
import { api } from "./lib/api";

export type SortKey = "name" | "size" | "status" | "eta" | "speed" | "added";
export interface Sort {
  key: SortKey;
  desc: boolean;
}

/** A video look-up in progress: a pasted page, or media the extension found. */
export interface VideoRequest {
  url: string;
  title?: string;
  mediaId?: string;
}

export type DetailsTab = "progress" | "connections" | "info";

/** Speed samples kept per download for the graph. */
const HISTORY = 90;

interface AppState {
  downloads: DownloadItem[];
  media: MediaItem[];
  settings: Settings | null;
  helpers: HelpersInfo | null;
  filter: FilterKey;
  search: string;
  sort: Sort;
  /** Ids of the selected rows; the last one clicked comes last. */
  selected: string[];
  details: boolean;
  detailsTab: DetailsTab;
  speeds: Record<string, number[]>;
  ready: boolean;
  /** Settings page to open on. */
  settingsTab: string;
  /** Links seen on the clipboard, waiting for the user to act on them. */
  clipboard: string | null;
  /** Text the "New download" dialog opens with; null while it's closed. */
  adding: string | null;
  video: VideoRequest | null;
  /** Ids waiting for the user to confirm their removal. */
  removing: string[] | null;
  /** A short message at the bottom of the window. */
  toast: string | null;

  init: () => Promise<void>;
  setFilter: (f: FilterKey) => void;
  openSettings: (tab?: string) => void;
  setSearch: (s: string) => void;
  sortBy: (key: SortKey) => void;
  select: (ids: string[]) => void;
  toggleDetails: () => void;
  showDetails: (tab: DetailsTab) => void;

  openAdd: (text?: string) => void;
  closeAdd: () => void;
  openVideo: (v: VideoRequest | null) => void;
  askRemove: (ids: string[] | null) => void;
  notify: (message: unknown) => void;
  dismissClipboard: () => void;
  clearMedia: () => Promise<void>;
  saveSettings: (s: Settings) => Promise<void>;
}

/** Window layout choices, remembered on this computer. */
const saved = (() => {
  try {
    return JSON.parse(localStorage.getItem("layout") ?? "{}");
  } catch {
    return {};
  }
})();
const remember = (patch: object) => {
  Object.assign(saved, patch);
  localStorage.setItem("layout", JSON.stringify(saved));
};

let toastTimer: ReturnType<typeof setTimeout> | undefined;
let started = false;

export const useStore = create<AppState>((set, get) => ({
  downloads: [],
  media: [],
  settings: null,
  helpers: null,
  filter: "all",
  search: "",
  sort: saved.sort ?? { key: "added", desc: true },
  selected: [],
  details: saved.details ?? true,
  detailsTab: "progress",
  speeds: {},
  ready: false,
  settingsTab: "general",
  clipboard: null,
  adding: null,
  video: null,
  removing: null,
  toast: null,

  async init() {
    // React's strict mode mounts twice in development.
    if (started) return;
    started = true;
    const refreshHelpers = () => api.getHelpers().then((helpers) => set({ helpers }));

    // Listen first, so nothing falls between the snapshot and the updates.
    api.onDownloadUpdated((item) =>
      set((s) => {
        const i = s.downloads.findIndex((d) => d.id === item.id);
        const downloads = s.downloads.slice();
        if (i === -1) downloads.unshift(item);
        else downloads[i] = item;
        if (item.state !== "downloading") return { downloads };
        const history = [...(s.speeds[item.id] ?? []), item.speed].slice(-HISTORY);
        return { downloads, speeds: { ...s.speeds, [item.id]: history } };
      })
    );
    api.onDownloadRemoved((id) =>
      set((s) => {
        const { [id]: _, ...speeds } = s.speeds;
        return {
          speeds,
          downloads: s.downloads.filter((d) => d.id !== id),
          selected: s.selected.filter((x) => x !== id),
        };
      })
    );
    api.onMediaChanged(() => api.getMedia().then((media) => set({ media })));
    api.onSettingsChanged((settings) => set({ settings }));
    api.onClipboardLinks((clipboard) => set({ clipboard }));
    api.onHelpersChanged(refreshHelpers);
    api.onFilesDropped(async (paths) => {
      for (const p of paths) {
        try {
          const n = await api.importFile(p);
          get().notify(`Added ${n} download${n === 1 ? "" : "s"}`);
        } catch (e) {
          get().notify(e);
        }
      }
    });

    const [downloads, media, settings] = await Promise.all([
      api.getDownloads(),
      api.getMedia(),
      api.getSettings(),
    ]);
    set({ downloads, media, settings, ready: true });
    refreshHelpers();
  },

  setFilter: (filter) => set({ filter, selected: [] }),
  openSettings: (settingsTab = "general") => set({ filter: "settings", settingsTab, selected: [] }),
  setSearch: (search) => set({ search }),
  sortBy(key) {
    const { sort } = get();
    // Names read best from A; everything else from the largest.
    const next = sort.key === key ? { key, desc: !sort.desc } : { key, desc: key !== "name" };
    remember({ sort: next });
    set({ sort: next });
  },
  select: (selected) => set({ selected }),
  toggleDetails() {
    remember({ details: !get().details });
    set({ details: !get().details });
  },
  showDetails(detailsTab) {
    remember({ details: true });
    set({ details: true, detailsTab });
  },

  openAdd: (text = "") => set({ adding: text, clipboard: null }),
  closeAdd: () => set({ adding: null }),
  openVideo: (video) => set({ video }),
  askRemove: (removing) => set({ removing: removing?.length ? removing : null }),
  notify(message) {
    const toast = String((message as Error)?.message || message);
    set({ toast });
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => set({ toast: null }), 6000);
  },
  dismissClipboard: () => set({ clipboard: null }),

  async clearMedia() {
    await api.clearMedia();
    set({ media: [] });
  },
  async saveSettings(s) {
    const before = get().settings;
    set({ settings: s });
    try {
      await api.setSettings(s);
    } catch (e) {
      set({ settings: before });
      throw e;
    }
  },
}));
