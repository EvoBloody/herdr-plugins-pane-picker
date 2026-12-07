mod common;
use herdr_pane_picker::{
    model::{Kind, Node},
    preview::PreviewMode,
    runtime::{Background, Update},
};
use serde_json::json;
use std::time::{Duration, Instant};
fn node() -> Node {
    Node {
        id: "w1:p1".into(),
        kind: Kind::Pane,
        depth: 2,
        workspace: "w1".into(),
        tab: Some("w1:t1".into()),
        label: "terminal".into(),
        title: String::new(),
        status: "idle".into(),
        cwd: String::new(),
        branch: String::new(),
        agent: String::new(),
        preview_pane: Some("w1:p1".into()),
        search_fields: vec![],
    }
}
#[test]
fn snapshot_and_preview_are_read_only_and_keep_generation() {
    let (_d, c, j) = common::server(3, |q| match q["method"].as_str().unwrap() {
        "session.snapshot" => {
            assert_eq!(q["params"], json!({}));
            format!(
                "{}\n",
                json!({"id":q["id"],"result":{"snapshot":{"workspaces":[],"tabs":[],"panes":[],"layouts":[],"agents":[]}}})
            )
        }
        "pane.process_info" => {
            assert_eq!(q["params"], json!({"pane_id":"w1:p1"}));
            format!(
                "{}\n",
                json!({"id":q["id"],"result":{"process_info":{"foreground_processes":[{"name":"cat"}]}}})
            )
        }
        "pane.read" => {
            assert_eq!(
                q["params"],
                json!({"pane_id":"w1:p1","source":"visible","format":"ansi"})
            );
            format!(
                "{}\n",
                json!({"id":q["id"],"result":{"read":{"text":"preview text"}}})
            )
        }
        other => panic!("unexpected mutation: {other}"),
    });
    let b = Background::new(c);
    b.snapshot();
    b.preview("w1:p1".into(), 17);
    let mut got_snapshot = false;
    let mut got_preview = false;
    for _ in 0..2 {
        match b.events.recv_timeout(Duration::from_secs(3)).unwrap() {
            Update::Snapshot(Ok(i)) => {
                assert!(i.rows.is_empty());
                got_snapshot = true;
            }
            Update::Preview {
                pane,
                generation,
                mode,
                result,
            } => {
                assert_eq!(pane, "w1:p1");
                assert_eq!(generation, 17);
                assert_eq!(mode, PreviewMode::Wrap);
                assert_eq!(result.unwrap()[0].spans[0].content, "preview text");
                got_preview = true;
            }
            _ => panic!("unexpected event"),
        }
    }
    assert!(got_snapshot && got_preview);
    drop(b);
    j.join().unwrap();
}
#[test]
fn failed_focus_is_not_replaced_by_a_tab_focus() {
    let (_d, c, j) = common::server(1, |q| {
        assert_eq!(q["method"], "pane.focus");
        assert_eq!(q["params"], json!({"pane_id":"w1:p1"}));
        format!(
            "{}\n",
            json!({"id":q["id"],"error":{"code":"pane_not_found","message":"gone"}})
        )
    });
    let b = Background::new(c);
    b.focus(node());
    match b.events.recv_timeout(Duration::from_secs(3)).unwrap() {
        Update::Focused(Err(e)) => assert!(e.contains("pane_not_found")),
        _ => panic!("focus incorrectly succeeded"),
    };
    drop(b);
    j.join().unwrap();
}
#[test]
fn slow_preview_does_not_block_requesting_new_selection() {
    let (_d, c, _j) = common::server(2, |q| {
        if q["method"] == "pane.process_info" {
            return format!(
                "{}\n",
                json!({"id":q["id"],"result":{"process_info":{"foreground_processes":[]}}})
            );
        }
        assert_eq!(q["method"], "pane.read");
        std::thread::sleep(Duration::from_millis(100));
        format!(
            "{}\n",
            json!({"id":q["id"],"result":{"read":{"text":"data"}}})
        )
    });
    let b = Background::new(c);
    let start = Instant::now();
    for generation in 0..1000 {
        b.preview("w1:p1".into(), generation);
    }
    assert!(start.elapsed() < Duration::from_millis(100));
    assert!(matches!(
        b.events.recv_timeout(Duration::from_secs(3)).unwrap(),
        Update::Preview { .. }
    ));
}

#[test]
fn process_evidence_is_cached_across_preview_refreshes() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&count);
    let (_d, client, join) = common::server(3, move |q| {
        let result = match q["method"].as_str().unwrap() {
            "pane.process_info" => {
                seen.fetch_add(1, Ordering::Relaxed);
                json!({"process_info":{"foreground_processes":[{"name":"tail"}]}})
            }
            "pane.read" => json!({"read":{"text":"some ordinary output"}}),
            other => panic!("unexpected API method: {other}"),
        };
        format!("{}\n", json!({"id":q["id"],"result":result}))
    });
    let background = Background::new(client);
    for generation in [1, 2] {
        background.preview("w1:p1".into(), generation);
        assert!(matches!(
            background
                .events
                .recv_timeout(Duration::from_secs(3))
                .unwrap(),
            Update::Preview {
                mode: PreviewMode::Wrap,
                result: Ok(_),
                ..
            }
        ));
    }
    assert_eq!(count.load(Ordering::Relaxed), 1);
    drop(background);
    join.join().unwrap();
}
#[test]
fn unavailable_process_metadata_defaults_to_scroll_without_losing_preview() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let seen = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&seen);
    let (_d, client, join) = common::server(2, move |q| {
        count.fetch_add(1, Ordering::Relaxed);
        if q["method"] == "pane.process_info" {
            return format!(
                "{}\n",
                json!({"id":q["id"],"error":{"code":"unsupported","message":"optional evidence unavailable"}})
            );
        }
        assert_eq!(q["method"], "pane.read");
        format!(
            "{}\n",
            json!({"id":q["id"],"result":{"read":{"text":"unrecognized ordinary output"}}})
        )
    });
    let background = Background::new(client);
    background.preview("w1:p1".into(), 3);
    match background
        .events
        .recv_timeout(Duration::from_secs(3))
        .unwrap()
    {
        Update::Preview { mode, result, .. } => {
            assert_eq!(mode, PreviewMode::Scroll);
            assert_eq!(
                result.unwrap()[0].spans[0].content,
                "unrecognized ordinary output"
            );
        }
        _ => panic!("expected successful preview"),
    }
    assert_eq!(
        seen.load(Ordering::Relaxed),
        2,
        "Both process evidence and preview must be requested"
    );
    drop(background);
    join.join().unwrap();
}
