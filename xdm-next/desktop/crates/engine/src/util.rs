//! Small helpers: time, filename derivation, header parsing.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Current Unix time in milliseconds.
pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Longest filename (in bytes) we create; leaves room for our suffixes.
const MAX_NAME: usize = 200;

/// Sanitise a string so it is safe to use as a filename on all platforms.
pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let mut out = cleaned.trim().trim_matches('.').trim().to_string();
    if out.is_empty() {
        return "download".to_string();
    }
    // Windows refuses device names, whatever the extension.
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if device {
        out.insert(0, '_');
    }
    if out.len() > MAX_NAME {
        // Shorten the stem, not the extension.
        let (stem, ext) = split_ext(&out);
        let mut cut = MAX_NAME - ext.len();
        while !stem.is_char_boundary(cut) {
            cut -= 1;
        }
        out = format!("{}{ext}", stem[..cut].trim_end());
    }
    out
}

/// Split `name.tar.gz` into `("name", ".tar.gz")`. Only short, plausible
/// extensions count.
pub fn split_ext(name: &str) -> (&str, &str) {
    let Some(i) = name.rfind('.').filter(|i| *i > 0 && name.len() - i <= 12) else {
        return (name, "");
    };
    let i = match name[..i].to_ascii_lowercase().strip_suffix(".tar") {
        Some(s) if !s.is_empty() => s.len(),
        _ => i,
    };
    (&name[..i], &name[i..])
}

/// Derive a filename from a URL and/or a Content-Disposition header.
pub fn derive_filename(url: &str, content_disposition: Option<&str>) -> String {
    if let Some(cd) = content_disposition {
        if let Some(name) = filename_from_disposition(cd) {
            return sanitize_filename(&name);
        }
    }
    // Fall back to the last path segment of the URL.
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let last = path.rsplit('/').next().unwrap_or("");
    let decoded = percent_decode(last);
    // `last` is the host itself when the URL has no path.
    if decoded.is_empty() || url.split("://").nth(1).is_some_and(|r| !r.contains('/')) {
        format!("download-{}", now_millis())
    } else {
        sanitize_filename(&decoded)
    }
}

/// Extract a filename from a Content-Disposition header value.
/// Handles both `filename*=UTF-8''name` and plain `filename="name"`.
pub fn filename_from_disposition(value: &str) -> Option<String> {
    // Split on ';' outside quotes: names may contain semicolons.
    let mut params = vec![String::new()];
    let (mut quoted, mut escaped) = (false, false);
    for c in value.chars() {
        match c {
            _ if escaped => {
                escaped = false;
                params.last_mut()?.push(c);
            }
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ';' if !quoted => params.push(String::new()),
            c => params.last_mut()?.push(c),
        }
    }
    let get = |key: &str| {
        params.iter().find_map(|p| {
            let (k, v) = p.split_once('=')?;
            k.trim().eq_ignore_ascii_case(key).then(|| v.trim().to_string())
        })
    };
    // Prefer the RFC 5987 extended form: charset'lang'percent-encoded.
    let name = match get("filename*") {
        Some(v) => percent_decode(v.splitn(3, '\'').last().unwrap_or(&v)),
        None => percent_decode(&get("filename")?),
    };
    // Some servers send a whole path.
    let name = name.rsplit(['/', '\\']).next().unwrap_or("").trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// Minimal percent-decoding for filenames (UTF-8 aware).
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Join `dir` and `filename`, appending " (n)" until `taken` says it's free.
pub fn unique_path(dir: &Path, filename: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(filename);
    if !taken(&first) {
        return first;
    }
    let (stem, ext) = split_ext(filename);
    (1u32..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !taken(p))
        .unwrap_or(first)
}

/// An extension for names that lack one, from the MIME type.
pub fn ext_for_mime(mime: &str) -> Option<&'static str> {
    Some(match mime.split(';').next()?.trim().to_ascii_lowercase().as_str() {
        "application/pdf" => "pdf",
        "application/zip" | "application/x-zip-compressed" => "zip",
        "application/x-7z-compressed" => "7z",
        "application/vnd.rar" | "application/x-rar-compressed" => "rar",
        "application/gzip" | "application/x-gzip" => "gz",
        "application/json" => "json",
        "application/epub+zip" => "epub",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/x-matroska" => "mkv",
        "audio/mpeg" => "mp3",
        "audio/mp4" => "m4a",
        "audio/flac" => "flac",
        "audio/ogg" => "ogg",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "text/plain" => "txt",
        "text/csv" => "csv",
        "text/html" => "html",
        _ => return None,
    })
}

/// Case-insensitive `*`/`?` match.
pub fn wildcard(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti, mut star) = (0, 0, None);
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// Lower-cased host of a URL.
pub fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(|h| h.to_ascii_lowercase())
}

/// Is `host` this domain or one of its subdomains?
pub fn host_matches(host: &str, domain: &str) -> bool {
    let d = domain.trim().trim_start_matches("*.").to_ascii_lowercase();
    host == d || host.strip_suffix(&d).is_some_and(|rest| rest.ends_with('.'))
}

/// Write a file so a crash can't leave it half-written. The previous version
/// is kept as `.bak`. Readable only by the user, since it can hold cookies.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let with = |ext: &str| PathBuf::from(format!("{}{ext}", path.display()));
    let tmp = with(".tmp");
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).truncate(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    drop(f);
    if path.exists() {
        std::fs::copy(path, with(".bak")).ok();
    }
    std::fs::rename(&tmp, path)
}

/// Bytes available to us on the volume holding `dir`, if it can be told.
pub fn free_space(dir: &Path) -> Option<u64> {
    let dir = dir.ancestors().find(|p| p.is_dir())?;
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
        // SAFETY: `c` is NUL-terminated and `st` is a plain C struct that
        // statvfs fills in; it's only read after success.
        unsafe {
            let mut st: libc::statvfs = std::mem::zeroed();
            (libc::statvfs(c.as_ptr(), &mut st) == 0)
                .then(|| st.f_bavail as u64 * st.f_frsize as u64)
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetDiskFreeSpaceExW(dir: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
        }
        let w: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        let mut avail = 0u64;
        // SAFETY: `w` is NUL-terminated; the API allows null for unused outputs.
        let ok = unsafe {
            GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, std::ptr::null_mut(), std::ptr::null_mut())
        };
        (ok != 0).then_some(avail)
    }
}

/// Do two paths live on the same volume?
pub fn same_volume(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let dev = |p: &Path| {
            p.ancestors().find(|p| p.is_dir()).and_then(|p| p.metadata().ok()).map(|m| m.dev())
        };
        dev(a) == dev(b)
    }
    #[cfg(not(unix))]
    {
        a.components().next() == b.components().next()
    }
}

/// Format a byte count as a human-readable string (for logs).
pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut size = n as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disposition_edge_cases() {
        let f = |s: &str| filename_from_disposition(s);
        assert_eq!(f(r#"attachment; filename="a; b.zip""#).as_deref(), Some("a; b.zip"));
        assert_eq!(f("attachment; FileName = plain.zip").as_deref(), Some("plain.zip"));
        assert_eq!(f("attachment; filename*=UTF-8'en'it%27s.zip").as_deref(), Some("it's.zip"));
        assert_eq!(f(r#"attachment; filename="/../../etc/x.zip""#).as_deref(), Some("x.zip"));
        assert_eq!(f("inline"), None);
    }

    #[test]
    fn long_names_keep_their_extension() {
        let n = sanitize_filename(&format!("{}.tar.gz", "é".repeat(300)));
        assert!(n.len() <= MAX_NAME && n.ends_with("é.tar.gz"), "{n}");
        assert_eq!(sanitize_filename("con.txt"), "_con.txt");
        assert_eq!(sanitize_filename("Console.txt"), "Console.txt");
    }

    #[test]
    fn unique_path_numbers_before_the_extension() {
        let p = unique_path(Path::new("/d"), "a.tar.gz", |p| !p.ends_with("a (2).tar.gz"));
        assert_eq!(p, Path::new("/d/a (2).tar.gz"));
    }

    #[test]
    fn wildcards_and_hosts() {
        assert!(wildcard("*.MKV", "show.s01.mkv"));
        assert!(wildcard("a?c*", "abcdef"));
        assert!(!wildcard("*.mkv", "a.mkv.part"));
        assert!(host_matches("cdn.ex.com", "ex.com") && !host_matches("notex.com", "ex.com"));
    }

    #[test]
    fn free_space_is_reported() {
        assert!(free_space(&std::env::temp_dir().join("missing/dir")).unwrap() > 0);
    }
}
