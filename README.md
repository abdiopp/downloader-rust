<p align="center">
  <img src="xdm-next/assets/logo.png" width="96" height="96" alt="XDM Next" />
</p>
<h1 align="center">XDM Next</h1>
<p align="center">A modern, fast download manager for <b>macOS</b> and <b>Windows</b> — multi-connection downloads, YouTube &amp; streaming-site support, BitTorrent, and a Chrome extension.</p>

---

The app lives in **[`xdm-next/`](xdm-next/)** — see **[xdm-next/README.md](xdm-next/README.md)** for the full overview, architecture, and build/run instructions.

## At a glance

- **Rust download engine** — multi-connection *segmented* HTTP downloads (IDM-style) with pause / resume and live per-connection progress.
- **YouTube &amp; 1000+ sites** — resolved with a bundled **yt-dlp** and muxed with **ffmpeg**, with a quality picker.
- **BitTorrent** — magnet links &amp; `.torrent` files via the embedded **librqbit** engine, with a per-file picker for multi-file torrents and full torrent settings (DHT, UPnP, port, rate limits, seeding).
- **Tauri v2 + React/Tailwind** — tiny native binaries and a clean, modern UI.
- **Chrome extension** — captures downloads, detects streaming media, and hands them to the app over a local bridge.

## Quick start

```bash
cd xdm-next/desktop
../scripts/fetch-ytdlp.sh   # once — vendors yt-dlp for streaming support
npm install
npm run tauri dev
```

Load the browser extension from `xdm-next/extension/` via `chrome://extensions` → Developer mode → Load unpacked.
