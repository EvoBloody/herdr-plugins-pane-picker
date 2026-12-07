mod common;
use serde_json::json;
use std::{path::Path, process::Command};

fn binary() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_herdr-pane-picker"));
    command.env_clear();
    command
}

#[test]
fn open_requests_exact_popup_and_does_not_forward_selected_text() {
    let (dir, _client, join) = common::server(1, |request| {
        assert_eq!(request["method"], "plugin.pane.open");
        assert_eq!(
            request["params"],
            json!({
                "plugin_id":"local.pane-picker", "entrypoint":"picker",
                "placement":"popup", "width":"50%", "height":"80%",
                "env":{"PICKER_CALLER_PANE":"w1:p7"}
            })
        );
        format!("{}\n", json!({"id":request["id"],"result":{"type":"ok"}}))
    });
    let output = binary()
        .arg("open")
        .env("HERDR_ENV", "1")
        .env("HERDR_SOCKET_PATH", dir.path().join("api.sock"))
        .env("HERDR_PLUGIN_CONFIG_DIR", dir.path().join("config"))
        .env(
            "HERDR_PLUGIN_CONTEXT_JSON",
            json!({"focused_pane_id":"w1:p7","selected_text":"PRIVATE_SELECTION"}).to_string(),
        )
        .env("HERDR_PANE_ID", "w2:p9")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    join.join().unwrap();
}

#[test]
fn open_reads_popup_width_from_plugin_config() {
    let (dir, _client, join) = common::server(1, |request| {
        assert_eq!(request["method"], "plugin.pane.open");
        assert_eq!(request["params"]["width"], "45%");
        format!("{}\n", json!({"id":request["id"],"result":{"type":"ok"}}))
    });
    std::fs::write(
        dir.path().join("config.toml"),
        "popup_width_percent=45\npreview_width_percent=35",
    )
    .unwrap();
    let output = binary()
        .arg("open")
        .env("HERDR_ENV", "1")
        .env("HERDR_SOCKET_PATH", dir.path().join("api.sock"))
        .env("HERDR_PLUGIN_CONFIG_DIR", dir.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    join.join().unwrap();
}

#[test]
fn help_is_available_outside_herdr_but_open_is_rejected() {
    assert!(binary().arg("--help").output().unwrap().status.success());
    let output = binary().arg("open").output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("inside a Herdr-managed terminal"));
}

#[test]
fn manifest_matches_release_entrypoints_and_popup_geometry() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(root.join("herdr-plugin.toml"))
        .expect("release manifest is required");
    let manifest: toml::Value = toml::from_str(&text).unwrap();
    assert_eq!(manifest["id"].as_str(), Some("local.pane-picker"));
    assert_eq!(
        manifest["build"][0]["command"].as_array().unwrap(),
        &vec!["cargo", "build", "--release", "--locked"]
            .into_iter()
            .map(|s| toml::Value::String(s.into()))
            .collect::<Vec<_>>()
    );
    for (group, id, argument) in [("actions", "open", "open"), ("panes", "picker", "run")] {
        let entry = &manifest[group][0];
        assert_eq!(entry["id"].as_str(), Some(id));
        assert_eq!(
            entry["command"][0].as_str(),
            Some("./target/release/herdr-pane-picker")
        );
        assert_eq!(entry["command"][1].as_str(), Some(argument));
    }
    assert_eq!(manifest["panes"][0]["placement"].as_str(), Some("popup"));
    assert_eq!(manifest["panes"][0]["width"].as_str(), Some("50%"));
    assert_eq!(manifest["panes"][0]["height"].as_str(), Some("80%"));
}
