#![windows_subsystem = "windows"]

mod config;
mod ipc;
mod providers;
mod smtc;
mod tray;
mod ui;
mod updater;
mod win32;

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveActivityItem {
    pub id: String,
    pub activity_type: u8,
    pub details: String,
    pub state: String,
    pub large_image: String,
    pub start_ts: u64,
    pub end_ts: Option<u64>,
}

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

fn ensure_daemon_running() {
    if win32::SingleInstanceGuard::is_already_running() {
        return;
    }
    if let Ok(exe) = env::current_exe() {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new(exe)
            .creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW)
            .spawn();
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
        // Always ensure the background presence daemon is running when UI opens
        ensure_daemon_running();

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

    // One IPC slot per active app: (ipc_client, last_sig, session_start_ts, last_start_ts, last_log_group)
    struct Slot {
        ipc: DiscordIpc,
        last_sig: String,
        session_start: u64,
        last_start_ts: u64,
        last_log_group: String,
        last_err_log: String,
    }
    let mut slots: HashMap<String, Slot> = HashMap::new();
    let mut tick: u64 = 0;
    let state_path = base_dir.join("active_state.json");
    let mut last_written_state = String::new();

    log_msg(&log_path, "Nu Presence hub started (multi-presence ready)");
    tray::start_tray(base_dir.clone(), cfg_path.clone(), log_path.clone());
    win32::start_keyboard_watcher();
    providers::youtube::start_listener();

    loop {
        if tray::should_quit() {
            for (_, mut s) in slots.drain() {
                s.ipc.clear_activity();
            }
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
                for s in slots.values_mut() {
                    s.last_sig.clear();
                }
            }
        }

        if cfg_watcher.reload_if_changed(&cfg_path) {
            log_msg(&log_path, "config.json reloaded");
            for s in slots.values_mut() {
                s.last_sig.clear();
            }
        }
        let cfg = &cfg_watcher.current;
        let poll = Duration::from_secs(cfg.poll_interval_seconds.max(4));

        let paused_all = tray::is_paused_all();
        let active_list = if paused_all {
            Vec::new()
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
            let mut all = providers::detect_all(&ctx);
            if !cfg.multi_presence && all.len() > 1 {
                all.truncate(1);
            }
            all
        };

        let active_label = if active_list.len() > 1 {
            format!("{} apps active", active_list.len())
        } else {
            active_list.first().map(|a| a.id.clone()).unwrap_or_default()
        };

        // Push live status & toggle flags to system tray menu
        tray::update_state(tray::TrayState {
            active_label,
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
            if active_list.is_empty() {
                log_msg(&log_path, "DRY-RUN: IDLE");
            } else {
                for a in &active_list {
                    log_msg(
                        &log_path,
                        &format!("DRY-RUN: {} | '{}' | '{}'", a.id, a.details, a.state),
                    );
                }
            }
            if once {
                break;
            }
            thread::sleep(poll);
            continue;
        }

        // Disconnect any app that is no longer active (or dropped out when multi_presence=false)
        let active_ids: HashSet<String> = active_list.iter().map(|a| a.id.clone()).collect();
        let to_remove: Vec<String> = slots
            .keys()
            .filter(|k| !active_ids.contains(*k))
            .cloned()
            .collect();
        for k in to_remove {
            if let Some(mut old) = slots.remove(&k) {
                old.ipc.clear_activity();
                old.ipc.disconnect();
            }
        }

        // Update each active app on its own dedicated Discord IPC pipe
        let mut live_items: Vec<LiveActivityItem> = Vec::with_capacity(active_list.len());
        for act in &active_list {
            let slot = slots.entry(act.id.clone()).or_insert_with(|| Slot {
                ipc: DiscordIpc::new(),
                last_sig: String::new(),
                session_start: now_secs(),
                last_start_ts: 0,
                last_log_group: String::new(),
                last_err_log: String::new(),
            });

            if !slot.ipc.is_connected_to(&act.client_id) {
                if !slot.ipc.connect(&act.client_id) {
                    if let Some(err) = slot.ipc.last_error.as_deref() {
                        if err != slot.last_err_log {
                            log_msg(&log_path, &format!("IPC ERR ({}): {}", act.id, err));
                            slot.last_err_log = err.to_string();
                        }
                    }
                    continue;
                }
                slot.last_err_log.clear();
                slot.last_sig.clear();
            }

            let effective_start = act.start_ts.unwrap_or(slot.session_start);
            live_items.push(LiveActivityItem {
                id: act.id.clone(),
                activity_type: act.activity_type,
                details: act.details.clone(),
                state: act.state.clone(),
                large_image: act.large_image_key.clone(),
                start_ts: effective_start,
                end_ts: act.end_ts,
            });
            let seeked = act.end_ts.is_some() && effective_start.abs_diff(slot.last_start_ts) > 5;
            let sig = format!(
                "{}|{}|{}|{}|{}",
                act.id,
                act.details,
                act.state,
                act.large_image_key,
                act.end_ts.is_some()
            );

            if sig != slot.last_sig || seeked {
                let ok = slot.ipc.set_activity(ActivityPayload {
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
                    let log_group = format!("{}|{}|{}", act.id, act.details, act.large_image_key);
                    if log_group != slot.last_log_group {
                        log_msg(
                            &log_path,
                            &format!("ACTIVE -> {}: {} ({})", act.id, act.details, act.state),
                        );
                        slot.last_log_group = log_group;
                    }
                    slot.last_sig = sig;
                    slot.last_start_ts = effective_start;
                }
            }
        }

        // Write live active state snapshot for the Home UI ONLY when something actually changes!
        if let Ok(state_json) = serde_json::to_string(&live_items) {
            if state_json != last_written_state {
                let _ = fs::write(&state_path, &state_json);
                last_written_state = state_json;
            }
        }

        if once {
            break;
        }
        thread::sleep(poll);
    }
}
