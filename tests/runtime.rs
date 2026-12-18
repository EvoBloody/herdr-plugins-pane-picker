mod common;
use herdr_pane_picker::{
    model::{Kind, Node},
    preview::PreviewMode,
    runtime::{Background, Update},
};
use serde_json::json;
use std::time::{Duration, Instant};
#[test]
fn focus_subscription_delivers_loss_and_rejections_are_ignored() {
    use herdr_pane_picker::client::Client;
    use std::io::{BufRead, Write};
    use std::os::unix::net::UnixListener;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::thread;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        std::io::BufReader::new(&stream)
            .read_line(&mut line)
            .unwrap();
        let request: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(request["method"], "events.subscribe");
        assert_eq!(
            request["params"]["subscriptions"],
            json!([{"type": "pane.focused"}])
        );
        stream
            .write_all(
                json!({"id": request["id"], "result": {"type": "subscription_started"}})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
        let _ = stream.write_all(b"\n");
        stream
            .write_all(
                json!({"event": "pane_focused", "data": {"pane_id": "w2:p1", "type": "pane_focused", "workspace_id": "w2"}})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
        let _ = stream.write_all(b"\n");
        thread::sleep(Duration::from_millis(400));
        drop(stream);
        // Second subscription is rejected by the server.
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        std::io::BufReader::new(&stream)
            .read_line(&mut line)
            .unwrap();
        let request: serde_json::Value = serde_json::from_str(&line).unwrap();
        stream
            .write_all(
                json!({"id": request["id"], "error": {"code": "unsupported", "message": "events unavailable"}})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
        let _ = stream.write_all(b"\n");
    });
    let client = Client::new(path);
    let mut stream = client
        .subscribe_pane_focus()
        .expect("subscription must start against a confirming server");
    let stop = Arc::new(AtomicBool::new(false));
    assert!(
        stream.recv(&stop).is_some(),
        "a pushed pane_focused frame must surface as focus loss"
    );
    assert!(
        client.subscribe_pane_focus().is_none(),
        "a rejected subscription must degrade to None instead of failing"
    );
    server.join().unwrap();
}

#[test]
fn watch_focus_loss_surfaces_a_focus_lost_update() {
    use herdr_pane_picker::client::Client;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::thread;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        let request: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(request["method"], "events.subscribe");
        stream
            .write_all(
                json!({"id": request["id"], "result": {"type": "subscription_started"}})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
        let _ = stream.write_all(b"\n");
        thread::sleep(Duration::from_millis(100));
        let _ = stream.write_all(
            json!({"event": "pane_focused", "data": {"pane_id": "w3:pG", "type": "pane_focused", "workspace_id": "w3"}})
                .to_string()
                .as_bytes(),
        );
        let _ = stream.write_all(b"\n");
        thread::sleep(Duration::from_millis(400));
    });
    let mut background = Background::new(Client::new(path));
    background.watch_focus_loss();
    match background
        .events
        .recv_timeout(Duration::from_secs(3))
        .unwrap()
    {
        Update::FocusLost => {}
        _ => panic!("expected a FocusLost update"),
    }
    drop(background);
    server.join().unwrap();
}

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
fn mouse_hover_selects_visible_rows_and_left_click_jumps() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use herdr_pane_picker::state::Action;
    use herdr_pane_picker::{
        config::Config, model::Inventory, preview::PreviewView, runtime, state::State, ui,
    };
    use ratatui::layout::Rect;
    use runtime::mouse_action;
    let snapshot = json!({
        "workspaces":[{"workspace_id":"w1","number":1,"label":"api","active_tab_id":"w1:t1"}],
        "tabs":[{"tab_id":"w1:t1","workspace_id":"w1","number":1,"label":"jobs"}],
        "panes":[
            {"pane_id":"w1:p1","workspace_id":"w1","tab_id":"w1:t1","label":"terminal","cwd":"/a","agent_status":"idle"},
            {"pane_id":"w1:p2","workspace_id":"w1","tab_id":"w1:t1","label":"terminal","cwd":"/b","agent_status":"idle"}
        ],
        "layouts":[{"tab_id":"w1:t1","focused_pane_id":"w1:p1"}],
        "agents":[],
        "focused_pane_id":"w1:p1"
    });
    let mut state = State::new(
        Config::default(),
        Inventory::from_snapshot(&snapshot).unwrap(),
        Some("w1:p1".into()),
    );
    let mut preview = PreviewView::default();
    let areas = ui::Areas {
        tree: Rect::new(1, 6, 82, 27),
        preview: Rect::new(84, 6, 56, 27),
    };
    let mouse = |kind, row| MouseEvent {
        kind,
        column: 20,
        row,
        modifiers: KeyModifiers::NONE,
    };
    // Hovering the w1:p2 row (index 3 → y = tree.y + 3) selects it without jumping.
    assert!(
        mouse_action(
            &mut state,
            &mut preview,
            areas,
            mouse(MouseEventKind::Moved, 9)
        )
        .is_none()
    );
    assert_eq!(state.selected.as_deref(), Some("w1:p2"));
    // Parent rows are not selectable and off-list space is a no-op.
    assert!(
        mouse_action(
            &mut state,
            &mut preview,
            areas,
            mouse(MouseEventKind::Moved, 6)
        )
        .is_none()
    );
    assert_eq!(state.selected.as_deref(), Some("w1:p2"));
    assert!(
        mouse_action(
            &mut state,
            &mut preview,
            areas,
            mouse(MouseEventKind::Moved, 40)
        )
        .is_none()
    );
    assert_eq!(state.selected.as_deref(), Some("w1:p2"));
    // Hover outside the tree must not touch the selection.
    assert!(
        mouse_action(
            &mut state,
            &mut preview,
            areas,
            mouse(MouseEventKind::Moved, 3)
        )
        .is_none()
    );
    assert_eq!(state.selected.as_deref(), Some("w1:p2"));
    // Left click on the hovered pane jumps to it.
    match mouse_action(
        &mut state,
        &mut preview,
        areas,
        mouse(MouseEventKind::Down(MouseButton::Left), 9),
    ) {
        Some(Action::Focus(node)) => assert_eq!(node.id, "w1:p2"),
        other => panic!("left click must jump: {other:?}"),
    }
    assert_eq!(state.selected.as_deref(), Some("w1:p2"));
    // Clicking a parent row neither selects nor jumps.
    assert!(
        mouse_action(
            &mut state,
            &mut preview,
            areas,
            mouse(MouseEventKind::Down(MouseButton::Left), 6)
        )
        .is_none()
    );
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
