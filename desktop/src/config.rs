use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Ua,
}

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Language::En => "EN",
            Language::Ua => "UA",
        }
    }
}

pub const DEFAULT_DOD_MIN_PCT: u8 = 12;
pub const MAX_DOD_MIN_PCT: u8 = 99;

pub fn sanitize_dod_min(min_pct: u8) -> u8 {
    min_pct.min(MAX_DOD_MIN_PCT)
}

pub fn usable_soc_pct(raw_soc: f64, dod_min_pct: u8) -> f64 {
    let min = sanitize_dod_min(dod_min_pct) as f64;
    if min <= 0.0 {
        raw_soc.clamp(0.0, 100.0)
    } else {
        (((raw_soc - min) / (100.0 - min)) * 100.0).clamp(0.0, 100.0)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub ip: String,
    pub port: u16,
    pub poll_interval_secs: u64,
    pub timeout_ms: u64,
    pub poll_em_meter: bool,
    pub minimize_to_tray: bool,
    pub persist_history: bool,
    pub language: Language,
    pub dod_min_pct: u8,
    pub show_usable_soc: bool,
    pub bridge_enabled: bool,
    pub bridge_port: u16,
    pub bridge_token: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            ip: "192.168.1.100".to_string(),
            port: 30000,
            poll_interval_secs: 15,
            timeout_ms: 5000,
            poll_em_meter: false,
            minimize_to_tray: true,
            persist_history: true,
            language: Language::En,
            dod_min_pct: DEFAULT_DOD_MIN_PCT,
            show_usable_soc: false,
            bridge_enabled: false,
            bridge_port: 30080,
            bridge_token: String::new(),
        }
    }
}

pub fn app_data_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        let dir = PathBuf::from(appdata).join("marsua");
        let _ = fs::create_dir_all(&dir);
        return dir;
    }
    PathBuf::from(".")
}

pub fn config_path() -> PathBuf {
    app_data_dir().join("config.json")
}

pub fn history_cache_path() -> PathBuf {
    app_data_dir().join("history.jsonl")
}

impl AppConfig {
    pub fn load() -> Self {
        let path = config_path();
        if let Ok(content) = fs::read_to_string(&path)
            && let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&content)
        {
            cfg.dod_min_pct = sanitize_dod_min(cfg.dod_min_pct);
            return cfg;
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(&path, json).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_dod_min_clamps_to_valid_range() {
        assert_eq!(sanitize_dod_min(DEFAULT_DOD_MIN_PCT), 12);
        assert_eq!(sanitize_dod_min(0), 0);
        assert_eq!(sanitize_dod_min(99), 99);
        assert_eq!(sanitize_dod_min(100), 99);
        assert_eq!(sanitize_dod_min(255), 99);
    }

    #[test]
    fn usable_soc_scales_and_clamps_to_reserve() {
        assert!((usable_soc_pct(100.0, 12) - 100.0).abs() < 1e-6);
        assert!((usable_soc_pct(12.0, 12) - 0.0).abs() < 1e-6);
        assert!((usable_soc_pct(5.0, 12) - 0.0).abs() < 1e-6);
        assert!((usable_soc_pct(76.0, 12) - (64.0 / 88.0 * 100.0)).abs() < 1e-6);
        assert!((usable_soc_pct(76.0, 0) - 76.0).abs() < 1e-6);
    }
}
