<p align="center">
  <img src="assets/logo.png" width="96" height="96" alt="XDM Next" />
</p>
<h1 align="center">XDM Next</h1>
<p align="center">A modern, fast download manager for <b>macOS</b> and <b>Windows</b> — with a Chrome extension for grabbing files and videos from the browser.</p>

---

XDM Next is a ground-up, modern rebuild of Xtreme Download Manager:

- **Rust download engine** — multi-connection *segmented* downloading with pause / resume / retry, resumable across app restarts.
- **Tauri v2 desktop app** — tiny native binaries for macOS & Windows, a clean React + Tailwind UI.
- **Local browser bridge** — an `axum` HTTP server on `127.0.0.1:8597` that the extension talks to (protocol-compatible with the classic XDM extension).
- **Manifest V3 Chrome extension** — captures downloads, sniffs streaming media (HLS/DASH/mp4), and hands them to the app.
- **YouTube & 1000+ streaming sites** — resolved with a bundled **yt-dlp** and muxed to MP4 with **ffmpeg**. On a video page the extension surfaces the real video (title + best quality), not the page's junk media.

## Repository layout

```
xdm-next/
├── assets/logo.png            # brand mark (source for the icon set)
├── desktop/                   # the Tauri desktop app
│   ├── crates/
│   │   ├── engine/            # pure-Rust download engine (no UI deps) + unit tests
│   │   └── bridge/            # axum server implementing the extension protocol
│   ├── src-tauri/             # Tauri app: commands, setup, event bridging
│   └── src/                   # React + TypeScript + Tailwind UI
└── extension/                 # Manifest V3 Chrome/Chromium extension
```

### How the pieces connect

```
 Browser (extension)                    Desktop app (Tauri)
 ┌─────────────────┐   HTTP :8597   ┌──────────────────────────────┐
 │ background SW   │ ─────────────▶ │ bridge (axum)                │
 │  · downloads    │   /download    │   └─▶ Manager (engine)        │
 │  · media sniff  │   /media       │          ├─ segmented HTTP    │
 │  · context menu │   /sync (poll) │          ├─ pause/resume      │
 └─────────────────┘ ◀───────────── │          └─ persist state     │
        popup            sync JSON   │ React UI ◀─ Tauri events      │
                                     └──────────────────────────────┘
```

## Running the desktop app (development)

Requirements: **Rust** (stable), **Node 18+**, and the platform WebView (built-in on macOS/Windows).

```bash
./scripts/fetch-ytdlp.sh   # vendor the yt-dlp binary (once) for YouTube support
cd desktop
npm install
npm run tauri dev          # launches the app with hot-reloading UI
```

> `ffmpeg` must be on your system (`brew install ffmpeg`) for video muxing.
>
> **yt-dlp:** for the fastest experience install it natively (`brew install yt-dlp` / `pipx install yt-dlp`) — the engine prefers a system copy because it starts in ~0.2s. The vendored PyInstaller binary in `desktop/src-tauri/binaries/` (from the fetch script) is a fallback: it's self-contained and fast **inside a notarized `.app`**, but as a loose dev binary macOS re-scans it on every launch (~30s startup), which is why a native install is preferred during development.

Useful scripts:

| Command | What it does |
| --- | --- |
| `npm run dev` | Vite UI only (opens in a browser with a *simulated* engine — great for design work) |
| `npm run build` | Type-check + bundle the UI |
| `npm run tauri dev` | Full desktop app (Rust + UI) |
| `npm run tauri build` | Produce installers: `.dmg`/`.app` (macOS), `.msi`/`.exe` (Windows) |
| `npm run icons` | Regenerate the icon set from `../assets/logo.png` |
| `cargo test -p xdm-engine` | Run engine unit tests |

> The UI auto-detects Tauri. Run `npm run dev` alone and it falls back to an in-memory mock backend so the whole interface is clickable in a plain browser.

## Installing the browser extension

1. Start the desktop app (it opens the bridge on `127.0.0.1:8597`).
2. Go to `chrome://extensions`, enable **Developer mode**, click **Load unpacked**, and select the `extension/` folder.
3. Browse normally — downloads of known file types and detected videos are handed to XDM Next. Click the toolbar icon to see detected media and toggle monitoring.

Works in Chrome, Edge, Brave, Vivaldi, Opera and other Chromium browsers.

## Engine notes

- **Segmentation** — a resumable download is split into *N* byte-range connections (`Settings → Connections per download`) written directly into their region of a preallocated `.xdmdownload` file, renamed on completion.
- **Resume** — per-segment progress is persisted to `downloads.json`, so pausing (or quitting) and resuming continues from where each segment left off. Servers that don't honour HTTP ranges fall back to a single stream.
- **State** lives under the OS config dir (`~/Library/Application Support/xdm-next` on macOS, `%APPDATA%\xdm-next` on Windows).

### Streaming sites (yt-dlp)

When the extension reports a watched video page (e.g. `youtube.com/watch?v=…`), the app adds a **yt-dlp** entry to *Detected Media*. Grabbing it runs the bundled `yt-dlp` with your `ffmpeg`, selecting a broadly-compatible H.264/AAC MP4 (falling back to best available) and muxing audio+video into a single file. Progress is parsed live from yt-dlp. This is how full-quality YouTube downloads work reliably — generic media sniffing can't, because YouTube serves ciphered, chunked, separate audio/video streams.

## Status

A working core: real segmented downloads, resume, the browser bridge, media detection, **YouTube/streaming download via yt-dlp+ffmpeg**, and the full UI. Further XDM features (in-app HLS/DASH muxing without yt-dlp, format conversion, scheduler) build naturally on the engine.
