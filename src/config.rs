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
    #[serde(default = "default_yt_style")]
    pub youtube_bar_style: String,
    #[serde(default = "default_yt_cover")]
    pub youtube_cover_mode: String,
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

fn default_yt_style() -> String {
    "bar".to_string()
}

fn default_yt_cover() -> String {
    "animated".to_string()
}

impl Default for Config {
    fn default() -> Self {
        let mut apps = HashMap::new();
        apps.insert(
            "poe2".to_string(),
            AppConfig {
                enabled: false,
                client_id: "1585499544743976972".to_string(),
                large_image_key: "poe2".to_string(),
                large_image_text: "Path of Exile 2".to_string(),
                state_images: HashMap::new(),
                activity_type: 0,
            },
        );
        apps.insert(
            "youtube".to_string(),
            AppConfig {
                enabled: true,
                client_id: "1587519411445571769".to_string(),
                large_image_key: "youtube".to_string(),
                large_image_text: "YouTube".to_string(),
                state_images: HashMap::new(),
                activity_type: 2,
            },
        );
        let mut ag_images = HashMap::new();
        ag_images.insert(
            "thinking".to_string(),
            "https://pomf2.lain.la/f/bfx6inbw.gif".to_string(),
        );
        ag_images.insert(
            "typing".to_string(),
            "https://pomf2.lain.la/f/tcq5j0aj.gif".to_string(),
        );
        ag_images.insert(
            "idle".to_string(),
            "https://pomf2.lain.la/f/zz93o1h6.gif".to_string(),
        );
        ag_images.insert(
            "sleeping".to_string(),
            "https://pomf2.lain.la/f/8vpfkig4.gif".to_string(),
        );
        apps.insert(
            "antigravity".to_string(),
            AppConfig {
                enabled: true,
                client_id: "1581123142670090285".to_string(),
                large_image_key: "antigravity".to_string(),
                large_image_text: "Antigravity IDE".to_string(),
                state_images: ag_images,
                activity_type: 0,
            },
        );

        let custom_apps = vec![CustomAppConfig {
            id: "clipstudiopaint".to_string(),
            enabled: true,
            client_id: "1588127491502121054".to_string(),
            processes: vec!["CLIPStudioPaint".to_string()],
            details: "Drawing artwork".to_string(),
            state: "Clip Studio Paint".to_string(),
            large_image_key: "csp".to_string(),
            large_image_text: "Clip Studio Paint".to_string(),
            activity_type: 0,
        }];

        Self {
            poll_interval_seconds: 4,
            multi_presence: true,
            youtube_bar_style: default_yt_style(),
            youtube_cover_mode: default_yt_cover(),
            poe2_client_log:
                r"C:\Program Files (x86)\Steam\steamapps\common\Path of Exile 2\logs\Client.txt"
                    .to_string(),
            poe2_processes: vec![
                "PathOfExileSteam".to_string(),
                "PathOfExile_x64Steam".to_string(),
                "PathOfExile2".to_string(),
                "PathOfExile".to_string(),
            ],
            antigravity_processes: vec!["Antigravity".to_string()],
            priority: vec![
                "youtube".to_string(),
                "antigravity".to_string(),
                "clipstudiopaint".to_string(),
                "poe2".to_string(),
                "roblox".to_string(),
            ],
            fallback_client_id: String::new(),
            apps,
            custom_apps,
        }
    }
}

pub fn load_raw(path: &Path) -> Option<Config> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Loads `config.json`, or creates one from built-in plug-and-play defaults on first launch.
pub fn ensure_config(path: &Path) -> Config {
    if let Some(cfg) = load_raw(path) {
        return cfg;
    }
    let cfg = Config::default();
    if let Ok(json) = serde_json::to_string_pretty(&cfg) {
        let _ = fs::write(path, json);
    }
    cfg
}

pub struct ConfigWatcher {
    last_mtime: Option<SystemTime>,
    pub current: Config,
}

impl ConfigWatcher {
    pub fn init(path: &Path) -> Option<Self> {
        let cfg = ensure_config(path);
        let mtime = fs::metadata(path).ok().and_then(|m| m.modified().ok());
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
