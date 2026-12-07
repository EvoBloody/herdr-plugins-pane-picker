use anyhow::Result;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SelectableNodes {
    #[default]
    Panes,
    All,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub selectable_nodes: SelectableNodes,
    pub status_filters: bool,
    pub popup_width_percent: u16,
    pub preview_width_percent: u16,
    pub preview_info_percent: u16,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            selectable_nodes: SelectableNodes::Panes,
            status_filters: false,
            popup_width_percent: 50,
            preview_width_percent: 40,
            preview_info_percent: 15,
        }
    }
}
impl Config {
    pub fn load(path: &std::path::Path) -> Result<Self> {
        use anyhow::Context;
        use std::{
            fs,
            io::{ErrorKind, Write},
        };
        if !path.exists() {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).context("Cannot create picker config directory")?;
            }
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
            {
                Ok(mut file) => file
                    .write_all(include_str!("../config.example.toml").as_bytes())
                    .context("Cannot seed picker configuration")?,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e).context("Cannot create picker configuration"),
            }
        }
        let metadata = fs::metadata(path).context("Cannot read picker configuration")?;
        anyhow::ensure!(
            metadata.is_file() && metadata.len() <= 65536,
            "Picker configuration must be a regular file under 64 KiB"
        );
        Self::parse(&fs::read_to_string(path).context("Cannot read picker configuration")?)
    }
    pub fn parse(text: &str) -> Result<Self> {
        let config: Self = toml::from_str(text)
            .map_err(|e| anyhow::anyhow!("Invalid picker configuration: {e}"))?;
        anyhow::ensure!(
            (1..=100).contains(&config.popup_width_percent),
            "Invalid picker configuration: popup_width_percent must be between 1 and 100"
        );
        anyhow::ensure!(
            (1..=99).contains(&config.preview_width_percent),
            "Invalid picker configuration: preview_width_percent must be between 1 and 99"
        );
        anyhow::ensure!(
            (1..=99).contains(&config.preview_info_percent),
            "Invalid picker configuration: preview_info_percent must be between 1 and 99"
        );
        Ok(config)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_config_is_seeded_without_overwriting_user_edits() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config/config.toml");
        assert_eq!(
            Config::load(&p).unwrap().selectable_nodes,
            SelectableNodes::Panes
        );
        std::fs::write(&p, "selectable_nodes='all'\nstatus_filters=true").unwrap();
        let c = Config::load(&p).unwrap();
        assert_eq!(c.selectable_nodes, SelectableNodes::All);
        assert!(c.status_filters);
        assert!(std::fs::read_to_string(&p).unwrap().contains("'all'"));
    }
    #[test]
    fn invalid_existing_config_is_not_replaced() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        std::fs::write(&p, "status_filters='wrong'").unwrap();
        assert!(Config::load(&p).is_err());
        assert_eq!(
            std::fs::read_to_string(p).unwrap(),
            "status_filters='wrong'"
        );
    }
    #[test]
    fn defaults_allow_search_and_select_panes() {
        let c = Config::parse("").unwrap();
        assert_eq!(c.selectable_nodes, SelectableNodes::Panes);
        assert!(!c.status_filters);
        assert_eq!(c.popup_width_percent, 50);
        assert_eq!(c.preview_width_percent, 40);
        assert_eq!(c.preview_info_percent, 15);
    }
    #[test]
    fn both_config_modes_are_loadable() {
        let c = Config::parse("selectable_nodes='all'\nstatus_filters=true").unwrap();
        assert_eq!(c.selectable_nodes, SelectableNodes::All);
        assert!(c.status_filters);
    }
    #[test]
    fn layout_percentages_are_loadable_and_validated() {
        for valid in [
            "popup_width_percent=45\npreview_width_percent=35",
            "popup_width_percent=100\npreview_width_percent=1",
        ] {
            Config::parse(valid).expect("valid layout percentages");
        }
        for invalid in [
            "popup_width_percent=0",
            "popup_width_percent=101",
            "preview_width_percent=0",
            "preview_width_percent=100",
            "popup_width_percent='30%'",
            "preview_width_percent=40.5",
        ] {
            assert!(Config::parse(invalid).is_err(), "{invalid}");
        }
    }
    #[test]
    fn preview_info_percentage_is_configurable_and_validated() {
        for valid in [
            "preview_info_percent=15",
            "preview_info_percent=35",
            "preview_info_percent=1",
            "preview_info_percent=99",
        ] {
            Config::parse(valid).expect("valid info share");
        }
        for invalid in [
            "preview_info_percent=0",
            "preview_info_percent=100",
            "preview_info_percent='15%'",
            "preview_info_percent=15.5",
        ] {
            assert!(Config::parse(invalid).is_err(), "{invalid}");
        }
    }
    #[test]
    fn invalid_values_do_not_silently_fallback() {
        for text in [
            "selectable_nodes='tabs'",
            "status_filters='true'",
            "status_filter=true",
        ] {
            assert!(Config::parse(text).is_err(), "{text}");
        }
    }
}
