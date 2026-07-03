import { create } from "zustand";
import type { DownloadItem, FilterKey, MediaItem, Settings } from "./types";
import { api } from "./lib/api";

interface AppState {
  downloads: DownloadItem[];
  media: MediaItem[];
  settings: Settings | null;
  filter: FilterKey;
  search: string;
  selectedId: string | null;
  connected: boolean; // bridge/engine reachable
  ready: boolean;

  init: () => Promise<void>;
  setFilter: (f: FilterKey) => void;
  setSearch: (s: string) => void;
  select: (id: string | null) => void;

  addUrl: (url: string, filename?: string) => Promise<void>;
  addTorrent: (input: string, onlyFiles?: number[]) => Promise<void>;
  pause: (id: string) => Promise<void>;
  resume: (id: string) => Promise<void>;
  retry: (id: string) => Promise<void>;
  remove: (id: string, deleteFile: boolean) => Promise<void>;
  grabMedia: (id: string, quality?: string) => Promise<void>;
  clearMedia: () => Promise<void>;
  refreshMedia: () => Promise<void>;
  saveSettings: (s: Settings) => Promise<void>;
}

export const useStore = create<AppState>((set, get) => ({
  downloads: [],
  media: [],
  settings: null,
  filter: "all",
  search: "",
  selectedId: null,
  connected: true,
  ready: false,

  async init() {
    const [downloads, media, settings] = await Promise.all([
      api.getDownloads(),
      api.getMedia(),
      api.getSettings(),
    ]);
    set({ downloads, media, settings, ready: true });

    // Live updates from the engine.
    api.onDownloadUpdated((item) => {
      set((state) => {
        const idx = state.downloads.findIndex((d) => d.id === item.id);
        if (idx === -1) return { downloads: [item, ...state.downloads] };
        const next = state.downloads.slice();
        next[idx] = item;
        return { downloads: next };
      });
    });
    api.onDownloadRemoved((id) => {
      set((state) => ({
        downloads: state.downloads.filter((d) => d.id !== id),
        selectedId: state.selectedId === id ? null : state.selectedId,
      }));
    });
    api.onMediaChanged(() => {
      get().refreshMedia();
    });
  },

  setFilter: (filter) => set({ filter }),
  setSearch: (search) => set({ search }),
  select: (selectedId) => set({ selectedId }),

  async addUrl(url, filename) {
    await api.addUrl(url, filename);
  },
  async addTorrent(input, onlyFiles) {
    await api.addTorrent(input, onlyFiles);
  },
  async pause(id) {
    await api.pause(id);
  },
  async resume(id) {
    await api.resume(id);
  },
  async retry(id) {
    await api.retry(id);
  },
  async remove(id, deleteFile) {
    await api.remove(id, deleteFile);
    set((state) => ({
      downloads: state.downloads.filter((d) => d.id !== id),
    }));
  },
  async grabMedia(id, quality) {
    await api.grabMedia(id, quality);
  },
  async clearMedia() {
    await api.clearMedia();
    set({ media: [] });
  },
  async refreshMedia() {
    const media = await api.getMedia();
    set({ media });
  },
  async saveSettings(s) {
    await api.setSettings(s);
    set({ settings: s });
  },
}));
