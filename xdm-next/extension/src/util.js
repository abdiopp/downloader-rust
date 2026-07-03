// Small pure helpers used by the app module.

/** Extract the hostname from a URL, or '' if it can't be parsed. */
export function hostOf(url) {
  try {
    return new URL(url).hostname.toLowerCase();
  } catch {
    return '';
  }
}

/** Extract the lowercased path (no query/hash) from a URL. */
export function pathOf(url) {
  try {
    return new URL(url).pathname.toLowerCase();
  } catch {
    return (url || '').toLowerCase().split('?')[0].split('#')[0];
  }
}

/** True if `host` equals or is a subdomain of any entry in `list`. */
export function hostMatches(host, list) {
  if (!host || !Array.isArray(list)) return false;
  return list.some((h) => {
    const needle = String(h).toLowerCase();
    return host === needle || host.endsWith('.' + needle) || host.includes(needle);
  });
}

/** True if `text` ends (case-insensitively) with any extension in `exts`. */
export function endsWithExt(text, exts) {
  if (!text || !Array.isArray(exts)) return false;
  const lower = text.toLowerCase();
  return exts.some((ext) => lower.endsWith(String(ext).toLowerCase()));
}

/**
 * Convert Chrome's webRequest header array `[{name, value}]` into the
 * bridge's `{ "Header-Name": ["value"] }` shape, keeping only `wanted`
 * header names (case-insensitive) when a filter is supplied.
 */
export function headersToMap(headers, wanted) {
  const map = {};
  if (!Array.isArray(headers)) return map;
  const wantedLower = wanted ? wanted.map((w) => w.toLowerCase()) : null;
  for (const h of headers) {
    if (!h || !h.name) continue;
    if (wantedLower && !wantedLower.includes(h.name.toLowerCase())) continue;
    const value = h.value != null ? String(h.value) : '';
    if (!map[h.name]) map[h.name] = [];
    map[h.name].push(value);
  }
  return map;
}

/** Find a header value by case-insensitive name from a webRequest array. */
export function findHeader(headers, name) {
  if (!Array.isArray(headers)) return undefined;
  const lower = name.toLowerCase();
  const found = headers.find((h) => h && h.name && h.name.toLowerCase() === lower);
  return found ? found.value : undefined;
}

/** Serialize chrome.cookies.getAll() results into a Cookie header string. */
export function cookiesToString(cookies) {
  if (!Array.isArray(cookies)) return '';
  return cookies.map((c) => `${c.name}=${c.value}`).join('; ');
}
