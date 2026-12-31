pub mod antigravity;
pub mod custom;
pub mod poe2;
pub mod youtube;

use crate::config::Config;
use crate::win32::WinInfo;

#[derive(Debug, Clone)]
pub struct DetectedActivity {
    pub id: String,
    pub client_id: String,
    pub activity_type: u8,
    pub status_display_type: Option<u8>,
    pub details: String,
    pub state: String,
    pub large_image_key: String,
    pub large_image_text: String,
    pub small_image_key: Option<String>,
    pub small_image_text: Option<String>,
    pub start_ts: Option<u64>,
    pub end_ts: Option<u64>,
}

pub struct Context<'a> {
    pub cfg: &'a Config,
    pub windows: &'a [WinInfo],
    pub idle_secs: u64,
    pub fg_pid: u32,
    pub tick: u64,
}

impl<'a> Context<'a> {
    pub fn resolve_client_id(&self, specific: &str) -> String {
        let s = specific.trim();
        if !s.is_empty() {
            s.to_string()
        } else {
            self.cfg.fallback_client_id.trim().to_string()
        }
    }
}

pub fn detect_all(ctx: &Context<'_>) -> Vec<DetectedActivity> {
    let mut results = Vec::new();
    let mut seen = std::collections::HashSet::new();

    // 1. Check built-in AND customApps listed in configured priority order
    for key in &ctx.cfg.priority {
        let act = match key.as_str() {
            "poe2" => poe2::detect(ctx),
            "youtube" => youtube::detect(ctx),
            "antigravity" => antigravity::detect(ctx),
            other => custom::detect_by_id(ctx, other),
        };
        if let Some(a) = act {
            if !a.client_id.is_empty() && seen.insert(a.id.clone()) {
                results.push(a);
            }
        }
    }

    // 2. Check any remaining customApps not explicitly listed in priority
    for app in &ctx.cfg.custom_apps {
        if seen.contains(&app.id) {
            continue;
        }
        if let Some(a) = custom::detect_by_id(ctx, &app.id) {
            if !a.client_id.is_empty() && seen.insert(a.id.clone()) {
                results.push(a);
            }
        }
    }

    results
}

#[allow(dead_code)]
pub fn detect_best(ctx: &Context<'_>) -> Option<DetectedActivity> {
    detect_all(ctx).into_iter().next()
}
