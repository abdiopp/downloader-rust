<p align="center">
  <img src="xdm-next/assets/logo.png" width="96" height="96" alt="XDM Next" />
</p>
<h1 align="center">XDM Next</h1>
<p align="center">A modern, fast download manager for <b>macOS</b> and <b>Windows</b> — multi-connection downloads, YouTube &amp; streaming-site support, BitTorrent, and a Chrome extension.</p>

---

The app lives in **[`xdm-next/`](xdm-next/)** — see **[xdm-next/README.md](xdm-next/README.md)** for the full overview, architecture, and build/run instructions.

## At a glance

- **Rust download engine** — multi-connection *segmented* HTTP downloads (IDM-style) with pause / resume and live per-connection progress.
- **YouTube &amp; 1000+ sites** — real qualities, subtitles, sound-only and playlists. **yt-dlp**, **ffmpeg** and **Deno** are inside the installer: users install nothing else.
- **BitTorrent** — magnet links &amp; `.torrent` files via the embedded **librqbit** engine, with a per-file picker for multi-file torrents and full torrent settings (DHT, UPnP, port, rate limits, seeding).
- **Tauri v2 + React/Tailwind** — one installer per system, with a light and a dark look.
- **Chrome extension** — puts a *Download video* button on videos, captures downloads, and hands them to the app over a local bridge.

## Quick start

```bash
cd xdm-next/desktop
npm install
npm run tauri dev      # run it
npm run tauri build    # make the installer
```

The extension is inside the app: **Settings → Browser → Show the extension folder**.
