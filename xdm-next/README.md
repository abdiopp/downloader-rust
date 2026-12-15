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
- **YouTube & 1000+ streaming sites** — read with **yt-dlp** and joined with **ffmpeg**, both included in the installer. On a video page the extension surfaces the real video (title + best quality), not the page's junk media.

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
cd desktop
npm install
npm run tauri dev          # launches the app with hot-reloading UI
```

The first run downloads the helper programs (yt-dlp, ffmpeg, Deno; about 100 MB) pinned in `scripts/helpers.json` and checks their SHA-256.

Useful scripts:

| Command | What it does |
| --- | --- |
| `npm run dev` | Vite UI only (opens in a browser with a *simulated* engine — great for design work) |
| `npm run build` | Type-check + bundle the UI |
| `npm run tauri dev` | Full desktop app (Rust + UI) |
| `npm run tauri build` | Make the installer: one `.dmg` on macOS, one `setup.exe` on Windows |
| `npm run helpers` | Fetch the helper programs (runs by itself before `dev` and `build`) |
| `npm run icons` | Regenerate the icon set from `../assets/logo.png` |
| `cargo test -p xdm-engine` | Run engine unit tests |

> The UI auto-detects Tauri. Run `npm run dev` alone and it falls back to an in-memory mock backend so the whole interface is clickable in a plain browser.

## Installing the browser extension

1. Start the desktop app (it opens the bridge on `127.0.0.1:8597`).
2. Go to `chrome://extensions`, enable **Developer mode**, click **Load unpacked**, and select the folder that **Settings → Browser → Show the extension folder** shows (or `extension/` in this repository).
3. Browse normally — downloads of known file types and detected videos are handed to XDM Next. Point at a video for its *Download video* button; click the toolbar icon to see detected media and turn either off.

Works in Chrome, Edge, Brave, Vivaldi, Opera and other Chromium browsers.

## Engine notes

- **Segmentation** — a resumable download is split into *N* byte-range connections (`Settings → Connections per download`) written directly into their region of a preallocated `.xdmdownload` file, renamed on completion. A connection that finishes early takes over half of the largest remaining part.
- **Recovery** — dropped and stalled connections are replaced with increasing delays; `Retry-After` is honoured; servers that cap connections get as many as they accept; mirrors take over when a link dies.
- **Integrity** — progress only counts data actually written. If the file changed on the server (`If-Range`), or the server ignores ranges, the download restarts instead of mixing two versions. Checksums (MD5, SHA-1, SHA-256, SHA-512, CRC32) come from you, a metalink, or response headers.
- **Resume** — per-segment progress is persisted to `downloads.json` (written atomically, with a backup). *Replace link…* continues a download whose link has expired.
- **State** lives under the OS config dir (`~/Library/Application Support/xdm-next` on macOS, `%APPDATA%\xdm-next` on Windows).

### Features

| Area | What's there |
| --- | --- |
| **Link grabber** | Paste any text: links are found, checked for name and size, and listed. Expands `file[01-20].zip`, reads metalinks, and finds the files linked from a web page. |
| **Queue** | Priorities, *Start now*, per-site limit, a speed limit per download, pause/resume all. |
| **Automation** | Weekly download and speed-limit windows, watch folder (`.torrent`, `.metalink`/`.meta4`, `.txt`), clipboard watching (macOS), sleep, shut down or quit when finished. |
| **Files** | Folder rules by site and name, category folders, keep/replace/skip existing files, disk-space check. |
| **Archives** | Automatic extraction with a password list. Uses 7-Zip if installed, otherwise the system's `bsdtar`; multi-part archives need 7-Zip. |
| **Network** | HTTP(S), FTP with resume, HTTP/SOCKS5 proxy, live global speed limit. |

The bridge only answers browser extensions and local programs; requests from web pages are refused.

The engine's behaviour is tested against a deliberately broken server: `cargo test -p xdm-engine`.

### Videos

*Add video* (or the button the extension puts on videos) looks a page up with yt-dlp and lists what it really offers: resolutions with sizes, sound only (MP3, M4A, Opus, FLAC), subtitles, and the videos of a playlist.

**Helpers.** The installer carries yt-dlp, ffmpeg and Deno (which yt-dlp needs for YouTube) as their projects' own archives. On first launch the app checks and unpacks them into `helpers/` in its data folder; no system install is needed or preferred. yt-dlp is checked for updates daily, and at once when a video fails in a way that suggests it is out of date. New versions are verified against the release's SHA-256 list and tried out before they are used.

**Signing in.** Sites sometimes show a video only to signed-in visitors, and YouTube may ask to "confirm you're not a bot". Choose your browser under **Settings → Videos**, or start from the extension, which passes that site's cookies to the app. If the browser's cookies can't be read (macOS keeps them from other apps unless you allow XDM Next under **Privacy & Security → Full Disk Access**), the app tries without them.

## Installers

`npm run tauri build` makes the installer for the system it runs on. `.github/workflows/release.yml` makes all of them: run it by hand, or push a `v*` tag for a draft release.

They aren't signed with a paid certificate yet. On a Mac, open the app once, then allow it under **System Settings → Privacy & Security → Open Anyway**; on Windows, click **More info → Run anyway**. Set Tauri's signing variables (`APPLE_CERTIFICATE`, `APPLE_ID`, …) to get rid of that.

## Status

A working core with the features above. Not planned: per-site file-hoster plugins, premium accounts and captcha solving.
