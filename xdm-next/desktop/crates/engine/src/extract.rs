//! Archive extraction through tools already on the system: 7-Zip if
//! installed, otherwise bsdtar (part of macOS and Windows 10+).

use std::path::{Path, PathBuf};

use crate::tools;
use crate::util;

/// Suffixes handled, longest first where they overlap.
const SUFFIXES: &[&str] = &[
    ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz", ".tbz2", ".txz", ".tar", ".zip",
    ".rar", ".7z",
];

/// Where a file sits in a (possibly multi-part) archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// Archive name without part number or extension, lower-cased: equal for
    /// all parts of one set.
    pub set: String,
    /// Extraction starts from this part.
    pub first: bool,
    pub multi: bool,
}

/// Recognise an archive by filename.
pub fn part_of(name: &str) -> Option<Part> {
    let lower = name.to_ascii_lowercase();
    let (head, ext) = lower.rsplit_once('.')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let part = |set: &str, first, multi| Some(Part { set: set.to_string(), first, multi });

    // name.7z.001, name.zip.001
    if ext.len() == 3 && digits(ext) {
        let set = head.strip_suffix(".7z").or_else(|| head.strip_suffix(".zip"))?;
        return part(set, ext == "001", true);
    }
    // name.part01.rar
    if ext == "rar" {
        if let Some((set, n)) = head.rsplit_once(".part") {
            if digits(n) {
                return part(set, n.parse() == Ok(1), true);
            }
        }
    }
    // name.r00 (follows name.rar) and name.z01 (precedes name.zip)
    if ext.len() == 3 && matches!(ext.as_bytes()[0], b'r' | b'z') && digits(&ext[1..]) {
        return part(head, false, true);
    }
    let sfx = SUFFIXES.iter().find(|s| lower.ends_with(*s))?;
    part(lower.strip_suffix(sfx)?, true, false)
}

/// Name for the folder an archive is extracted into.
fn folder_name(archive: &Path) -> String {
    let name = archive.file_name().unwrap_or_default().to_string_lossy().to_string();
    let len = part_of(&name).map(|p| p.set.len()).unwrap_or(name.len());
    // `set` is an ASCII-lowercased prefix, so its length maps back directly.
    util::sanitize_filename(name.get(..len).unwrap_or(&name))
}

enum Tool {
    SevenZip(PathBuf),
    BsdTar(PathBuf),
}

fn pick_tool(multi: bool) -> Result<Tool, String> {
    if let Some(p) = ["7zz", "7z"].iter().find_map(|t| tools::find_tool(t)) {
        return Ok(Tool::SevenZip(p));
    }
    if multi {
        return Err("Multi-part archives need 7-Zip (brew install sevenzip)".into());
    }
    let tar = if cfg!(windows) {
        Some(PathBuf::from(r"C:\Windows\System32\tar.exe")).filter(|p| p.exists())
    } else {
        tools::find_tool("bsdtar")
    };
    tar.map(Tool::BsdTar)
        .ok_or_else(|| "No extraction tool found; install 7-Zip".into())
}

/// Extract `archive` next to itself and return what was created.
///
/// Everything is unpacked into a hidden staging folder first, so a failed
/// attempt leaves nothing behind.
pub async fn extract(archive: &Path, passwords: &[String]) -> Result<PathBuf, String> {
    let name = archive.file_name().unwrap_or_default().to_string_lossy().to_string();
    let multi = part_of(&name).ok_or("Not an archive")?.multi;
    let tool = pick_tool(multi)?;
    let dir = archive.parent().ok_or("Archive has no folder")?;
    let staging = dir.join(format!(".xdm-extract-{}", uuid::Uuid::new_v4()));

    let mut last = String::new();
    // A placeholder first: with no password at all, the tools may prompt.
    for pw in std::iter::once("-").chain(passwords.iter().map(String::as_str)) {
        std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
        let mut cmd = match &tool {
            Tool::SevenZip(p) => {
                let mut c = tools::command(p);
                c.args(["x", "-y", "-bd"]).arg(format!("-p{pw}"));
                c.arg(format!("-o{}", staging.display())).arg("--").arg(archive);
                c
            }
            Tool::BsdTar(p) => {
                let mut c = tools::command(p);
                c.args(["--passphrase", pw, "-x", "-f"]).arg(archive).arg("-C").arg(&staging);
                c
            }
        };
        let out = cmd.output().await.map_err(|e| format!("Couldn't run the extractor: {e}"))?;
        if out.status.success() {
            let res = publish(&staging, dir, &folder_name(archive));
            std::fs::remove_dir_all(&staging).ok();
            return res;
        }
        std::fs::remove_dir_all(&staging).ok();
        last = String::from_utf8_lossy(&out.stderr)
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("Extraction failed")
            .to_string();
        let l = last.to_lowercase();
        if !(l.contains("pass") || l.contains("encrypt") || l.contains("wrong")) {
            break;
        }
    }
    Err(last)
}

/// Move extracted files into place. An archive with one top-level entry keeps
/// that entry; anything else gets a folder named after the archive.
fn publish(staging: &Path, dir: &Path, folder: &str) -> Result<PathBuf, String> {
    remove_escaping_links(staging).map_err(|e| e.to_string())?;
    let entries: Vec<_> = std::fs::read_dir(staging)
        .and_then(|r| r.collect::<Result<_, _>>())
        .map_err(|e| e.to_string())?;
    let (from, name) = match entries.as_slice() {
        [] => return Err("The archive is empty".into()),
        [one] => (one.path(), one.file_name().to_string_lossy().to_string()),
        _ => (staging.to_path_buf(), folder.to_string()),
    };
    let to = util::unique_path(dir, &name, |p| p.exists());
    std::fs::rename(&from, &to).map_err(|e| e.to_string())?;
    Ok(to)
}

/// Drop symlinks that point outside the extracted tree.
fn remove_escaping_links(dir: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let ft = e.file_type()?;
        if ft.is_symlink() {
            let t = std::fs::read_link(e.path())?;
            if t.is_absolute() || t.components().any(|c| c == std::path::Component::ParentDir) {
                std::fs::remove_file(e.path())?;
            }
        } else if ft.is_dir() {
            remove_escaping_links(&e.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_archives_and_parts() {
        let p = |n: &str| part_of(n).map(|p| (p.set, p.first, p.multi));
        let want = |s: &str, f, m| Some((s.to_string(), f, m));
        assert_eq!(p("A.tar.gz"), want("a", true, false));
        assert_eq!(p("a.b.zip"), want("a.b", true, false));
        assert_eq!(p("x.part01.rar"), want("x", true, true));
        assert_eq!(p("x.part10.rar"), want("x", false, true));
        assert_eq!(p("x.7z.002"), want("x", false, true));
        assert_eq!(p("x.r00"), want("x", false, true));
        assert_eq!(p("movie.mkv"), None);
        assert_eq!(p("notes.docx"), None);
        assert_eq!(folder_name(Path::new("/d/My Set.part1.rar")), "My Set");
    }
}
