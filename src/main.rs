#![windows_subsystem = "windows"]

mod config;
mod ipc;
mod providers;
mod tray;
mod ui;
mod win32;

use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use config::ConfigWatcher;
use ipc::{ActivityPayload, DiscordIpc};
use providers::Context;
use win32::SingleInstanceGuard;

const MAX_LOG_BYTES: u64 = 64 * 1024;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn app_dir() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn log_msg(path: &Path, msg: &str) {
    // Auto-cap log file size so it NEVER bloats on SSD
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > MAX_LOG_BYTES {
            let _ = fs::write(path, "");
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{}] {}", now_secs(), msg);
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let ui_mode = args.iter().any(|a| a == "--ui");
    let dry_run = args.iter().any(|a| a == "--dry-run");
    let once = args.iter().any(|a| a == "--once");

    let base_dir = app_dir();
    let log_path = base_dir.join("presence.log");
    let mut cfg_path = base_dir.join("config.json");
    if !cfg_path.exists() {
        cfg_path = PathBuf::from("config.json");
    }

    if ui_mode {
        // Prevent duplicate UI windows even if `--ui` is launched twice directly
        let title: Vec<u16> = "Nu Presence\0".encode_utf16().collect();
        unsafe {
            let existing =
                windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(std::ptr::null(), title.as_ptr());
            if !existing.is_null() {
                if windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(existing) != 0 {
                    windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                        existing,
                        windows_sys::Win32::UI::WindowsAndMessaging::SW_RESTORE,
                    );
                } else {
                    windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                        existing,
                        windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOW,
                    );
                }
                windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(existing);
                return;
            }
        }
        ui::run_window(base_dir, cfg_path, log_path);
        return;
    }

    // Prevent accidental duplicate daemon instances fighting over Discord IPC & port 17420
    let _instance_guard = if !dry_run && !once {
        match SingleInstanceGuard::acquire() {
            Some(g) => Some(g),
            None => return,
        }
    } else {
        None
    };

    let Some(mut cfg_watcher) = ConfigWatcher::init(&cfg_path) else {
        log_msg(&log_path, &format!("ERROR: failed to read {:?}", cfg_path));
        std::process::exit(1);
    };

    let mut ipc = DiscordIpc::new();
    let mut last_id = String::new();
    let mut last_sig = String::new();
    let mut last_logged_group = String::new();
    let mut last_start_ts: u64 = 0;
    let mut activity_start = now_secs();
    let mut tick: u64 = 0;

    log_msg(&log_path, "discord-presence-rs hub started (optimized)");
    tray::start_tray(base_dir.clone(), cfg_path.clone(), log_path.clone());
    win32::start_keyboard_watcher();
    providers::youtube::start_listener();

    loop {
        if tray::should_quit() {
            ipc.clear_activity();
            break;
        }

        if let Some(toggle_id) = tray::take_pending_toggle() {
            let mut changed = false;
            if let Some(app) = cfg_watcher.current.apps.get_mut(&toggle_id) {
                app.enabled = !app.enabled;
                changed = true;
            } else if let Some(custom) = cfg_watcher
                .current
                .custom_apps
                .iter_mut()
                .find(|c| c.id == toggle_id)
            {
                custom.enabled = !custom.enabled;
                changed = true;
            }
            if changed {
                cfg_watcher.save(&cfg_path);
                log_msg(&log_path, &format!("tray toggled: {toggle_id}"));
                last_sig.clear();
            }
        }

        if cfg_watcher.reload_if_changed(&cfg_path) {
            log_msg(&log_path, "config.json reloaded");
            last_sig.clear();
        }
        let cfg = &cfg_watcher.current;
        let poll = Duration::from_secs(cfg.poll_interval_seconds.max(2));

        let paused_all = tray::is_paused_all();
        let detected = if paused_all {
            None
        } else {
            let windows = win32::visible_windows();
            let ctx = Context {
                cfg,
                windows: &windows,
                idle_secs: win32::idle_seconds(),
                fg_pid: win32::foreground_pid(),
                tick,
            };
            tick = tick.wrapping_add(1);
            providers::detect_best(&ctx)
        };

        // Push live status & toggle flags to system tray menu
        tray::update_state(tray::TrayState {
            active_label: detected.as_ref().map(|a| a.id.clone()).unwrap_or_default(),
            poe2_on: cfg.apps.get("poe2").is_some_and(|a| a.enabled),
            yt_on: cfg.apps.get("youtube").is_some_and(|a| a.enabled),
            ag_on: cfg.apps.get("antigravity").is_some_and(|a| a.enabled),
            csp_on: cfg
                .custom_apps
                .iter()
                .find(|c| c.id == "clipstudiopaint")
                .is_some_and(|c| c.enabled),
            paused_all,
        });

        if dry_run {
            match &detected {
                Some(a) => log_msg(
                    &log_path,
                    &format!("DRY-RUN: {} | '{}' | '{}'", a.id, a.details, a.state),
                ),
                None => log_msg(&log_path, "DRY-RUN: IDLE"),
            }
            if once {
                break;
            }
            thread::sleep(poll);
            continue;
        }

        let Some(act) = detected else {
            if !last_sig.is_empty() {
                ipc.clear_activity();
                last_sig.clear();
                last_id.clear();
                last_logged_group.clear();
            }
            if once {
                break;
            }
            thread::sleep(poll);
            continue;
        };

        if act.id != last_id {
            activity_start = now_secs();
            last_id = act.id.clone();
            last_sig.clear();
        }

        if !ipc.is_connected_to(&act.client_id) {
            if !ipc.connect(&act.client_id) {
                if once {
                    break;
                }
                thread::sleep(poll.max(Duration::from_secs(5)));
                continue;
            }
            last_sig.clear();
        }

        let effective_start = act.start_ts.unwrap_or(activity_start);
        // Detect YouTube timeline scrub/seek (drift > 3s) so Discord progress bar stays accurate!
        let seeked = act.end_ts.is_some() && effective_start.abs_diff(last_start_ts) > 3;

        let sig = format!(
            "{}|{}|{}|{}|{}",
            act.id,
            act.details,
            act.state,
            act.large_image_key,
            act.end_ts.is_some()
        );

        if sig != last_sig || seeked {
            let ok = ipc.set_activity(ActivityPayload {
                activity_type: act.activity_type,
                status_display_type: act.status_display_type,
                details: &act.details,
                state: &act.state,
                large_image_key: &act.large_image_key,
                large_image_text: &act.large_image_text,
                small_image_key: act.small_image_key.as_deref(),
                small_image_text: act.small_image_text.as_deref(),
                start_ts: effective_start,
                end_ts: act.end_ts,
            });
            if ok {
                // Only write to disk log when provider/title/image actually transitions (keeps log tiny!)
                let log_group = format!("{}|{}|{}", act.id, act.details, act.large_image_key);
                if log_group != last_logged_group {
                    log_msg(&log_path, &format!("ACTIVE -> {}: {} ({})", act.id, act.details, act.state));
                    last_logged_group = log_group;
                }
                last_sig = sig;
                last_start_ts = effective_start;
            }
        }

        if once {
            break;
        }
        thread::sleep(poll);
    }
}
