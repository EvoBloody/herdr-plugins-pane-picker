use herdr_pane_picker::client::Client;
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    thread,
};
pub fn server<F: Fn(Value) -> String + Send + 'static>(
    count: usize,
    respond: F,
) -> (tempfile::TempDir, Client, thread::JoinHandle<()>) {
    server_with_linger(count, std::time::Duration::ZERO, respond)
}
pub fn server_with_linger<F: Fn(Value) -> String + Send + 'static>(
    count: usize,
    linger: std::time::Duration,
    respond: F,
) -> (tempfile::TempDir, Client, thread::JoinHandle<()>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("api.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let join = thread::spawn(move || {
        for _ in 0..count {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            let _ = stream.write_all(respond(request).as_bytes());
            thread::sleep(linger);
        }
    });
    (dir, Client::new(path), join)
}
