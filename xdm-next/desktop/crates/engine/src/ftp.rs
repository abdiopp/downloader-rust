//! Minimal passive-mode FTP client: one connection, with resume.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use crate::download::{backoff, open_part, retry_note, Failure, Job, RunOutcome, Sink};
use crate::limit::Signal;
use crate::util::percent_decode;

struct Conn {
    ctrl: BufReader<TcpStream>,
    timeout: Duration,
}

struct Target {
    host: String,
    port: u16,
    user: String,
    pass: String,
    path: String,
}

fn fail(message: impl Into<String>, retry: bool) -> Failure {
    Failure { message: message.into(), retry, wait: None, refused: false }
}

fn parse(url: &str) -> Result<Target, Failure> {
    let u = url::Url::parse(url).map_err(|e| fail(e.to_string(), false))?;
    let or = |s: &str, d: &str| if s.is_empty() { d.to_string() } else { percent_decode(s) };
    let t = Target {
        host: u.host_str().unwrap_or("").trim_matches(['[', ']']).to_string(),
        port: u.port().unwrap_or(21),
        user: or(u.username(), "anonymous"),
        pass: or(u.password().unwrap_or(""), "anonymous@"),
        path: percent_decode(u.path()),
    };
    // A line break would smuggle extra commands to the server.
    if [&t.user, &t.pass, &t.path].iter().any(|s| s.contains(['\r', '\n', '\0'])) {
        return Err(fail("Invalid FTP address", false));
    }
    Ok(t)
}

impl Conn {
    async fn open(t: &Target, timeout: Duration) -> Result<Conn, Failure> {
        let s = tokio::time::timeout(timeout, TcpStream::connect((t.host.as_str(), t.port)))
            .await
            .map_err(|_| fail("Connection timed out", true))?
            .map_err(|e| fail(format!("Couldn't connect: {e}"), true))?;
        let mut c = Conn { ctrl: BufReader::new(s), timeout };
        c.expect(None, &[220]).await?;
        let (code, _) = c.expect(Some(&format!("USER {}", t.user)), &[230, 331]).await?;
        if code == 331 {
            c.expect(Some(&format!("PASS {}", t.pass)), &[230, 202]).await?;
        }
        c.expect(Some("TYPE I"), &[200]).await?;
        Ok(c)
    }

    /// Send a command and read its (possibly multi-line) reply.
    async fn cmd(&mut self, cmd: Option<&str>) -> Result<(u16, String), Failure> {
        let io = async {
            if let Some(c) = cmd {
                self.ctrl.get_mut().write_all(format!("{c}\r\n").as_bytes()).await?;
            }
            let mut first: Option<String> = None;
            loop {
                let mut raw = Vec::new();
                // Bounded, so a hostile server can't exhaust memory.
                let n = (&mut self.ctrl).take(8192).read_until(b'\n', &mut raw).await?;
                if n == 0 {
                    return Err(std::io::ErrorKind::UnexpectedEof.into());
                }
                let line = String::from_utf8_lossy(&raw).trim_end().to_string();
                let code = first.get_or_insert_with(|| line.chars().take(3).collect()).clone();
                if line.starts_with(&code) && line.chars().nth(3) != Some('-') {
                    return Ok((code.parse().unwrap_or(0), line));
                }
            }
        };
        match tokio::time::timeout(self.timeout, io).await {
            Ok(r) => r.map_err(|e: std::io::Error| fail(format!("Connection lost: {e}"), true)),
            Err(_) => Err(fail("Server stopped responding", true)),
        }
    }

    async fn expect(&mut self, cmd: Option<&str>, ok: &[u16]) -> Result<(u16, String), Failure> {
        let (code, line) = self.cmd(cmd).await?;
        if ok.contains(&code) {
            return Ok((code, line));
        }
        // 4xx is "try again later", 5xx is permanent.
        Err(fail(format!("FTP {line}"), (400..500).contains(&code)))
    }

    async fn passive(&mut self) -> Result<TcpStream, Failure> {
        let peer = self
            .ctrl
            .get_ref()
            .peer_addr()
            .map_err(|e| fail(e.to_string(), true))?;
        let (code, line) = self.cmd(Some("EPSV")).await?;
        let port = if code == 229 {
            line.rsplit('|').nth(1).and_then(|p| p.parse().ok())
        } else {
            let (_, line) = self.expect(Some("PASV"), &[227]).await?;
            let n: Vec<u16> = line[3..]
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|p| p.parse().ok())
                .collect();
            (n.len() >= 6 && n[n.len() - 2] < 256 && n[n.len() - 1] < 256)
                .then(|| n[n.len() - 2] * 256 + n[n.len() - 1])
        };
        let port = port.ok_or_else(|| fail("FTP server gave no data port", false))?;
        // Always the control connection's address: the one in a PASV reply is
        // often a private address, and could point us at a third party.
        tokio::time::timeout(self.timeout, TcpStream::connect((peer.ip(), port)))
            .await
            .map_err(|_| fail("Connection timed out", true))?
            .map_err(|e| fail(format!("Couldn't open data connection: {e}"), true))
    }

    async fn size(&mut self, path: &str) -> Option<u64> {
        let (code, line) = self.cmd(Some(&format!("SIZE {path}"))).await.ok()?;
        (code == 213).then(|| line[4..].trim().parse().ok())?
    }
}

/// Size of the remote file, if the server reports it.
pub async fn probe(url: &str, timeout: Duration) -> Result<Option<u64>, Failure> {
    let t = parse(url)?;
    Ok(Conn::open(&t, timeout).await?.size(&t.path).await)
}

/// Run an FTP transfer, resuming from the bytes already on disk.
pub async fn run(job: Arc<Job>) -> RunOutcome {
    let target = match parse(&job.url) {
        Ok(t) => t,
        Err(f) => return RunOutcome::Failed(f.message),
    };
    let file = match open_part(&job.part_path) {
        Ok(f) => Arc::new(f),
        Err(e) => return RunOutcome::Failed(format!("Couldn't create the file: {e}")),
    };
    let mut failures = 0;
    loop {
        let before = job.progress.done();
        job.progress.active.store(1, Ordering::Relaxed);
        let res = tokio::select! {
            s = job.control.stopped() => Err(Ok(s)),
            r = attempt(&job, &target, file.clone()) => r.map_err(Err),
        };
        job.progress.active.store(0, Ordering::Relaxed);
        let fail = match res {
            Ok(()) => {
                job.progress.set_note(None);
                return RunOutcome::Completed;
            }
            Err(Ok(s)) => return s.into(),
            Err(Err(f)) => f,
        };
        failures = if job.progress.done() > before + 65_536 { 1 } else { failures + 1 };
        if !fail.retry || failures > job.max_retries {
            job.progress.set_note(None);
            return RunOutcome::Failed(fail.message);
        }
        let wait = backoff(job.retry_delay, failures);
        job.progress
            .set_note(Some(retry_note(&fail.message, wait, failures, job.max_retries)));
        if let Some(s) = job.control.sleep(wait).await {
            return s.into();
        }
    }
}

async fn attempt(job: &Job, t: &Target, file: Arc<std::fs::File>) -> Result<(), Failure> {
    let mut c = Conn::open(t, job.stall).await?;
    let size = c.size(&t.path).await;
    let mut offset = job.progress.done();
    if job.total.is_some() && size != job.total {
        offset = 0; // The file changed; what we have is useless.
    }
    let mut data = c.passive().await?;
    if offset > 0 && c.cmd(Some(&format!("REST {offset}"))).await?.0 != 350 {
        offset = 0;
    }
    if offset == 0 {
        file.set_len(0).map_err(|e| fail(e.to_string(), false))?;
    }
    c.expect(Some(&format!("RETR {}", t.path)), &[125, 150]).await?;
    job.progress.set_note(None);

    let mut sink = Sink::single(file, &job.progress, offset);
    let mut buf = vec![0u8; 64 * 1024];
    let res = loop {
        let n = match tokio::time::timeout(job.stall, data.read(&mut buf)).await {
            Err(_) => break Err(fail("Server stopped responding", true)),
            Ok(Err(e)) => break Err(fail(format!("Connection lost: {e}"), true)),
            Ok(Ok(0)) => break Ok(()),
            Ok(Ok(n)) => n,
        };
        sink.push(&buf[..n]).await.map_err(|e| fail(e, false))?;
        let wait = job.limiter.take(n).max(job.own_limiter.take(n));
        if !wait.is_zero() && job.control.sleep(wait).await.is_some_and(|s| s != Signal::Run) {
            break Ok(());
        }
    };
    sink.flush().await.map_err(|e| fail(e, false))?;
    res?;
    drop(data);
    match size {
        Some(s) if job.progress.done() != s => Err(fail("Connection closed early", true)),
        Some(_) => Ok(()),
        // Without a size, only the server's "transfer complete" tells a
        // finished file from a dropped connection.
        None => c.expect(None, &[226, 250]).await.map(|_| ()),
    }
}
