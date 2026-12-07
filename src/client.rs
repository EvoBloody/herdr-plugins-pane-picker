use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use socket2::{Domain, SockAddr, Socket, Type};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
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
impl Client {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            timeout: Duration::from_secs(1),
            max_bytes: 8 * 1024 * 1024,
            sequence: Arc::new(AtomicU64::new(1)),
        }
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
