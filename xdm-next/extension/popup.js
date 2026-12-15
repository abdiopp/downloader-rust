// Popup controller. Talks to the background service worker via
// chrome.runtime.sendMessage and re-renders on a ~1s poll while open.

(function () {
  'use strict';

  const el = {
    statusPill: document.getElementById('statusPill'),
    statusText: document.getElementById('statusText'),
    toggle: document.getElementById('toggle'),
    list: document.getElementById('list'),
    empty: document.getElementById('empty'),
    countChip: document.getElementById('countChip'),
    clearBtn: document.getElementById('clearBtn'),
  };

  // The content scripts watch this key.
  const videoButton = document.getElementById('videoButton');
  chrome.storage.local.get('videoButtonOff').then((s) => (videoButton.checked = !s.videoButtonOff));
  videoButton.addEventListener('change', () =>
    chrome.storage.local.set({ videoButtonOff: !videoButton.checked }),
  );

  let pollTimer = null;

  function send(msg) {
    return new Promise((resolve) => {
      try {
        chrome.runtime.sendMessage(msg, (res) => {
          // Swallow "receiving end does not exist" during worker restarts.
          void chrome.runtime.lastError;
          resolve(res || null);
        });
      } catch {
        resolve(null);
      }
    });
  }

  function formatSize(bytes) {
    if (!bytes || bytes <= 0) return '';
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    let n = bytes;
    let i = 0;
    while (n >= 1024 && i < units.length - 1) {
      n /= 1024;
      i += 1;
    }
    return `${n.toFixed(n >= 10 || i === 0 ? 0 : 1)} ${units[i]}`;
  }

  function renderStatus(state) {
    const connected = state && state.connected;
    el.statusPill.classList.remove('connected', 'error');
    if (connected) {
      el.statusPill.classList.add('connected');
      el.statusText.textContent = 'Connected';
    } else {
      el.statusPill.classList.add('error');
      el.statusText.textContent = 'App not running';
    }

    // The toggle reflects whether monitoring is active. Disable it if the
    // desktop app isn't reachable — there's nothing to toggle.
    el.toggle.checked = Boolean(state && state.enabled);
    el.toggle.disabled = !connected;
  }

  function renderList(list) {
    const items = Array.isArray(list) ? list : [];
    el.list.innerHTML = '';

    const hasItems = items.length > 0;
    el.empty.classList.toggle('hidden', hasItems);
    el.countChip.classList.toggle('hidden', !hasItems);
    el.clearBtn.classList.toggle('hidden', !hasItems);
    el.countChip.textContent = String(items.length);

    for (const item of items) {
      const row = document.createElement('div');
      row.className = 'vid';

      const meta = document.createElement('div');
      meta.className = 'meta';

      const name = document.createElement('div');
      name.className = 'name';
      name.textContent = item.text || item.file || 'Media';
      name.title = item.text || item.file || '';

      const size = document.createElement('div');
      size.className = 'size';
      size.textContent = formatSize(item.size);

      meta.appendChild(name);
      if (size.textContent) meta.appendChild(size);

      const actions = document.createElement('div');
      actions.className = 'actions';

      const btn = document.createElement('button');
      btn.className = 'btn btn-accent';
      btn.textContent = 'Download';
      if (item.source === 'ytdlp') {
        // Native <select> menus don't work inside extension popups on macOS
        // (they steal focus and close the popup), so open an in-popup overlay.
        btn.addEventListener('click', () => openQualityOverlay(item));
      } else {
        btn.addEventListener('click', async () => {
          btn.disabled = true;
          btn.textContent = 'Sent';
          await sendVid(item.id);
        });
      }
      actions.appendChild(btn);

      row.appendChild(meta);
      row.appendChild(actions);
      el.list.appendChild(row);
    }
  }

  const QUALITY_OPTIONS = [
    ['best', 'Best available', 'Highest resolution · MP4'],
    ['1080', '1080p', 'Full HD · MP4'],
    ['720', '720p', 'HD · MP4'],
    ['480', '480p', 'SD · MP4'],
    ['360', '360p', 'Low · MP4'],
    ['m4a', 'M4A', 'Audio only · best'],
  ];

  async function sendVid(id, quality) {
    await send({ type: 'vid', itemId: id, quality });
    setTimeout(refresh, 300);
  }

  function closeQualityOverlay() {
    const ex = document.getElementById('qview');
    if (ex) ex.remove();
    const wrap = document.querySelector('.wrap');
    if (wrap) wrap.style.display = '';
  }

  // An inline quality/format picker. It replaces the main view rather than
  // floating over it, so the popup sizes to fit (a fixed overlay would be
  // clipped to the popup's content height and cut options off).
  function openQualityOverlay(item) {
    closeQualityOverlay();
    const wrap = document.querySelector('.wrap');
    if (wrap) wrap.style.display = 'none';

    const view = document.createElement('div');
    view.className = 'qview';
    view.id = 'qview';

    const head = document.createElement('div');
    head.className = 'qview-head';

    const back = document.createElement('button');
    back.className = 'qback';
    back.textContent = '‹'; // ‹
    back.title = 'Back';
    back.addEventListener('click', closeQualityOverlay);

    const headText = document.createElement('div');
    headText.className = 'qhead-text';
    const title = document.createElement('div');
    title.className = 'qtitle';
    title.textContent = 'Choose quality';
    const sub = document.createElement('div');
    sub.className = 'qsubtitle';
    sub.textContent = item.text || item.file || '';
    sub.title = sub.textContent;
    headText.appendChild(title);
    headText.appendChild(sub);

    head.appendChild(back);
    head.appendChild(headText);
    view.appendChild(head);

    const listEl = document.createElement('div');
    listEl.className = 'qopts';
    for (const [value, label, detail] of QUALITY_OPTIONS) {
      const opt = document.createElement('button');
      opt.className = 'qopt';
      const l = document.createElement('span');
      l.className = 'qopt-label';
      l.textContent = label;
      const d = document.createElement('span');
      d.className = 'qopt-detail';
      d.textContent = detail;
      opt.appendChild(l);
      opt.appendChild(d);
      opt.addEventListener('click', async () => {
        closeQualityOverlay();
        await sendVid(item.id, value);
      });
      listEl.appendChild(opt);
    }
    view.appendChild(listEl);

    document.body.appendChild(view);
  }

  async function refresh() {
    const state = await send({ type: 'stat' });
    if (!state) {
      renderStatus({ connected: false, enabled: false });
      renderList([]);
      return;
    }
    renderStatus(state);
    renderList(state.list);
  }

  el.toggle.addEventListener('change', async () => {
    const state = await send({ type: 'cmd', enabled: el.toggle.checked });
    if (state) {
      renderStatus(state);
      renderList(state.list);
    }
  });

  el.clearBtn.addEventListener('click', async () => {
    await send({ type: 'clear' });
    renderList([]);
    setTimeout(refresh, 300);
  });

  // Initial render + poll while the popup is open.
  refresh();
  pollTimer = setInterval(refresh, 1000);

  window.addEventListener('unload', () => {
    if (pollTimer) clearInterval(pollTimer);
  });
})();
