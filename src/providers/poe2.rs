use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::OpenOptionsExt;

use crate::providers::{Context, DetectedActivity};
use crate::win32::matches_any_ci;

fn read_zone(log_path: &str) -> Option<String> {
    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(log_path)
        .ok()?;
    let len = file.metadata().ok()?.len();
    let read_len = len.min(32 * 1024);
    file.seek(SeekFrom::End(-(read_len as i64))).ok()?;
    let mut buf = vec![0u8; read_len as usize];
    file.read_exact(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let marker = "You have entered ";
    for line in text.lines().rev() {
        if let Some(pos) = line.find(marker) {
            let zone = line[pos + marker.len()..].trim().trim_end_matches('.');
            if !zone.is_empty() {
                return Some(zone.chars().take(100).collect());
            }
        }
    }
    None
}

pub fn detect(ctx: &Context<'_>) -> Option<DetectedActivity> {
    let app_cfg = ctx.cfg.apps.get("poe2")?;
    if !app_cfg.enabled {
        return None;
    }

    let running = ctx
        .windows
        .iter()
        .any(|w| matches_any_ci(&w.process_name, &ctx.cfg.poe2_processes));
    if !running {
        return None;
    }

    let details = match read_zone(&ctx.cfg.poe2_client_log) {
        Some(zone) => format!("Zone: {zone}"),
        None => "Exploring Wraeclast".to_string(),
    };

    Some(DetectedActivity {
        id: "poe2".to_string(),
        client_id: ctx.resolve_client_id(&app_cfg.client_id),
        activity_type: app_cfg.activity_type,
        status_display_type: None,
        details,
        state: "Path of Exile 2".to_string(),
        large_image_key: app_cfg.large_image_key.clone(),
        large_image_text: app_cfg.large_image_text.clone(),
        small_image_key: None,
        small_image_text: None,
        start_ts: None,
        end_ts: None,
    })
}
