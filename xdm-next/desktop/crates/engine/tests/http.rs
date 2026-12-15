//! End-to-end HTTP transfers against a misbehaving server.

mod support;

use serde_json::json;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use support::*;
use xdm_engine::DownloadState;

macro_rules! same {
    ($got:expr, $want:expr) => {{
        let (g, w) = ($got, $want);
        assert_eq!(g.len(), w.len(), "length differs");
        assert!(g == w, "content corrupted at byte {:?}", g.iter().zip(&w).position(|(a, b)| a != b));
    }};
}

#[tokio::test(flavor = "multi_thread")]
async fn segmented_download_is_byte_exact() {
    let s = Server::start(Behavior::default()).await;
    let r = Rig::new("basic", json!({}));
    let id = r.add(s.url("a.bin"));
    same!(r.finish(&id, 10).await, s.expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn dropped_connections_are_retried() {
    let s = Server::start(Behavior { cut_first: 5, cut_after: 100_000, ..Default::default() }).await;
    let r = Rig::new("drop", json!({}));
    let id = r.add(s.url("a.bin"));
    same!(r.finish(&id, 15).await, s.expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn stalled_connections_are_replaced() {
    let s = Server::start(Behavior { cut_first: 2, cut_after: 50_000, stall: true, ..Default::default() }).await;
    let r = Rig::new("stall", json!({}));
    let id = r.add(s.url("a.bin"));
    same!(r.finish(&id, 12).await, s.expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_works_while_stalled() {
    let s = Server::start(Behavior { cut_first: 99, cut_after: 0, stall: true, ..Default::default() }).await;
    let r = Rig::new("pausestall", json!({ "stall_timeout_secs": 60 }));
    let id = r.add(s.url("a.bin"));
    r.until(&id, 5, |i| i.state == DownloadState::Downloading).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    r.mgr.pause(&id);
    r.until(&id, 2, |i| i.state == DownloadState::Paused).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn server_that_stops_honouring_ranges_does_not_corrupt() {
    let s = Server::start(Behavior { ranges_only_for_probe: true, ..Default::default() }).await;
    let r = Rig::new("lying", json!({}));
    let id = r.add(s.url("a.bin"));
    same!(r.finish(&id, 10).await, s.expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_and_resume_is_byte_exact() {
    let s = Server::start(Behavior { block_delay: Duration::from_millis(8), ..Default::default() }).await;
    let r = Rig::new("resume", json!({}));
    let id = r.add(s.url("a.bin"));
    for _ in 0..3 {
        r.until(&id, 5, |i| i.state == DownloadState::Downloading).await;
        tokio::time::sleep(Duration::from_millis(90)).await;
        r.mgr.pause(&id);
        r.until(&id, 5, |i| i.state == DownloadState::Paused).await;
        r.mgr.resume(&id);
    }
    same!(r.finish(&id, 15).await, s.expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn resume_without_range_support_restarts_cleanly() {
    let s = Server::start(Behavior { ranges: false, size: 1_000_000, block_delay: Duration::from_millis(8), ..Default::default() }).await;
    let r = Rig::new("norange", json!({}));
    let id = r.add(s.url("a.bin"));
    r.until(&id, 5, |i| i.state == DownloadState::Downloading).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    r.mgr.pause(&id);
    r.until(&id, 5, |i| i.state == DownloadState::Paused).await;
    r.mgr.resume(&id);
    same!(r.finish(&id, 15).await, s.expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn file_changed_on_server_is_not_spliced() {
    let s = Server::start(Behavior { block_delay: Duration::from_millis(30), ..Default::default() }).await;
    let r = Rig::new("changed", json!({}));
    let id = r.add(s.url("a.bin"));
    r.until(&id, 5, |i| i.state == DownloadState::Downloading).await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    r.mgr.pause(&id);
    let it = r.until(&id, 5, |i| i.state == DownloadState::Paused).await;
    assert!(it.downloaded > 100_000 && it.downloaded < 3_000_000, "{}", it.downloaded);
    {
        let mut b = s.behavior.lock().unwrap();
        b.etag = Some("\"v2\"".into());
        b.seed = 77;
    }
    r.mgr.resume(&id);
    same!(r.finish(&id, 15).await, s.expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn same_name_downloads_do_not_share_a_file() {
    let a = Server::start(Behavior { block_delay: Duration::from_millis(5), ..Default::default() }).await;
    let b = Server::start(Behavior { block_delay: Duration::from_millis(5), seed: 99, ..Default::default() }).await;
    let r = Rig::new("samename", json!({}));
    let ia = r.add(a.url("same.bin"));
    let ib = r.add(b.url("same.bin"));
    same!(r.finish(&ia, 10).await, a.expected());
    same!(r.finish(&ib, 10).await, b.expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn server_filename_is_used() {
    let s = Server::start(Behavior { disposition: Some("attachment; filename=\"Real Name.zip\"".into()), ..Default::default() }).await;
    let r = Rig::new("cd", json!({}));
    let id = r.add(s.url("get.php?id=5"));
    r.finish(&id, 10).await;
    assert_eq!(r.item(&id).filename, "Real Name.zip");
    assert!(r.out("Real Name.zip").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn global_speed_limit_is_enforced() {
    let s = Server::start(Behavior { size: 1_500_000, ..Default::default() }).await;
    let r = Rig::new("limit", json!({ "speed_limit": 500_000 }));
    let t = Instant::now();
    let id = r.add(s.url("a.bin"));
    same!(r.finish(&id, 15).await, s.expected());
    let secs = t.elapsed().as_secs_f64();
    assert!((1.8..6.0).contains(&secs), "1.5 MB at 500 KB/s took {secs:.2}s");
}

#[tokio::test(flavor = "multi_thread")]
async fn captured_browser_headers_cannot_break_the_transfer() {
    let s = Server::start(Behavior::default()).await;
    let r = Rig::new("hdrs", json!({}));
    let h: HashMap<String, String> = [
        ("Range", "bytes=500-"),
        ("Accept-Encoding", "gzip, br"),
        ("If-None-Match", "\"v1\""),
        ("Host", "wrong.example"),
        ("__content_type", "video/mp4"),
        ("X-Token", "keep-me"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let id = r.mgr.add(s.url("a.bin"), None, h, None, Some("http://ref.example/".into()));
    same!(r.finish(&id, 10).await, s.expected());
    for q in s.requests.lock().unwrap().iter() {
        assert!(q.get("range").map_or(true, |v| v.len() == 1), "duplicate Range");
        assert!(!q.contains_key("__content_type"), "internal hint leaked");
        assert!(!q.contains_key("if-none-match"));
        assert!(q.get("accept-encoding").map_or(true, |v| v == &["identity"]));
        assert_eq!(q["host"], [s.addr.to_string()]);
        assert_eq!(q["x-token"], ["keep-me"]);
        assert_eq!(q["referer"], ["http://ref.example/"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn connection_capped_server_still_completes() {
    let s = Server::start(Behavior { max_parallel: 2, block_delay: Duration::from_millis(1), ..Default::default() }).await;
    let r = Rig::new("cap", json!({}));
    let id = r.add(s.url("a.bin"));
    same!(r.finish(&id, 20).await, s.expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn http_error_is_reported_not_saved() {
    let s = Server::start(Behavior { status: 404, ..Default::default() }).await;
    let r = Rig::new("404", json!({}));
    let id = r.add(s.url("a.bin"));
    let it = r.until(&id, 10, |i| i.state.is_terminal()).await;
    assert_eq!(it.state, DownloadState::Failed);
    assert!(it.error.unwrap().contains("404"));
    assert_eq!(std::fs::read_dir(r.dir.join("out")).unwrap().count(), 0, "left junk behind");
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_file_completes() {
    let s = Server::start(Behavior { size: 0, ranges: false, ..Default::default() }).await;
    let r = Rig::new("empty", json!({}));
    let id = r.add(s.url("a.txt"));
    assert!(r.finish(&id, 5).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn list_order_survives_restart() {
    let s = Server::start(Behavior { size: 100, ..Default::default() }).await;
    let r = Rig::new("order", json!({}));
    for i in 0..12 {
        let id = r.add(s.url(&format!("{i}.bin")));
        r.finish(&id, 5).await;
    }
    let before: Vec<_> = r.mgr.list().into_iter().map(|i| i.filename).collect();
    let again = open(&r.dir, json!({}));
    let after: Vec<_> = again.list().into_iter().map(|i| i.filename).collect();
    assert_eq!(before, after);
}
