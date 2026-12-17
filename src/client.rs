use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use socket2::{Domain, SockAddr, Socket, Type};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone)]
pub struct Client {
    path: PathBuf,
    timeout: Duration,
    max_bytes: usize,
    sequence: Arc<AtomicU64>,
}
/// Long-lived socket that receives Herdr focus-change pushes.
///
/// The picker never sees its own pane in these events (plugin popups are
/// outside the tracked pane tree), so any `pane_focused` frame means focus
/// moved somewhere else: time to close.
pub struct FocusStream {
    stream: UnixStream,
    buffer: Vec<u8>,
    chunk: [u8; 4096],
}
impl Client {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            timeout: Duration::from_secs(1),
            max_bytes: 8 * 1024 * 1024,
            sequence: Arc::new(AtomicU64::new(1)),
        }
    }
    /// Subscribe to pane focus changes over a dedicated connection.
    ///
    /// Returns `None` when Herdr rejects or cannot serve the subscription:
    /// blur-close is then unavailable, but the picker keeps working.
    pub fn subscribe_pane_focus(&self) -> Option<FocusStream> {
        let start = Instant::now();
        let id = format!(
            "picker-{}-{}",
            std::process::id(),
            self.sequence.fetch_add(1, Ordering::Relaxed)
        );
        let socket = Socket::new(Domain::UNIX, Type::STREAM, None).ok()?;
        let address = SockAddr::unix(&self.path).ok()?;
        socket.connect_timeout(&address, self.timeout).ok()?;
        let fd: std::os::fd::OwnedFd = socket.into();
        let mut stream = UnixStream::from(fd);
        stream.set_nonblocking(true).ok()?;
        let mut request = serde_json::to_vec(&json!({
            "id":id,
            "method":"events.subscribe",
            "params":{"subscriptions":[{"type":"pane.focused"}]},
        }))
        .ok()?;
        request.push(b'\n');
        stream.write_all(&request).ok()?;
        let mut buffer = Vec::new();
        let newline = read_line_nonblocking(&mut stream, &mut buffer, start, self.timeout)?;
        let envelope: Value = serde_json::from_slice(&buffer[..newline]).ok()?;
        if envelope["id"].as_str() != Some(&id) || envelope.get("error").is_some() {
            return None;
        }
        if envelope["result"]["type"].as_str() != Some("subscription_started") {
            return None;
        }
        Some(FocusStream {
            stream,
            buffer: buffer[newline + 1..].to_vec(),
            chunk: [0u8; 4096],
        })
    }
    pub fn call(&self, method: &str, params: Value) -> Result<Value> {
        let start = Instant::now();
        let id = format!(
            "picker-{}-{}",
            std::process::id(),
            self.sequence.fetch_add(1, Ordering::Relaxed)
        );
        let socket =
            Socket::new(Domain::UNIX, Type::STREAM, None).context("Cannot create API socket")?;
        let address = SockAddr::unix(&self.path).context("Invalid Herdr socket path")?;
        socket
            .connect_timeout(&address, self.timeout)
            .map_err(|e| io_error("API connection", e))?;
        let fd: std::os::fd::OwnedFd = socket.into();
        let mut stream = UnixStream::from(fd);
        stream
            .set_write_timeout(Some(remaining(start, self.timeout)?))
            .context("Set API write timeout")?;
        let mut request = serde_json::to_vec(&json!({"id":id,"method":method,"params":params}))?;
        request.push(b'\n');
        stream
            .write_all(&request)
            .map_err(|e| io_error("API write", e))?;
        // Darwin can reject SO_RCVTIMEO changes after the peer has closed,
        // even while response bytes remain buffered. Drain in nonblocking
        // mode against one absolute deadline instead of resetting timeouts.
        stream
            .set_nonblocking(true)
            .context("Set nonblocking API read")?;
        let mut response = Vec::new();
        let mut buffer = [0u8; 8192];
        loop {
            let budget = remaining(start, self.timeout)?;
            let count = match stream.read(&mut buffer) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::park_timeout(budget.min(Duration::from_millis(2)));
                    continue;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(io_error("API read", e)),
            };
            if count == 0 {
                bail!("API connection closed before a complete response");
            }
            let newline = buffer[..count].iter().position(|&b| b == b'\n');
            let take = newline.unwrap_or(count);
            if response.len() + take > self.max_bytes {
                bail!("API response exceeded the size limit");
            }
            response.extend_from_slice(&buffer[..take]);
            if newline.is_some() {
                break;
            }
        }
        let envelope: Value =
            serde_json::from_slice(&response).context("Invalid JSON API response")?;
        if envelope["id"].as_str() != Some(&id) {
            bail!("API response ID does not match the request");
        }
        if let Some(error) = envelope.get("error") {
            bail!(
                "{}: {}",
                error["code"].as_str().unwrap_or("api_error"),
                error["message"]
                    .as_str()
                    .unwrap_or("Herdr rejected the request")
            );
        }
        envelope
            .get("result")
            .cloned()
            .context("API response is missing a result")
    }
}
impl FocusStream {
    /// Blocks until a focus event arrives: `Some(())` when any pane was
    /// focused (the picker lost focus), `None` when the stream ended or
    /// `stop` was set.
    pub fn recv(&mut self, stop: &AtomicBool) -> Option<()> {
        loop {
            if let Some(newline) = self.buffer.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.buffer.drain(..=newline).collect();
                if let Ok(envelope) = serde_json::from_slice::<Value>(&line[..line.len() - 1])
                    && envelope["event"].as_str() == Some("pane_focused")
                {
                    return Some(());
                }
                continue;
            }
            if self.buffer.len() > 1024 * 1024 {
                return None;
            }
            match self.stream.read(&mut self.chunk) {
                Ok(0) => return None,
                Ok(count) => self.buffer.extend_from_slice(&self.chunk[..count]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if stop.load(Ordering::Relaxed) {
                        return None;
                    }
                    std::thread::park_timeout(Duration::from_millis(50));
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
    }
}
/// Reads bytes until a newline (inclusive) is buffered; returns its position.
/// Bytes beyond the newline stay in `buffer` for the next frame.
fn read_line_nonblocking(
    stream: &mut UnixStream,
    buffer: &mut Vec<u8>,
    start: Instant,
    timeout: Duration,
) -> Option<usize> {
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(newline) = buffer.iter().position(|&b| b == b'\n') {
            return Some(newline);
        }
        if buffer.len() > 8 * 1024 * 1024 {
            return None;
        }
        match stream.read(&mut chunk) {
            Ok(0) => return None,
            Ok(count) => buffer.extend_from_slice(&chunk[..count]),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                let budget = remaining(start, timeout).ok()?;
                std::thread::park_timeout(budget.min(Duration::from_millis(10)));
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}
fn remaining(start: Instant, timeout: Duration) -> Result<Duration> {
    timeout
        .checked_sub(start.elapsed())
        .filter(|d| !d.is_zero())
        .context("API request timed out")
}
fn io_error(stage: &str, error: io::Error) -> anyhow::Error {
    if matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ) {
        anyhow!("{stage} timed out")
    } else {
        anyhow!("{stage} failed: {error}")
    }
}
