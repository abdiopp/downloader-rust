// Static configuration shared across the extension's modules.

// Base URL of the local HTTP bridge exposed by the XDM desktop app.
export const BRIDGE_BASE_URL = 'http://127.0.0.1:8597';

// Bridge endpoints. Unless noted, each returns the full `/sync` payload.
export const ENDPOINTS = {
  sync: '/sync',
  download: '/download',
  media: '/media',
  vid: '/vid',
  clear: '/clear',
  tabUpdate: '/tab-update',
  // These two answer the request itself, not with the sync payload.
  videoInfo: '/video-info',
  videoGrab: '/video-grab',
};

// chrome.alarms names. MV3 clamps the minimum period to 1 minute, so we
// stagger several alarms to approximate a tighter, more resilient poll and
// keep the service worker warm.
export const ALARM_NAMES = ['xdm-sync-a', 'xdm-sync-b', 'xdm-sync-c'];

// Poll period (minutes). 1 is the MV3 minimum.
export const SYNC_PERIOD_MINUTES = 1;

// Colored icon set — shown when connected and monitoring is active.
export const ICONS_COLOR = {
  16: 'icons/icon16.png',
  48: 'icons/icon48.png',
  128: 'icons/icon128.png',
};

// Monochrome icon set — shown when disconnected or disabled.
export const ICONS_MONO = {
  16: 'icons/icon16-mono.png',
  48: 'icons/icon48-mono.png',
  128: 'icons/icon128-mono.png',
};

// Popup pages for the three possible states.
export const POPUP_ENABLED = 'popup.html';
export const POPUP_ERROR = 'error.html';
export const POPUP_DISABLED = 'disabled.html';

// chrome.storage.local key for the user's manual on/off preference.
export const STORAGE_USER_DISABLED = 'userDisabled';

// Accent color used for the badge background.
export const BADGE_COLOR = '#F97316';
