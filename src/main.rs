use anyhow::{Context, Result, bail};
use herdr_pane_picker::{client::Client, config::Config, runtime, ui::clean};
use serde_json::{Value, json};
use std::{env, path::PathBuf};

fn main() {
    if let Err(error) = entry() {
        eprintln!("Pane Picker: {}", clean(&format!("{error:#}")));
        std::process::exit(1);
    }
}
fn entry() -> Result<()> {
    let mut args = env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "run".into());
    if args.next().is_some() {
        bail!("Usage: herdr-pane-picker [open|run|--help|--version]");
    }
    match command.as_str() {
        "--help" | "-h" => {
            println!(
                "Pane Picker — workspace / tab / pane navigation\n\nUsage: herdr-pane-picker [open|run]\n\nRun from Herdr. Configure selectable_nodes and status_filters in the plugin config.toml."
            );
            return Ok(());
        }
        "--version" => {
            println!("herdr-pane-picker {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        "open" | "run" => {}
        _ => bail!("Unknown command. Use --help."),
    }
    if env::var("HERDR_ENV").as_deref() != Ok("1") {
        bail!("Run Pane Picker inside a Herdr-managed terminal");
    }
    let socket =
        PathBuf::from(env::var_os("HERDR_SOCKET_PATH").context("HERDR_SOCKET_PATH is missing")?);
    let client = Client::new(socket);
    let context: Value = match env::var("HERDR_PLUGIN_CONTEXT_JSON") {
        Ok(text) => serde_json::from_str(&text).context("Invalid Herdr plugin context")?,
        Err(_) => Value::Null,
    };
    let preferred = env::var("PICKER_CALLER_PANE")
        .ok()
        .or_else(|| context["focused_pane_id"].as_str().map(str::to_owned))
        .or_else(|| env::var("HERDR_PANE_ID").ok());
    let path = PathBuf::from(
        env::var_os("HERDR_PLUGIN_CONFIG_DIR").context("HERDR_PLUGIN_CONFIG_DIR is missing")?,
    )
    .join("config.toml");
    let config = Config::load(&path)?;
    if command == "open" {
        let mut extra = json!({});
        if let Some(pane) = preferred {
            extra["PICKER_CALLER_PANE"] = Value::String(pane);
        }
        client.call("plugin.pane.open",json!({"plugin_id":"local.pane-picker","entrypoint":"picker","placement":"popup","width":format!("{}%", config.popup_width_percent),"height":"80%","env":extra}))?;
        return Ok(());
    }
    runtime::run(client, config, preferred)
}
