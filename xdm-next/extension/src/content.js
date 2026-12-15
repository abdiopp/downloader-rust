// The "Download video" button over videos on web pages.
//
// It shows while the pointer is over a video, asks the desktop app what the
// page offers, and lists the qualities. Everything lives in a closed shadow
// root, so the page can't restyle it.

(() => {
  const MIN_WIDTH = 200;
  const MIN_HEIGHT = 120;
  const LINGER = 1800; // ms the button stays after the pointer leaves

  let ui = null; // built on first use: most pages have no video
  let video = null;
  let hideTimer = 0;
  let menuOpen = false;
  let dismissed = false;
  let lookup = 0;

  const send = (msg) =>
    new Promise((resolve) => {
      try {
        chrome.runtime.sendMessage(msg, (res) => {
          void chrome.runtime.lastError;
          resolve(res || null);
        });
      } catch {
        resolve(null); // the extension was reloaded or removed
      }
    });

  const CSS = `
    :host { all: initial; }
    .box { position: fixed; z-index: 2147483647; font: 13px/1.35 system-ui, sans-serif; color: #f2f4f8; }
    .box[hidden] { display: none; }
    .bar { display: flex; border-radius: 7px; overflow: hidden; background: #1c1f26; box-shadow: 0 2px 10px rgb(0 0 0 / .45); }
    button { all: unset; box-sizing: border-box; cursor: pointer; color: inherit; }
    button:focus-visible { outline: 2px solid #fb923c; outline-offset: -2px; }
    .go { display: flex; align-items: center; gap: 7px; padding: 7px 11px; font-weight: 600; }
    .go:hover, .x:hover, .item:hover { background: #343945; }
    .x { padding: 7px 9px; border-left: 1px solid #343945; color: #aab2c0; }
    .menu { margin-top: 5px; width: 236px; max-height: 300px; overflow-y: auto; border-radius: 8px; background: #1c1f26; box-shadow: 0 4px 18px rgb(0 0 0 / .5); }
    .menu:empty { display: none; }
    .item { display: flex; justify-content: space-between; gap: 12px; width: 100%; padding: 7px 12px; }
    .item span:last-child { color: #aab2c0; }
    .note { padding: 10px 12px; }
  `;

  function build() {
    const host = document.createElement('div');
    const root = host.attachShadow({ mode: 'closed' });
    const style = document.createElement('style');
    style.textContent = CSS;
    const box = document.createElement('div');
    box.className = 'box';
    box.hidden = true;
    box.innerHTML = `
      <div class="bar">
        <button class="go" type="button" aria-haspopup="menu">
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="#fb923c" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3v11m0 0-4.5-4.5M12 14l4.5-4.5M4 19h16"/></svg>
          Download video
        </button>
        <button class="x" type="button" aria-label="Hide until the page is reloaded" title="Hide until the page is reloaded">✕</button>
      </div>
      <div class="menu" role="menu"></div>`;
    root.append(style, box);
    const menu = box.querySelector('.menu');

    // The page's player mustn't see these clicks: it would pause or seek.
    for (const type of ['click', 'mousedown', 'mouseup', 'pointerdown', 'pointerup', 'dblclick'])
      box.addEventListener(type, (e) => e.stopPropagation());
    box.addEventListener('mouseenter', () => clearTimeout(hideTimer));
    box.addEventListener('mouseleave', hideSoon);
    box.querySelector('.go').addEventListener('click', () => (menuOpen ? closeMenu() : openMenu()));
    box.querySelector('.x').addEventListener('click', () => {
      dismissed = true;
      hide();
    });
    return { host, box, menu };
  }

  function place() {
    if (!video || ui.box.hidden) return;
    const r = video.getBoundingClientRect();
    if (!video.isConnected || r.bottom < 40 || r.top > innerHeight - 40) return hide();
    // Inside a fullscreen element, only its own descendants are visible.
    const parent = document.fullscreenElement && document.fullscreenElement !== video
      ? document.fullscreenElement
      : document.documentElement;
    if (ui.host.parentNode !== parent) parent.append(ui.host);
    ui.box.style.top = `${Math.max(8, r.top + 10)}px`;
    ui.box.style.right = `${Math.max(8, document.documentElement.clientWidth - r.right + 10)}px`;
  }

  function show(v) {
    ui ??= build();
    if (v !== video) closeMenu();
    video = v;
    ui.box.hidden = false;
    place();
    hideSoon();
  }
  function hide() {
    if (!ui) return;
    closeMenu();
    ui.box.hidden = true;
    video = null;
  }
  function hideSoon() {
    clearTimeout(hideTimer);
    if (!menuOpen) hideTimer = setTimeout(hide, LINGER);
  }

  function closeMenu() {
    menuOpen = false;
    lookup += 1;
    ui?.menu.replaceChildren();
  }
  function note(text) {
    const el = document.createElement('div');
    el.className = 'note';
    el.setAttribute('role', 'status');
    el.textContent = text;
    ui.menu.replaceChildren(el);
  }
  function item(label, detail, run) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'item';
    b.setAttribute('role', 'menuitem');
    for (const t of [label, detail]) {
      const s = document.createElement('span');
      s.textContent = t;
      b.append(s);
    }
    b.addEventListener('click', run);
    return b;
  }
  const megabytes = (n) =>
    !n ? '' : n >= 1 << 30 ? `${(n / (1 << 30)).toFixed(1)} GB` : `${Math.max(1, Math.round(n / (1 << 20)))} MB`;

  async function openMenu() {
    menuOpen = true;
    clearTimeout(hideTimer);
    const mine = ++lookup;
    note('Looking for qualities…');
    const url = location.href;
    const file = /^https?:/.test(video.currentSrc) ? video.currentSrc : '';
    const title = document.title;
    const res = await send({ type: 'video-info', url });
    if (mine !== lookup) return;

    const done = (r) => {
      note(r && !r.error ? 'Sent to XDM Next' : r?.error || "XDM Next isn't running. Start it and try again.");
      menuOpen = false;
      hideSoon();
    };
    const items = [];
    const info = res?.info;
    if (info && !info.playlist) {
      const grab = (quality) => async () =>
        done(await send({ type: 'video-grab', url: info.url || url, title: info.title || title, quality }));
      for (const q of info.qualities)
        items.push(item(`${q.height}p${q.fps > 30 ? ` ${q.fps}` : ''}`, megabytes(q.size), grab(String(q.height))));
      if (!info.qualities.length && !info.has_audio) items.push(item('Best available', '', grab('best')));
      if (info.has_audio) items.push(item('Sound only', 'MP3', grab('mp3')));
    } else if (file) {
      // The app knows no video on this page, but the player plays a plain file.
      items.push(item('This video file', '', async () => done(await send({ type: 'file-grab', url: file }))));
    }
    if (items.length) {
      ui.menu.replaceChildren(...items);
      return;
    }
    note(!res ? "XDM Next isn't running. Start it and try again." : res.error || 'No video found on this page.');
  }

  function videoAt(x, y) {
    // Players cover their video with controls, so look by position.
    for (const v of document.querySelectorAll('video')) {
      const r = v.getBoundingClientRect();
      if (r.width >= MIN_WIDTH && r.height >= MIN_HEIGHT && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom)
        return v;
    }
    return null;
  }

  let queued = false;
  document.addEventListener(
    'mousemove',
    (e) => {
      if (queued || dismissed || menuOpen) return;
      queued = true;
      setTimeout(() => {
        queued = false;
        const v = enabled && !dismissed && !menuOpen && videoAt(e.clientX, e.clientY);
        if (v) show(v);
      }, 120);
    },
    { passive: true, capture: true },
  );
  addEventListener('scroll', () => ui && place(), { passive: true, capture: true });
  addEventListener('resize', () => ui && place(), { passive: true });
  document.addEventListener(
    'mousedown',
    (e) => {
      // Presses on our own menu arrive here first, with the shadow host as
      // target. Closing now would remove the item before its click happens.
      if (menuOpen && e.target !== ui.host) {
        closeMenu();
        hideSoon();
      }
    },
    true,
  );
  document.addEventListener('keydown', (e) => e.key === 'Escape' && menuOpen && (closeMenu(), hideSoon()), true);

  // The popup's switch.
  let enabled = true;
  chrome.storage.local.get('videoButtonOff').then((s) => (enabled = !s.videoButtonOff));
  chrome.storage.onChanged.addListener((c) => {
    if (!c.videoButtonOff) return;
    enabled = !c.videoButtonOff.newValue;
    if (!enabled) hide();
  });
})();
