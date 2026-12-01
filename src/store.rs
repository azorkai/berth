//! Settings kept on disk (`config.json` in the user's config directory).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::endpoint::Endpoint;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    /// Seconds between container list refreshes.
    pub refresh_secs: f32,
    /// Lines kept per log view.
    pub log_max_lines: usize,
    pub log_timestamps: bool,
    pub log_tail: u64,
    pub terminal_font_size: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::Dark,
            refresh_secs: 2.0,
            log_max_lines: 20_000,
            log_timestamps: false,
            log_tail: 500,
            terminal_font_size: 13.0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub settings: Settings,
    /// `Endpoint::key()` of the last engine that worked.
    pub last_endpoint: Option<String>,
    /// Engines the user added by hand.
    pub custom_endpoints: Vec<Endpoint>,
}

impl Config {
    pub fn add_custom(&mut self, ep: Endpoint) {
        if !self.custom_endpoints.iter().any(|e| e.host == ep.host) {
            self.custom_endpoints.push(ep);
        }
    }

    pub fn remove_custom(&mut self, host: &str) {
        self.custom_endpoints.retain(|e| e.host != host);
    }
}

pub fn config_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("dev", "azorkai", "berth")
        .map(|d| d.config_dir().join("config.json"))
}

pub fn load_from(path: &Path) -> Config {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

/// Writes through a temporary file so a crash never leaves half a config behind.
pub fn save_to(path: &Path, cfg: &Config) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(cfg).unwrap_or_default())?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::endpoint::Source;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("berth-store-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("config.json")
    }

    #[test]
    fn roundtrip() {
        let p = tmp("rt");
        let mut c = Config::default();
        c.settings.theme = ThemeChoice::Light;
        c.last_endpoint = Some("tcp://h:1".into());
        c.add_custom(Endpoint::new("lab", "tcp://h:1", Source::Custom));
        c.add_custom(Endpoint::new("dup", "tcp://h:1", Source::Custom));
        save_to(&p, &c).unwrap();
        let back = load_from(&p);
        assert_eq!(back.settings.theme, ThemeChoice::Light);
        assert_eq!(back.custom_endpoints.len(), 1);
        assert_eq!(back.custom_endpoints[0].label, "lab");
        assert_eq!(back.last_endpoint.as_deref(), Some("tcp://h:1"));
    }

    #[test]
    fn missing_or_broken_files_give_defaults() {
        assert!(load_from(&tmp("missing")).custom_endpoints.is_empty());
        let p = tmp("broken");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "{ nope").unwrap();
        assert_eq!(load_from(&p).settings.refresh_secs, 2.0);
    }

    #[test]
    fn unknown_and_missing_fields_are_tolerated() {
        let p = tmp("partial");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, r#"{"settings":{"theme":"light"},"future":1}"#).unwrap();
        let c = load_from(&p);
        assert_eq!(c.settings.theme, ThemeChoice::Light);
        assert_eq!(c.settings.log_max_lines, 20_000);
    }

    #[test]
    fn remove_custom() {
        let mut c = Config::default();
        c.add_custom(Endpoint::new("a", "tcp://a:1", Source::Custom));
        c.add_custom(Endpoint::new("b", "tcp://b:1", Source::Custom));
        c.remove_custom("tcp://a:1");
        assert_eq!(c.custom_endpoints.len(), 1);
    }
}
