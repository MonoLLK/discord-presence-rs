use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::providers::{Context, DetectedActivity};
use crate::win32::{matches_any_ci, seconds_since_last_keypress, set_typing_watch_pid};

#[derive(Default)]
struct BrainCache {
    hot_transcript: Option<PathBuf>,
    last_scan_secs: u64,
}

static BRAIN_CACHE: OnceLock<Mutex<BrainCache>> = OnceLock::new();

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn transcript_age_secs(path: &PathBuf) -> Option<u64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    SystemTime::now().duration_since(modified).ok().map(|d| d.as_secs())
}

/// Checks only the hot conversation's transcript.jsonl first (1 stat syscall);
/// rescans brain/ directory at most once every 30s to find newly opened chats!
fn is_ai_active() -> bool {
    let cell = BRAIN_CACHE.get_or_init(|| Mutex::new(BrainCache::default()));
    let Ok(mut cache) = cell.lock() else {
        return false;
    };

    if let Some(ref hot) = cache.hot_transcript {
        if let Some(age) = transcript_age_secs(hot) {
            if age <= 15 {
                return true;
            }
        }
    }

    let now = now_secs();
    if now.saturating_sub(cache.last_scan_secs) < 30 {
        return false;
    }
    cache.last_scan_secs = now;

    let Ok(profile) = env::var("USERPROFILE") else {
        return false;
    };
    let brain_dir = PathBuf::from(profile)
        .join(".gemini")
        .join("antigravity")
        .join("brain");
    let Ok(entries) = fs::read_dir(brain_dir) else {
        return false;
    };

    let mut freshest: Option<(u64, PathBuf)> = None;
    for entry in entries.flatten() {
        let tx = entry
            .path()
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        if let Some(age) = transcript_age_secs(&tx) {
            if freshest.as_ref().is_none_or(|(best, _)| age < *best) {
                freshest = Some((age, tx));
            }
        }
    }

    if let Some((age, path)) = freshest {
        cache.hot_transcript = Some(path);
        return age <= 15;
    }
    false
}

pub fn detect(ctx: &Context<'_>) -> Option<DetectedActivity> {
    let app_cfg = ctx.cfg.apps.get("antigravity")?;
    if !app_cfg.enabled {
        set_typing_watch_pid(0);
        return None;
    }

    let Some(win) = ctx.windows.iter().find(|w| {
        matches_any_ci(&w.process_name, &ctx.cfg.antigravity_processes)
            && w.title != "MSCTFIME UI"
            && w.title != "Default IME"
    }) else {
        set_typing_watch_pid(0);
        return None;
    };

    // Tell keyboard watcher to ONLY check keys while this Antigravity PID is focused
    set_typing_watch_pid(win.pid);

    let ai_busy = is_ai_active();
    let tick = ctx.tick as usize;
    let is_focused = ctx.fg_pid == win.pid;
    let key_idle = seconds_since_last_keypress();

    let (status_key, details, state) = if ai_busy {
        const FRAMES: &[&str] = &[
            "✦ Thinking",
            "✦ Thinking.",
            "✧ Thinking..",
            "✦ Thinking...",
        ];
        let st = if !is_focused || ctx.idle_secs >= 10 {
            "AI running in background"
        } else {
            "Antigravity AI is running"
        };
        ("thinking", FRAMES[tick % FRAMES.len()], st)
    } else if is_focused && key_idle < 6 {
        const TYPE_FRAMES: &[&str] = &[
            "✎ Typing",
            "✎ Typing.",
            "✎ Typing..",
            "✎ Typing...",
        ];
        ("typing", TYPE_FRAMES[tick % TYPE_FRAMES.len()], "Writing a prompt")
    } else {
        const SLEEP_FRAMES: &[&str] = &[
            "☾ Sleeping  z",
            "☾ Sleeping  zZ",
            "☾ Sleeping  zZz",
            "☾ Sleeping  zZz.",
            "☾ Sleeping  zZz..",
        ];
        let st = if is_focused {
            "Waiting for input"
        } else {
            "Resting in background"
        };
        ("sleeping", SLEEP_FRAMES[tick % SLEEP_FRAMES.len()], st)
    };

    let large_image = app_cfg
        .state_images
        .get(status_key)
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| app_cfg.large_image_key.clone());

    Some(DetectedActivity {
        id: "antigravity".to_string(),
        client_id: ctx.resolve_client_id(&app_cfg.client_id),
        activity_type: app_cfg.activity_type,
        status_display_type: None,
        details: details.to_string(),
        state: state.to_string(),
        large_image_key: large_image,
        large_image_text: format!("{} · {}", app_cfg.large_image_text, status_key),
        small_image_key: None,
        small_image_text: None,
        start_ts: None,
        end_ts: None,
    })
}
