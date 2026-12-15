// Connector: the single point of contact with the XDM desktop bridge.
//
// The desktop app exposes a small local HTTP server. Every endpoint (the
// `GET /sync` poll and each `POST`) replies with the *same* full sync payload,
// so we treat every successful response as a fresh state update and route it
// through one `onMessage` handler.

import { BRIDGE_BASE_URL, ENDPOINTS, ALARM_NAMES, SYNC_PERIOD_MINUTES } from './config.js';
import { log, warn } from './logger.js';

export class Connector {
  /**
   * @param {(data: object) => void} onMessage  called with each sync payload
   * @param {(connected: boolean) => void} onConnectionChange  connectivity flips
   */
  constructor(onMessage, onConnectionChange) {
    this.onMessage = onMessage;
    this.onConnectionChange = onConnectionChange;
    this.connected = false;
    this._timeoutMs = 4000;
  }

  /** Register the staggered keep-alive alarms and do an immediate sync. */
  start() {
    // Stagger the alarms across the 1-minute window so a poll effectively
    // fires more often than once a minute and keeps the worker warm.
    ALARM_NAMES.forEach((name, i) => {
      chrome.alarms.create(name, {
        delayInMinutes: SYNC_PERIOD_MINUTES + i / ALARM_NAMES.length,
        periodInMinutes: SYNC_PERIOD_MINUTES,
      });
    });

    chrome.alarms.onAlarm.addListener((alarm) => {
      if (ALARM_NAMES.includes(alarm.name)) this.sync();
    });

    // Fire soon after startup rather than waiting a full minute.
    this.sync();
  }

  _setConnected(next) {
    if (this.connected !== next) {
      this.connected = next;
      this.onConnectionChange(next);
    }
  }

  async _request(path, method, body) {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), this._timeoutMs);
    try {
      const res = await fetch(BRIDGE_BASE_URL + path, {
        method,
        headers: body ? { 'Content-Type': 'application/json' } : undefined,
        body: body ? JSON.stringify(body) : undefined,
        signal: controller.signal,
        cache: 'no-store',
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const data = await res.json();
      this._setConnected(true);
      // Every endpoint returns the full sync payload — feed it back in.
      this.onMessage(data);
      return data;
    } catch (err) {
      warn(`request to ${path} failed:`, err && err.message ? err.message : err);
      this._setConnected(false);
      return null;
    } finally {
      clearTimeout(timer);
    }
  }

  /**
   * POST to an endpoint that answers the request itself. Looking up a page
   * takes a while, so it gets far longer than a sync. Null = app not running.
   */
  async ask(path, data) {
    try {
      const res = await fetch(BRIDGE_BASE_URL + path, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(data),
        signal: AbortSignal.timeout(120_000),
      });
      return res.ok ? await res.json() : null;
    } catch (err) {
      warn(`request to ${path} failed:`, err?.message || err);
      return null;
    }
  }

  /** GET /sync — pull the latest state. */
  sync() {
    return this._request(ENDPOINTS.sync, 'GET');
  }

  /**
   * POST a JSON body to a bridge endpoint. The response is a fresh sync
   * payload and is routed back through `onMessage` automatically.
   */
  postMessage(path, data) {
    log('POST', path);
    return this._request(path, 'POST', data || {});
  }
}
