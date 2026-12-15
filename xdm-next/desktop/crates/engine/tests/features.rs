//! Queueing, verification, post-processing and the non-HTTP sources.

mod support;

use serde_json::json;
use std::path::Path;
use std::time::Duration;
use support::*;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use xdm_engine::{AddRequest, DownloadSource, DownloadState::*};

fn slow() -> Behavior {
    Behavior { size: 6_000_000, block_delay: Duration::from_millis(30), ..Default::default() }
}

fn digest(dir: &Path, data: &[u8]) -> String {
    let p = dir.join("digest.tmp");
    std::fs::write(&p, data).unwrap();
    xdm_engine::hash::file_digest(&p, "sha256").unwrap()
}

fn req(url: String) -> AddRequest {
    AddRequest { url, ..Default::default() }
}

async fn ms(n: u64) {
    tokio::time::sleep(Duration::from_millis(n)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn checksum_is_verified() {
    let s = Server::start(Behavior::default()).await;
    let r = Rig::new("hash", json!({}));
    let good = r.mgr.add_request(AddRequest { hash: Some(digest(&r.dir, &s.expected())), ..req(s.url("g.bin")) });
    r.finish(&good, 10).await;
    assert_eq!(r.item(&good).hash_ok, Some(true));

    let bad = r.mgr.add_request(AddRequest { hash: Some("0".repeat(64)), ..req(s.url("b.bin")) });
    let it = r.until(&bad, 10, |i| i.state.is_terminal()).await;
    assert_eq!((it.state, it.hash_ok), (Failed, Some(false)));
    assert!(!r.out("b.bin").exists(), "a damaged file must not look finished");
}

#[tokio::test(flavor = "multi_thread")]
async fn mirrors_take_over() {
    let dead = Server::start(Behavior { status: 404, ..Default::default() }).await;
    let s = Server::start(Behavior::default()).await;
    let r = Rig::new("mirror", json!({}));
    let id = r.mgr.add_request(AddRequest { mirrors: vec![s.url("x.bin")], ..req(dead.url("x.bin")) });
    assert!(r.finish(&id, 10).await == s.expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn retry_keeps_progress() {
    let s = Server::start(slow()).await;
    let r = Rig::new("retry", json!({ "max_retries": 0 }));
    let id = r.add(s.url("x.bin"));
    r.until(&id, 5, |i| i.downloaded > 300_000).await;
    s.behavior.lock().unwrap().status = 500;
    r.mgr.pause(&id);
    r.until(&id, 5, |i| i.state == Paused).await;
    r.mgr.resume(&id);
    let it = r.until(&id, 5, |i| i.state == Failed).await;
    assert!(it.downloaded > 300_000);
    s.behavior.lock().unwrap().status = 0;
    let before = s.requests.lock().unwrap().len();
    r.mgr.retry(&id);
    assert!(r.finish(&id, 10).await == s.expected());
    let again: u64 = s.requests.lock().unwrap()[before..]
        .iter()
        .filter_map(|q| q["range"][0].strip_prefix("bytes=")?.split('-').next()?.parse::<u64>().ok())
        .filter(|start| *start == 0)
        .count() as u64;
    assert_eq!(again, 0, "refetched from the beginning");
}

#[tokio::test(flavor = "multi_thread")]
async fn resume_during_pause_is_not_lost() {
    let s = Server::start(slow()).await;
    let r = Rig::new("flip", json!({}));
    let id = r.add(s.url("x.bin"));
    r.until(&id, 5, |i| i.state == Downloading).await;
    r.mgr.pause(&id);
    r.mgr.resume(&id);
    assert!(r.finish(&id, 10).await == s.expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn expired_link_can_be_replaced() {
    let a = Server::start(slow()).await;
    let b = Server::start(Behavior { etag: Some("\"other\"".into()), ..Default::default() }).await;
    let r = Rig::new("seturl", json!({}));
    let id = r.add(a.url("x.bin"));
    r.until(&id, 5, |i| i.downloaded > 300_000).await;
    assert!(r.mgr.set_url(&id, &b.url("x.bin")).is_err(), "refused while running");
    r.mgr.pause(&id);
    let it = r.until(&id, 5, |i| i.state == Paused).await;
    r.mgr.set_url(&id, &b.url("x.bin?sig=new")).unwrap();
    r.mgr.resume(&id);
    assert!(r.finish(&id, 10).await == b.expected());
    assert!(it.downloaded > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn queue_respects_limits_priority_and_force() {
    let s = Server::start(slow()).await;
    let r = Rig::new("queue", json!({ "max_concurrent": 1 }));
    let a = r.add(s.url("a.bin"));
    let b = r.add(s.url("b.bin"));
    let c = r.mgr.add_request(AddRequest { priority: 1, ..req(s.url("c.bin")) });
    let d = r.add(s.url("d.bin"));
    ms(100).await;
    assert_eq!(r.item(&b).state, Queued);
    r.mgr.pause(&b); // pausing something that's only queued
    assert_eq!(r.item(&b).state, Paused);
    r.mgr.resume(&b);
    r.mgr.force_start(&d);
    r.until(&d, 2, |i| i.state == Downloading).await;
    assert_eq!(r.item(&a).state, Downloading);
    r.finish(&a, 10).await;
    r.until(&c, 2, |i| i.state != Queued).await;
    assert_eq!(r.item(&b).state, Queued, "high priority goes first");
    r.finish(&b, 10).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn per_host_limit_lets_other_hosts_through() {
    let a = Server::start(slow()).await;
    let r = Rig::new("host", json!({ "max_per_host": 1 }));
    let a1 = r.add(a.url("1.bin"));
    let a2 = r.add(a.url("2.bin"));
    // Same server, but a different host name.
    let b1 = r.add(a.url("3.bin").replace("127.0.0.1", "localhost"));
    r.until(&a1, 3, |i| i.state == Downloading).await;
    r.until(&b1, 3, |i| i.state == Downloading).await;
    assert_eq!(r.item(&a2).state, Queued);
    r.finish(&a2, 10).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn schedule_pauses_and_resumes() {
    let s = Server::start(slow()).await;
    let r = Rig::new("sched", json!({}));
    let id = r.add(s.url("x.bin"));
    r.until(&id, 5, |i| i.state == Downloading).await;
    let mut set = r.mgr.settings();
    set.schedule_enabled = true;
    // No days: the window never opens.
    set.schedule = serde_json::from_value(json!([{ "enabled": true, "days": 0, "start": 0, "end": 60 }])).unwrap();
    r.mgr.set_settings(set.clone()).unwrap();
    r.until(&id, 3, |i| i.state == Paused).await;
    let other = r.add(s.url("y.bin"));
    ms(200).await;
    assert_eq!(r.item(&other).state, Queued);
    set.schedule[0].days = 0x7f;
    set.schedule[0].end = 0; // all day
    r.mgr.set_settings(set).unwrap();
    r.finish(&id, 10).await;
    r.finish(&other, 10).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn full_disk_is_refused_up_front() {
    let s = Server::start(Behavior::default()).await;
    let r = Rig::new("disk", json!({ "min_free_space_mb": 1u64 << 40 }));
    let id = r.add(s.url("x.bin"));
    let it = r.until(&id, 5, |i| i.state.is_terminal()).await;
    assert!(it.error.unwrap().contains("disk space"));
}

#[tokio::test(flavor = "multi_thread")]
async fn existing_files_follow_the_setting() {
    let s = Server::start(Behavior { size: 1000, ..Default::default() }).await;
    for (mode, kept) in [("rename", true), ("overwrite", false), ("skip", true)] {
        let r = Rig::new(mode, json!({ "if_exists": mode }));
        std::fs::write(r.out("x.bin"), b"mine").unwrap();
        let id = r.add(s.url("x.bin"));
        let it = r.until(&id, 5, |i| i.state.is_terminal()).await;
        assert_eq!(it.state, if mode == "skip" { Failed } else { Completed }, "{mode}");
        assert_eq!(std::fs::read(r.out("x.bin")).unwrap() == b"mine", kept, "{mode}");
        assert_eq!(r.out("x (1).bin").exists(), mode == "rename");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn rules_and_categories_choose_the_folder() {
    let s = Server::start(Behavior { size: 100, ..Default::default() }).await;
    let r = Rig::new("rules", json!({
        "category_folders": true,
        "folder_rules": [{ "host": "", "pattern": "*.iso", "folder": "Discs" }]
    }));
    for (name, at) in [("a.iso", "Discs/a.iso"), ("b.pdf", "Documents/b.pdf")] {
        let id = r.add(s.url(name));
        r.finish(&id, 5).await;
        assert!(r.out(at).exists(), "{at}");
    }
    let dir = r.out("Elsewhere").to_string_lossy().to_string();
    let id = r.mgr.add_request(AddRequest { dir: Some(dir), ..req(s.url("c.iso")) });
    r.finish(&id, 5).await;
    assert!(r.out("Elsewhere/c.iso").exists(), "an explicit folder wins");
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_a_running_download_leaves_nothing() {
    let s = Server::start(slow()).await;
    let r = Rig::new("remove", json!({}));
    let id = r.add(s.url("x.bin"));
    r.until(&id, 5, |i| i.state == Downloading).await;
    ms(300).await;
    r.mgr.remove(&id, true);
    ms(400).await;
    assert_eq!(std::fs::read_dir(r.dir.join("out")).unwrap().count(), 0);
    assert_eq!(r.mgr.active_count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn web_page_instead_of_file_is_an_error() {
    let s = Server::start(Behavior {
        body: Some(b"<html>please log in</html>".to_vec()),
        extra_headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
        ..Default::default()
    })
    .await;
    let r = Rig::new("html", json!({}));
    let id = r.add(s.url("game.zip"));
    let it = r.until(&id, 5, |i| i.state.is_terminal()).await;
    assert!(it.error.unwrap().contains("web page"));
}

#[tokio::test(flavor = "multi_thread")]
async fn interrupted_state_survives_damage_and_restart() {
    let s = Server::start(slow()).await;
    let r = Rig::new("state", json!({}));
    let id = r.add(s.url("x.bin"));
    r.until(&id, 5, |i| i.downloaded > 300_000).await;
    r.mgr.pause(&id);
    r.until(&id, 5, |i| i.state == Paused).await;
    ms(50).await;
    let f = r.dir.join("data/downloads.json");
    // A second write makes the backup current, then the main file is cut off.
    r.mgr.set_priority(&id, 0);
    std::fs::write(&f, b"[{\"id\": \"trunc").unwrap();
    let again = Rig { dir: r.dir.clone(), mgr: open(&r.dir, json!({})) };
    let it = again.item(&id);
    assert!(it.state == Paused && it.downloaded > 300_000);
    again.mgr.resume(&id);
    assert!(again.finish(&id, 10).await == s.expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn grabber_follows_pages_and_patterns() {
    let files = Server::start(Behavior { size: 1234, ..Default::default() }).await;
    let html = format!("<a href='{}'>a</a><a href='{}'>b</a><a href='/about'>x</a>", files.url("a.zip"), files.url("b.mp4"));
    let page = Server::start(Behavior {
        body: Some(html.into_bytes()),
        extra_headers: vec![("Content-Type".into(), "text/html".into())],
        ..Default::default()
    })
    .await;
    let dead = Server::start(Behavior { status: 404, ..Default::default() }).await;
    let r = Rig::new("grab", json!({}));
    let links = r.mgr.grab_links(format!(
        "{}\n{} {}", page.url("list"), files.url("p[1-2].iso"), dead.url("gone.zip")
    )).await;
    let got: Vec<_> = links.iter().map(|l| (l.filename.as_str(), l.size, l.error.is_some())).collect();
    assert_eq!(got, [
        ("a.zip", 1234, false), ("b.mp4", 1234, false),
        ("p1.iso", 1234, false), ("p2.iso", 1234, false), ("gone.zip", 0, true)
    ]);
    assert_eq!(links[0].referrer.as_deref(), Some(page.url("list").as_str()));
}

#[tokio::test(flavor = "multi_thread")]
async fn watched_folder_imports_once() {
    let s = Server::start(Behavior { size: 500, ..Default::default() }).await;
    let dir = temp_dir("watch-src");
    let meta = format!(
        "<metalink xmlns='urn:ietf:params:xml:ns:metalink'><file name='named.bin'><size>500</size><url>{}</url></file></metalink>",
        s.url("raw")
    );
    std::fs::write(dir.join("a.meta4"), meta).unwrap();
    std::fs::write(dir.join("b.txt"), s.url("fromtxt.bin")).unwrap();
    let r = Rig::new("watch", json!({ "watch_folder": dir.to_string_lossy() }));
    for _ in 0..120 {
        if r.mgr.list().iter().filter(|i| i.state == Completed).count() == 2 {
            break;
        }
        ms(100).await;
    }
    ms(3500).await;
    assert_eq!(r.mgr.list().len(), 2);
    assert!(r.out("fromtxt.bin").exists());
    assert!(dir.join("a.meta4.added").exists());
    std::fs::remove_dir_all(dir).ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn archives_are_extracted() {
    let src = temp_dir("zip");
    std::fs::create_dir_all(src.join("in/sub")).unwrap();
    std::fs::write(src.join("in/one.txt"), b"1").unwrap();
    std::fs::write(src.join("in/sub/two.txt"), b"2").unwrap();
    let zip = |args: &[&str]| {
        let ok = std::process::Command::new("zip")
            .current_dir(src.join("in")).args(args).args(["one.txt", "sub/two.txt"]).output();
        ok.is_ok_and(|o| o.status.success())
    };
    if !zip(&["-q", "../plain.zip"]) || !zip(&["-q", "-P", "s3cret", "../locked.zip"]) {
        eprintln!("skipped: no zip tool");
        return;
    }
    let r = Rig::new("extract", json!({
        "auto_extract": true, "delete_archive_after_extract": true, "archive_passwords": ["wrong", "s3cret"]
    }));
    for name in ["plain.zip", "locked.zip"] {
        let s = Server::start(Behavior { body: Some(std::fs::read(src.join(name)).unwrap()), ..Default::default() }).await;
        let id = r.add(s.url(name));
        let it = r.until(&id, 10, |i| i.note.as_deref().is_some_and(|n| !n.starts_with("Extracting"))).await;
        assert!(it.note.as_deref().unwrap().starts_with("Extracted"), "{:?}", it.note);
        let stem = name.trim_end_matches(".zip");
        assert_eq!(std::fs::read(r.out(stem).join("sub/two.txt")).unwrap(), b"2");
        assert!(!r.out(name).exists());
    }
    assert!(std::fs::read_dir(r.dir.join("out")).unwrap().flatten()
        .all(|e| !e.file_name().to_string_lossy().starts_with('.')), "staging left behind");
    std::fs::remove_dir_all(src).ok();
}

/// A tiny FTP server that drops the first data connection halfway.
async fn ftp_server(data: Vec<u8>) -> std::net::SocketAddr {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let drops = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(1));
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let (data, drops) = (data.clone(), drops.clone());
            tokio::spawn(async move {
                let (r, mut w) = s.into_split();
                let mut lines = BufReader::new(r).lines();
                w.write_all(b"220-Hello\r\n 220 not the end\r\n220 ready\r\n").await.unwrap();
                let (mut pasv, mut rest) = (None, 0usize);
                while let Ok(Some(line)) = lines.next_line().await {
                    let (cmd, arg) = line.split_once(' ').unwrap_or((&line, ""));
                    let reply = match cmd {
                        "USER" => { assert_eq!(arg, "joe"); "331 pw".to_string() }
                        "PASS" => { assert_eq!(arg, "p@ss"); "230 in".into() }
                        "TYPE" => "200 ok".into(),
                        "SIZE" => format!("213 {}", data.len()),
                        "EPSV" => "500 no".into(),
                        "PASV" => {
                            let d = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                            let p = d.local_addr().unwrap().port();
                            pasv = Some(d);
                            // A bogus address the client must ignore.
                            format!("227 Passive (10,9,8,7,{},{})", p / 256, p % 256)
                        }
                        "REST" => { rest = arg.parse().unwrap(); "350 ok".into() }
                        "RETR" => {
                            assert_eq!(arg, "/dir/my file.bin");
                            w.write_all(b"150 go\r\n").await.unwrap();
                            let (mut d, _) = pasv.take().unwrap().accept().await.unwrap();
                            let cut = drops.fetch_update(
                                std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst,
                                |n| n.checked_sub(1)).is_ok();
                            let end = if cut { data.len() / 2 } else { data.len() };
                            d.write_all(&data[rest..end]).await.unwrap();
                            drop(d);
                            rest = 0;
                            "226 done".into()
                        }
                        _ => "502 what".into(),
                    };
                    if w.write_all(format!("{reply}\r\n").as_bytes()).await.is_err() { break }
                }
            });
        }
    });
    addr
}

#[tokio::test(flavor = "multi_thread")]
async fn ftp_downloads_and_resumes() {
    let data = body(2_000_000, 5);
    let addr = ftp_server(data.clone()).await;
    let r = Rig::new("ftp", json!({}));
    let id = r.add(format!("ftp://joe:p%40ss@{addr}/dir/my%20file.bin"));
    assert!(r.finish(&id, 10).await == data);
    assert_eq!(r.item(&id).filename, "my file.bin");
}

#[tokio::test(flavor = "multi_thread")]
async fn torrent_finds_existing_data_and_resumes_after_pause() {
    let offline = json!({
        "torrent_enable_dht": false, "torrent_enable_upnp": false,
        "torrent_add_default_trackers": false, "torrent_port": 0, "torrent_seeding": false
    });
    // Build a multi-file torrent whose files are partly present.
    let src = temp_dir("torrent");
    let set = src.join("My Set");
    std::fs::create_dir_all(&set).unwrap();
    std::fs::write(set.join("a.bin"), body(300_000, 1)).unwrap();
    std::fs::write(set.join("b.bin"), body(300_000, 2)).unwrap();
    let t = librqbit::create_torrent(&set, librqbit::CreateTorrentOptions {
        piece_length: Some(16384), ..Default::default()
    }).await.unwrap();
    let file = src.join("set.torrent");
    std::fs::write(&file, t.as_bytes().unwrap()).unwrap();

    let r = Rig::new("bt", offline);
    let dest = r.out("My Set");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::copy(set.join("a.bin"), dest.join("a.bin")).unwrap();
    std::fs::write(dest.join("unrelated.txt"), b"keep").unwrap();

    r.mgr.import_file(&file).unwrap();
    std::fs::remove_file(&file).unwrap(); // must not be needed again
    let id = r.mgr.list()[0].id.clone();
    let it = r.until(&id, 10, |i| i.state == Downloading && i.downloaded > 0).await;
    assert!(it.downloaded < it.total_size);
    assert_eq!(Path::new(&it.save_path), dest);

    r.mgr.pause(&id);
    r.until(&id, 5, |i| i.state == Paused).await;
    ms(200).await;
    r.mgr.resume(&id);
    r.until(&id, 5, |i| i.state == Downloading).await;
    ms(1000).await;
    assert_eq!(r.item(&id).state, Downloading, "{:?}", r.item(&id).error);

    r.mgr.remove(&id, true);
    ms(1500).await;
    assert!(!dest.join("a.bin").exists(), "torrent data deleted");
    assert!(dest.join("unrelated.txt").exists(), "other files untouched");

    // With all data present it completes without any peer.
    std::fs::write(&file, t.as_bytes().unwrap()).unwrap();
    std::fs::copy(set.join("a.bin"), dest.join("a.bin")).unwrap();
    std::fs::copy(set.join("b.bin"), dest.join("b.bin")).unwrap();
    let id = r.mgr.add_torrent(file.to_string_lossy().to_string(), None);
    r.until(&id, 10, |i| i.state == Completed).await;
    std::fs::remove_dir_all(src).ok();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn streams_go_to_ytdlp_with_private_cookies() {
    use std::os::unix::fs::PermissionsExt;
    let r = Rig::new("ytdlp", json!({ "speed_limit": 12345 }));
    let bin = r.dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    // Stands in for yt-dlp: logs its arguments and cookies, writes a file.
    let script = r#"#!/bin/bash
log="$(dirname "$0")/log"; printf '%s\n' "$@" > "$log"
case " $* " in *" --cookies-from-browser "*)
  touch "$(dirname "$0")/browser"; echo 'ERROR: could not find chrome cookies database in "/x"' >&2; exit 1;;
esac
while [ $# -gt 0 ]; do case "$1" in
  -P) dir="$2";; -o) out="$2";; --cookies) cat "$2" >> "$log"; stat -f %Lp "$2" 2>/dev/null >> "$log" || stat -c %a "$2" >> "$log";;
esac; shift; done
name="${out/\%(ext)s/mp4}"; name="${name//%%/%}"
echo "XDMPROG|50|100|NA|10"
echo "[download] Destination: $dir/$name"
echo video > "$dir/$name"
"#;
    let exe = bin.join("yt-dlp");
    std::fs::write(&exe, script).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{path}", bin.display()));

    let id = r.mgr.add_request(AddRequest {
        filename: Some("100% real.m3u8".into()),
        cookie: Some("sid=topsecret".into()),
        referrer: Some("https://site.example/page".into()),
        ..req("https://cdn.example/live/master.m3u8?t=1".into())
    });
    assert_eq!(r.item(&id).source, DownloadSource::Ytdlp);
    r.finish(&id, 10).await;
    assert_eq!(r.item(&id).filename, "100% real.mp4");
    let log = std::fs::read_to_string(bin.join("log")).unwrap();
    let args = log.split("# Netscape").next().unwrap();
    assert!(!args.contains("topsecret"), "cookie visible in the process list");
    assert!(log.contains("cdn.example\tFALSE\t/\tTRUE\t0\tsid\ttopsecret") && log.contains("600"));
    assert!(args.contains("--limit-rate\n12345") && args.contains("--referer\nhttps://site.example/page"));
    assert!(args.trim_end().ends_with("--\nhttps://cdn.example/live/master.m3u8?t=1"));

    // A browser whose cookies can't be read doesn't stop a public video.
    let mut s = r.mgr.settings();
    s.cookies_browser = "chrome".into();
    r.mgr.set_settings(s).unwrap();
    let id = r.mgr.add_request(AddRequest {
        filename: Some("public.m3u8".into()),
        ..req("https://cdn.example/live/public.m3u8".into())
    });
    r.finish(&id, 10).await;
    assert!(bin.join("browser").exists(), "the browser is tried first");
    assert_eq!(r.item(&id).filename, "public.mp4");
}

/// Pause, drop and cap connections at random; the bytes must always match.
#[tokio::test(flavor = "multi_thread")]
async fn chaos_never_corrupts() {
    for seed in 0..12usize {
        let s = Server::start(Behavior {
            size: 4_000_000 + seed * 77_777,
            cut_first: seed * 2,
            cut_after: 30_000 + seed * 20_000,
            stall: seed % 4 == 3,
            max_parallel: if seed % 3 == 0 { 3 } else { 99 },
            block_delay: Duration::from_millis(2),
            seed: seed as u8,
            ..Default::default()
        })
        .await;
        let r = Rig::new("chaos", json!({ "max_connections": 1 + seed, "stall_timeout_secs": 1, "max_retries": 20 }));
        let id = r.add(s.url("x.bin"));
        for k in 0..seed % 5 {
            ms(40 + 35 * k as u64).await;
            r.mgr.pause(&id);
            r.mgr.resume(&id);
        }
        assert!(r.finish(&id, 40).await == s.expected(), "seed {seed}");
        assert!(r.item(&id).segments.is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_download_can_be_limited() {
    let size = 900_000;
    let s = Server::start(Behavior { size, ..Default::default() }).await;
    let r = Rig::new("ownlimit", json!({}));
    let limited = r.mgr.add_request(AddRequest { paused: true, ..req(s.url("slow.bin")) });
    r.mgr.set_speed_limit(&limited, 300_000);
    let start = std::time::Instant::now();
    r.mgr.resume(&limited);
    let free = r.add(s.url("fast.bin"));
    r.finish(&free, 10).await;
    assert!(start.elapsed() < Duration::from_millis(1500), "the other download isn't limited");
    assert!(r.finish(&limited, 15).await == s.expected());
    assert!(start.elapsed() > Duration::from_millis(1800), "took {:?}", start.elapsed());
}
