# XDM — Browser Extension (Manifest V3)

Browser companion for **Xtreme Download Manager (XDM)**. It watches downloads
and streaming media in Chrome and hands them off to the XDM **desktop app**,
which does the actual downloading.

The extension talks to the desktop app over a local HTTP bridge at
`http://127.0.0.1:8597`. **The XDM desktop app must be running** for the
extension to do anything — when it isn't reachable, the toolbar icon turns
monochrome and the popup shows an "App not running" state.

## What it does

- **Intercepts downloads** whose file type XDM is configured to handle
  (archives, installers, documents, media, etc.), cancels Chrome's own
  download, and sends the URL + cookies + headers to XDM instead.
- **Sniffs streaming media** (HLS `.m3u8`, DASH `.mpd`, `.mp4`, `.webm`, …) via
  `webRequest` and reports it to XDM so it can be grabbed.
- **Watches media sites** (YouTube, Vimeo, …) and forwards tab title changes so
  XDM can label detected videos.
- **Context menus**: "Download with XDM" (links / video / audio) and
  "Download image with XDM" (images).
- **Popup**: connection status, a master on/off toggle, and the list of
  detected media with per-item **Download** buttons and a **Clear list** action.

## Load unpacked

1. Open `chrome://extensions` in Chrome (or any Chromium browser).
2. Enable **Developer mode** (top-right toggle).
3. Click **Load unpacked**.
4. Select this folder:
   `xdm-next/extension/`.
5. Start the **XDM desktop app**. The toolbar icon turns colored once connected.

## Permissions

`downloads`, `cookies`, `webRequest`, `tabs`, `storage`, `contextMenus`,
`alarms`, and host access to `*://*/*` — all required to observe requests and
capture the cookies/headers XDM needs to resume a download server-side.

## Project layout

```
extension/
├── manifest.json          MV3 manifest (service worker = module)
├── popup.html/.css/.js     toolbar popup UI
├── error.html              shown when the desktop app isn't running
├── disabled.html           shown when monitoring is turned off
├── icons/                  colored + monochrome PNGs
├── README.md
└── src/
    ├── background.js        service-worker entry point
    ├── app.js              state + all Chrome event wiring
    ├── connector.js        HTTP bridge client + keep-alive polling
    ├── config.js           endpoints, icons, constants
    ├── util.js             pure helpers (hosts, headers, cookies)
    └── logger.js           prefixed console logger
```

No build step and no external dependencies — the browser runs the source
directly.
