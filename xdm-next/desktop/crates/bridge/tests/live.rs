//! The bridge over real sockets: who gets in, and what a handoff creates.

use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use xdm_engine::{DownloadSource, Manager};

async fn call(port: u16, method: &str, path: &str, origin: Option<&str>, body: &str) -> String {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let origin = origin.map(|o| format!("Origin: {o}\r\n")).unwrap_or_default();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{origin}Content-Type: application/json\r\n\
         Access-Control-Request-Method: POST\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    out.to_lowercase()
}

#[tokio::test(flavor = "multi_thread")]
async fn extensions_get_in_and_websites_do_not() {
    let dir = std::env::temp_dir().join(format!("xdm-bridge-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = Manager::new(dir.clone(), tokio::runtime::Handle::current(), Arc::new(|_| {}));
    let mut s = mgr.settings();
    s.download_dir = dir.to_string_lossy().to_string();
    s.max_retries = 0;
    mgr.set_settings(s).unwrap();
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    tokio::spawn(xdm_bridge::serve(mgr.clone(), port));
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    let body = r#"{"url":"http://127.0.0.1:9/a.zip","filename":"a.zip"}"#;
    let evil = Some("https://evil.example");
    let ext = Some("chrome-extension://abcdefgh");

    assert!(call(port, "GET", "/sync", evil, "").await.starts_with("http/1.1 403"));
    assert!(call(port, "POST", "/download", evil, body).await.starts_with("http/1.1 403"));
    let preflight = call(port, "OPTIONS", "/download", evil, "").await;
    assert!(!preflight.contains("access-control-allow-origin"), "{preflight}");
    assert!(mgr.list().is_empty());

    let preflight = call(port, "OPTIONS", "/download", ext, "").await;
    assert!(preflight.contains("access-control-allow-origin: chrome-extension://abcdefgh"), "{preflight}");
    assert!(call(port, "POST", "/download", ext, body).await.starts_with("http/1.1 200"));
    assert_eq!(mgr.list().len(), 1);
    call(port, "POST", "/download", ext, r#"{"url":"/etc/passwd.torrent"}"#).await;
    assert_eq!(mgr.list().len(), 1, "local paths are refused");

    let media = r#"{"url":"https://cdn.example/x/master.m3u8","title":"My Talk - YouTube","contentType":""}"#;
    call(port, "POST", "/media", ext, media).await;
    let m = &mgr.media_list()[0];
    assert_eq!((m.source, m.file.as_str()), (DownloadSource::Ytdlp, "My Talk.mp4"));

    // Videos found in a tab keep the browser's sign-in, and its latest one.
    for sid in ["old", "new"] {
        let tab = format!(
            r#"{{"tabUrl":"https://www.youtube.com/watch?v=abcdefghijk","tabTitle":"Talk","cookie":"sid={sid}"}}"#
        );
        call(port, "POST", "/tab-update", ext, &tab).await;
    }
    let found = mgr.media_list().into_iter().find(|m| m.url.contains("abcdefghijk")).unwrap();
    assert_eq!(found.cookie.as_deref(), Some("sid=new"));

    // A quality picked on the page's video button becomes a download.
    let grab = r#"{"url":"https://www.youtube.com/watch?v=abcdefghijk","title":"Talk","quality":"720","cookie":"sid=new"}"#;
    assert!(call(port, "POST", "/video-grab", ext, grab).await.contains("\"id\""));
    let item = mgr.list().into_iter().find(|i| i.url.contains("abcdefghijk")).unwrap();
    assert_eq!(item.source, DownloadSource::Ytdlp);
    assert_eq!((item.quality.as_deref(), item.cookie.as_deref()), (Some("720"), Some("sid=new")));
    std::fs::remove_dir_all(dir).ok();
}
