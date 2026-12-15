// App: owns the extension's runtime state and all Chrome event wiring.
//
// State is sourced entirely from the bridge's sync payload. Monitoring is
// active only when the desktop app reports `enabled`, the user hasn't paused
// it, and the connector is currently connected.

import { Connector } from './connector.js';
import {
  ENDPOINTS,
  ICONS_COLOR,
  ICONS_MONO,
  POPUP_ENABLED,
  POPUP_ERROR,
  POPUP_DISABLED,
  STORAGE_USER_DISABLED,
  BADGE_COLOR,
} from './config.js';
import { log, warn } from './logger.js';
import {
  hostOf,
  pathOf,
  hostMatches,
  endsWithExt,
  headersToMap,
  findHeader,
  cookiesToString,
} from './util.js';

const CONTEXT_DOWNLOAD = 'xdm-download';
const CONTEXT_IMAGE = 'xdm-download-image';

export class App {
  constructor() {
    // Sync state (defaults mirror the bridge's shape until the first /sync).
    this.state = {
      enabled: false,
      fileExts: [],
      blockedHosts: [],
      matchingHosts: [],
      tabsWatcher: [],
      mediaTypes: [],
      requestFileExts: [],
      videoList: [],
    };

    this.connected = false;
    this.userDisabled = false;

    // De-dupe caches.
    this._seenMedia = new Set(); // sniffed media URLs already reported
    this._pendingRequests = new Map(); // requestId -> collected request headers
    this._watchedTabTitles = new Map(); // tabId -> last reported title

    this.connector = new Connector(
      (data) => this.onSync(data),
      (connected) => this.onConnectionChange(connected),
    );
  }

  // ---- lifecycle ---------------------------------------------------------

  async init() {
    const stored = await chrome.storage.local.get(STORAGE_USER_DISABLED);
    this.userDisabled = Boolean(stored[STORAGE_USER_DISABLED]);

    this.registerContextMenus();
    this.registerDownloadListener();
    this.registerWebRequestListeners();
    this.registerTabListener();
    this.registerMessageListener();
    this.registerContextMenuClick();

    this.connector.start();
    this.updateUi();
  }

  /** Monitoring is only active when app-enabled, not user-paused, connected. */
  get monitoring() {
    return this.state.enabled && !this.userDisabled && this.connected;
  }

  // ---- connector callbacks ----------------------------------------------

  onSync(data) {
    if (!data || typeof data !== 'object') return;
    this.state = {
      enabled: Boolean(data.enabled),
      fileExts: data.fileExts || [],
      blockedHosts: data.blockedHosts || [],
      matchingHosts: data.matchingHosts || [],
      tabsWatcher: data.tabsWatcher || [],
      mediaTypes: data.mediaTypes || [],
      requestFileExts: data.requestFileExts || [],
      videoList: data.videoList || [],
    };
    this.updateUi();
  }

  onConnectionChange(connected) {
    this.connected = connected;
    if (!connected) {
      warn('disconnected from XDM desktop app');
      this.notifyDisconnected();
    } else {
      log('connected to XDM desktop app');
    }
    this.updateUi();
  }

  notifyDisconnected() {
    // Reflect disconnection immediately in the toolbar UI.
    this.updateUi();
  }

  // ---- UI (badge / icon / popup) ----------------------------------------

  updateUi() {
    const count = this.state.videoList.length;
    chrome.action.setBadgeText({ text: count > 0 ? String(count) : '' });
    chrome.action.setBadgeBackgroundColor({ color: BADGE_COLOR });

    const active = this.monitoring;
    chrome.action.setIcon({ path: active ? ICONS_COLOR : ICONS_MONO }).catch(() => {});

    // Popup routing:
    //  - error.html    when the desktop app is unreachable
    //  - disabled.html when the desktop app itself reports monitoring off
    //  - popup.html    otherwise (incl. user-paused, so the toggle stays
    //                  reachable to re-enable)
    let popup = POPUP_ENABLED;
    if (!this.connected) popup = POPUP_ERROR;
    else if (!this.state.enabled) popup = POPUP_DISABLED;
    chrome.action.setPopup({ popup });
  }

  // ---- downloads.onDeterminingFilename ----------------------------------

  registerDownloadListener() {
    chrome.downloads.onDeterminingFilename.addListener((item, suggest) => {
      this.handleDownload(item).catch((e) => warn('download handler error', e));
      // We never rename here; if we intercept, we cancel/erase instead.
      return false;
    });
  }

  async handleDownload(item) {
    if (!this.monitoring) return;

    const url = item.finalUrl || item.url;
    // blob: and data: URLs only exist inside the page; the app can't fetch them.
    if (!/^(https?|ftp):/i.test(url || '')) return;

    const host = hostOf(url);
    if (hostMatches(host, this.state.blockedHosts)) return;

    const filename = item.filename || '';
    const matches =
      endsWithExt(filename, this.state.fileExts) || endsWithExt(pathOf(url), this.state.fileExts);
    if (!matches) return;

    log('intercepting download', url);

    // Hold Chrome's copy until the app has accepted the download, so nothing
    // is lost if the handoff fails.
    const paused = await chrome.downloads.pause(item.id).then(
      () => true,
      () => false,
    );

    const cookie = await this.getCookieString(url);
    const requestHeaders = {};
    if (item.referrer) requestHeaders['Referer'] = [item.referrer];
    const ua = navigator.userAgent;
    if (ua) requestHeaders['User-Agent'] = [ua];

    const responseHeaders = {};
    if (item.totalBytes && item.totalBytes > 0) {
      responseHeaders['Content-Length'] = [String(item.totalBytes)];
    }
    if (item.mime) responseHeaders['Content-Type'] = [item.mime];

    const accepted = await this.connector.postMessage(ENDPOINTS.download, {
      url,
      cookie,
      requestHeaders,
      responseHeaders,
      filename: filename.split(/[\\/]/).pop() || filename,
      fileSize: item.totalBytes && item.totalBytes > 0 ? item.totalBytes : 0,
      mimeType: item.mime || '',
    });

    if (!accepted) {
      warn('handoff failed; leaving the download to Chrome');
      if (paused) await chrome.downloads.resume(item.id).catch(() => {});
      return;
    }
    try {
      await chrome.downloads.cancel(item.id);
      await chrome.downloads.erase({ id: item.id });
    } catch (e) {
      warn('could not cancel/erase download', e);
    }
  }

  async getCookieString(url) {
    try {
      const cookies = await chrome.cookies.getAll({ url });
      return cookiesToString(cookies);
    } catch (e) {
      warn('cookie read failed', e);
      return '';
    }
  }

  // ---- webRequest media sniffing ----------------------------------------

  registerWebRequestListeners() {
    const filter = { urls: ['*://*/*'] };

    chrome.webRequest.onBeforeSendHeaders.addListener(
      (details) => {
        if (!this.monitoring) return;
        this._pendingRequests.set(details.requestId, details.requestHeaders || []);
        // Cap the cache so it can't grow unbounded.
        if (this._pendingRequests.size > 500) {
          const first = this._pendingRequests.keys().next().value;
          this._pendingRequests.delete(first);
        }
      },
      filter,
      ['requestHeaders', 'extraHeaders'],
    );

    chrome.webRequest.onHeadersReceived.addListener(
      (details) => {
        if (!this.monitoring) {
          this._pendingRequests.delete(details.requestId);
          return;
        }
        this.handleMedia(details).catch((e) => warn('media handler error', e));
        this._pendingRequests.delete(details.requestId);
      },
      filter,
      ['responseHeaders', 'extraHeaders'],
    );
  }

  async handleMedia(details) {
    const url = details.url;
    if (!url) return;

    const contentType = (findHeader(details.responseHeaders, 'Content-Type') || '')
      .split(';')[0]
      .trim()
      .toLowerCase();

    const pathMatches = endsWithExt(pathOf(url), this.state.requestFileExts);
    const typeMatches =
      contentType &&
      this.state.mediaTypes.map((t) => String(t).toLowerCase()).includes(contentType);

    if (!pathMatches && !typeMatches) return;

    // De-dupe repeated URLs.
    if (this._seenMedia.has(url)) return;
    this._seenMedia.add(url);
    if (this._seenMedia.size > 1000) this._seenMedia.clear();

    log('sniffed media', contentType || pathOf(url), url);

    const reqHeaders = this._pendingRequests.get(details.requestId) || [];
    const requestHeaders = headersToMap(reqHeaders); // keep all request headers
    const responseHeaders = headersToMap(details.responseHeaders, [
      'Content-Type',
      'Content-Length',
    ]);
    const cookie = await this.getCookieString(url);
    // Stream URLs are cryptic, so name them after the page.
    const tab = details.tabId >= 0 ? await chrome.tabs.get(details.tabId).catch(() => null) : null;

    this.connector.postMessage(ENDPOINTS.media, {
      url,
      title: pathMatches && !/\.(m3u8|mpd)$/.test(pathOf(url)) ? '' : (tab && tab.title) || '',
      pageUrl: (tab && tab.url) || '',
      cookie,
      requestHeaders,
      responseHeaders,
      contentType: findHeader(details.responseHeaders, 'Content-Type') || '',
    });
  }

  // ---- tabs.onUpdated ----------------------------------------------------

  registerTabListener() {
    chrome.tabs.onUpdated.addListener(async (tabId, changeInfo, tab) => {
      if (!this.monitoring) return;
      if (!tab || !tab.url) return;

      const host = hostOf(tab.url);
      if (!hostMatches(host, this.state.tabsWatcher)) return;

      const title = tab.title || '';
      // Report only when the title actually changes for a watched tab.
      const last = this._watchedTabTitles.get(tabId);
      if (changeInfo.title === undefined && last === title) return;
      if (!title) return;
      if (last === title) return;

      this._watchedTabTitles.set(tabId, title);
      this.connector.postMessage(ENDPOINTS.tabUpdate, {
        tabUrl: tab.url,
        tabTitle: title,
        cookie: await this.getCookieString(tab.url),
      });
    });

    chrome.tabs.onRemoved.addListener((tabId) => {
      this._watchedTabTitles.delete(tabId);
    });
  }

  // ---- context menus -----------------------------------------------------

  registerContextMenus() {
    chrome.runtime.onInstalled.addListener(() => this.buildContextMenus());
    chrome.runtime.onStartup.addListener(() => this.buildContextMenus());
    // Also build immediately for the current worker session.
    this.buildContextMenus();
  }

  buildContextMenus() {
    chrome.contextMenus.removeAll(() => {
      chrome.contextMenus.create({
        id: CONTEXT_DOWNLOAD,
        title: 'Download with XDM Next',
        contexts: ['link', 'video', 'audio'],
      });
      chrome.contextMenus.create({
        id: CONTEXT_IMAGE,
        title: 'Download image with XDM Next',
        contexts: ['image'],
      });
    });
  }

  registerContextMenuClick() {
    chrome.contextMenus.onClicked.addListener((info) => {
      const url =
        info.linkUrl || info.srcUrl || info.pageUrl || '';
      if (!url) return;
      this.downloadUrl(url).catch((e) => warn('context download error', e));
    });
  }

  /** Ask the app about a page's video, signed in as the browser is. */
  async videoRequest({ type, url, title, quality }) {
    const cookie = await this.getCookieString(url);
    const path = type === 'video-info' ? ENDPOINTS.videoInfo : ENDPOINTS.videoGrab;
    return this.connector.ask(path, { url, title, quality, cookie });
  }

  async downloadUrl(url, referrer) {
    const cookie = await this.getCookieString(url);
    const requestHeaders = {};
    if (referrer) requestHeaders['Referer'] = [referrer];
    const ua = navigator.userAgent;
    if (ua) requestHeaders['User-Agent'] = [ua];

    return this.connector.postMessage(ENDPOINTS.download, {
      url,
      cookie,
      requestHeaders,
      responseHeaders: {},
      filename: '',
      fileSize: 0,
      mimeType: '',
    });
  }

  // ---- popup message passing --------------------------------------------

  registerMessageListener() {
    chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
      if (!msg || !msg.type) return false;

      switch (msg.type) {
        case 'stat':
          sendResponse({
            enabled: this.monitoring,
            connected: this.connected,
            userDisabled: this.userDisabled,
            list: this.state.videoList,
          });
          return false;

        case 'cmd':
          this.setUserEnabled(Boolean(msg.enabled)).then(() => {
            sendResponse({
              enabled: this.monitoring,
              connected: this.connected,
              userDisabled: this.userDisabled,
              list: this.state.videoList,
            });
          });
          return true; // async response

        case 'vid':
          this.connector.postMessage(ENDPOINTS.vid, {
            vid: msg.itemId,
            quality: msg.quality,
          });
          sendResponse({ ok: true });
          return false;

        // The video button on web pages (src/content.js).
        case 'video-info':
        case 'video-grab':
          this.videoRequest(msg).then(sendResponse);
          return true; // async response

        case 'file-grab':
          this.downloadUrl(msg.url, sender.url).then((ok) => sendResponse(ok ? {} : null));
          return true; // async response

        case 'clear':
          this.connector.postMessage(ENDPOINTS.clear, {});
          sendResponse({ ok: true });
          return false;

        default:
          return false;
      }
    });
  }

  async setUserEnabled(enabled) {
    // The popup toggle expresses "monitoring on/off"; store the inverse.
    this.userDisabled = !enabled;
    await chrome.storage.local.set({ [STORAGE_USER_DISABLED]: this.userDisabled });
    this.updateUi();
    // Re-sync so the desktop app has fresh state right away.
    this.connector.sync();
  }
}
