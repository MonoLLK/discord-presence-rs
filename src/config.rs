use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::SystemTime;

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub poll_interval_seconds: u64,
    #[serde(default = "default_true")]
    pub multi_presence: bool,
    pub poe2_client_log: String,
    pub poe2_processes: Vec<String>,
    pub antigravity_processes: Vec<String>,
    pub priority: Vec<String>,
    pub fallback_client_id: String,
    pub apps: HashMap<String, AppConfig>,
    #[serde(default)]
    pub custom_apps: Vec<CustomAppConfig>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    pub enabled: bool,
    pub client_id: String,
    pub large_image_key: String,
    pub large_image_text: String,
    #[serde(default)]
    pub state_images: HashMap<String, String>,
    #[serde(default)]
    pub activity_type: u8,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CustomAppConfig {
    pub id: String,
    pub enabled: bool,
    pub client_id: String,
    pub processes: Vec<String>,
    pub details: String,
    pub state: String,
    pub large_image_key: String,
    pub large_image_text: String,
    #[serde(default)]
    pub activity_type: u8,
}

fn default_true() -> bool {
    true
}

pub fn load_raw(path: &Path) -> Option<Config> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub struct ConfigWatcher {
    last_mtime: Option<SystemTime>,
    pub current: Config,
}

impl ConfigWatcher {
    pub fn init(path: &Path) -> Option<Self> {
        let mtime = fs::metadata(path).ok().and_then(|m| m.modified().ok());
        let raw = fs::read_to_string(path).ok()?;
        let cfg: Config = serde_json::from_str(&raw).ok()?;
        Some(Self {
            last_mtime: mtime,
            current: cfg,
        })
    }

    pub fn reload_if_changed(&mut self, path: &Path) -> bool {
        let mtime = fs::metadata(path).ok().and_then(|m| m.modified().ok());
        if mtime.is_none() || mtime == self.last_mtime {
            return false;
        }
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(cfg) = serde_json::from_str::<Config>(&raw) {
                self.current = cfg;
                self.last_mtime = mtime;
                return true;
            }
        }
        false
    }

    pub fn save(&mut self, path: &Path) {
        if let Ok(json) = serde_json::to_string_pretty(&self.current) {
            let _ = fs::write(path, json);
            self.last_mtime = fs::metadata(path).ok().and_then(|m| m.modified().ok());
        }
    }
}
