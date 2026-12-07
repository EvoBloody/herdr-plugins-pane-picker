mod common;
use common::server;
use serde_json::json;
use std::{
    thread,
    time::{Duration, Instant},
};
#[test]
fn calls_use_fresh_connections_and_exact_method_params() {
    let (_dir, client, join) = server(2, |q| {
        assert_eq!(q["method"], "pane.read");
        assert_eq!(
            q["params"],
            json!({"pane_id":"w1:p2","source":"visible","format":"ansi"})
        );
        format!(
            "{}\n",
            json!({"id":q["id"],"result":{"read":{"text":"content"}}})
        )
    });
    for _ in 0..2 {
        assert_eq!(
            client
                .call(
                    "pane.read",
                    json!({"pane_id":"w1:p2","source":"visible","format":"ansi"})
                )
                .unwrap()["read"]["text"],
            "content"
        );
    }
    join.join().unwrap();
}
#[test]
fn api_errors_preserve_error_code_and_message() {
    let (_d, c, j) = server(1, |q| {
        format!(
            "{}\n",
            json!({"id":q["id"],"error":{"code":"pane_not_found","message":"pane no longer exists"}})
        )
    });
    let error = c
        .call("pane.focus", json!({"pane_id":"w1:p2"}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("pane_not_found") && error.contains("no longer exists"));
    j.join().unwrap();
}
#[test]
fn mismatched_response_ids_are_rejected() {
    let (_d, c, j) = server(1, |_| format!("{}\n", json!({"id":"wrong","result":{}})));
    assert!(
        c.call("ping", json!({}))
            .unwrap_err()
            .to_string()
            .contains("ID")
    );
    j.join().unwrap();
}
#[test]
fn early_eof_is_not_empty_success() {
    let (_d, c, j) = server(1, |_| String::new());
    assert!(
        c.call("ping", json!({}))
            .unwrap_err()
            .to_string()
            .contains("closed")
    );
    j.join().unwrap();
}
#[test]
fn response_size_is_bounded() {
    let (_d, c, j) = server(1, |_| "x".repeat(8 * 1024 * 1024 + 100) + "\n");
    let error = c.call("ping", json!({})).unwrap_err().to_string();
    assert!(error.contains("limit"), "{error}");
    j.join().unwrap();
}
#[test]
fn no_response_has_a_deadline() {
    let (_d, c, j) = server(1, |_| {
        thread::sleep(Duration::from_millis(1250));
        String::new()
    });
    let start = Instant::now();
    let error = c.call("ping", json!({})).unwrap_err().to_string();
    assert!(error.contains("timed out"), "{error}");
    assert!(start.elapsed() < Duration::from_millis(1200));
    j.join().unwrap();
}
#[test]
fn drains_large_reply_after_peer_closes() {
    let (_d, c, j) = server(1, |q| {
        format!(
            "{}\n",
            json!({"id":q["id"],"result":{"data":"x".repeat(512*1024)}})
        )
    });
    let reply = c.call("ping", json!({})).unwrap();
    assert_eq!(reply["data"].as_str().unwrap().len(), 512 * 1024);
    j.join().unwrap();
}
#[test]
fn drains_large_reply_while_peer_stays_open() {
    let (_d, c, j) = common::server_with_linger(1, Duration::from_millis(200), |q| {
        format!(
            "{}\n",
            json!({"id":q["id"],"result":{"data":"x".repeat(512*1024)}})
        )
    });
    let reply = c.call("ping", json!({})).unwrap();
    assert_eq!(reply["data"].as_str().unwrap().len(), 512 * 1024);
    j.join().unwrap();
}
#[test]
fn malformed_response_is_reported_without_payload_leak() {
    let (_d, c, j) = server(1, |_| "not-json\n".into());
    let error = c.call("ping", json!({})).unwrap_err().to_string();
    assert!(error.contains("JSON"));
    assert!(!error.contains("not-json"));
    j.join().unwrap();
}
