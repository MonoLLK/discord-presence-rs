use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible,
};

static LAST_KEY_MS: AtomicU64 = AtomicU64::new(0);
static TARGET_PID: AtomicU32 = AtomicU32::new(0);

/// Ensures only ONE instance of discord-presence.exe can ever run at a time.
pub struct SingleInstanceGuard(HANDLE);

impl SingleInstanceGuard {
    pub fn is_already_running() -> bool {
        let name: Vec<u16> = "Local\\DiscordPresenceRS_SingleInstance\0"
            .encode_utf16()
            .collect();
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            if h.is_null() {
                return false;
            }
            let exists = GetLastError() == ERROR_ALREADY_EXISTS;
            CloseHandle(h);
            exists
        }
    }

    pub fn acquire() -> Option<Self> {
        let name: Vec<u16> = "Local\\DiscordPresenceRS_SingleInstance\0"
            .encode_utf16()
            .collect();
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
            if h.is_null() {
                return None;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(h);
                return None;
            }
            Some(Self(h))
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

#[derive(Debug, Clone)]
pub struct WinInfo {
    pub pid: u32,
    pub process_name: String,
    pub title: String,
}

struct RawWin {
    pid: u32,
    title: String,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Update which PID the keyboard watcher should care about (e.g. Antigravity).
/// When user is NOT focused on this PID, zero GetAsyncKeyState calls happen!
pub fn set_typing_watch_pid(pid: u32) {
    TARGET_PID.store(pid, Ordering::Relaxed);
}

/// Ultra-light keyboard-activity watcher:
/// - Sleeps 120ms and makes 0 key syscalls whenever target window is not focused!
/// - Never logs or inspects which key was pressed; only stores a timestamp.
pub fn start_keyboard_watcher() {
    thread::spawn(|| loop {
        let target = TARGET_PID.load(Ordering::Relaxed);
        if target != 0 && foreground_pid() == target {
            let mut pressed = false;
            unsafe {
                for vk in [0x08i32, 0x0D, 0x20] {
                    if (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 {
                        pressed = true;
                        break;
                    }
                }
                if !pressed {
                    for vk in 0x30i32..=0x5A {
                        if (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 {
                            pressed = true;
                            break;
                        }
                    }
                }
                if !pressed {
                    for vk in 0xBAi32..=0xDE {
                        if (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 {
                            pressed = true;
                            break;
                        }
                    }
                }
            }
            if pressed {
                LAST_KEY_MS.store(now_ms(), Ordering::Relaxed);
            }
            thread::sleep(Duration::from_millis(120));
        } else {
            // Not focused on Antigravity -> sleep longer, 0% CPU!
            thread::sleep(Duration::from_millis(400));
        }
    });
}

pub fn seconds_since_last_keypress() -> u64 {
    let last = LAST_KEY_MS.load(Ordering::Relaxed);
    if last == 0 {
        return u64::MAX;
    }
    now_ms().saturating_sub(last) / 1000
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return 1;
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), (len + 1) as i32);
    if copied <= 0 {
        return 1;
    }
    let title = OsString::from_wide(&buf[..copied as usize])
        .to_string_lossy()
        .into_owned();
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    let list = &mut *(lparam as *mut Vec<RawWin>);
    list.push(RawWin { pid, title });
    1
}

fn process_name(pid: u32, cache: &mut HashMap<u32, String>) -> Option<String> {
    if let Some(name) = cache.get(&pid) {
        return Some(name.clone());
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 512];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 || size == 0 {
            return None;
        }
        let full_path = OsString::from_wide(&buf[..size as usize])
            .to_string_lossy()
            .into_owned();
        let stem = Path::new(&full_path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or(full_path);
        cache.insert(pid, stem.clone());
        Some(stem)
    }
}

pub fn visible_windows() -> Vec<WinInfo> {
    let mut raw: Vec<RawWin> = Vec::with_capacity(32);
    unsafe {
        EnumWindows(Some(enum_windows_proc), &mut raw as *mut _ as LPARAM);
    }
    let mut cache = HashMap::with_capacity(24);
    raw.into_iter()
        .filter_map(|w| {
            let p = process_name(w.pid, &mut cache)?;
            Some(WinInfo {
                pid: w.pid,
                process_name: p,
                title: w.title,
            })
        })
        .collect()
}

pub fn idle_seconds() -> u64 {
    unsafe {
        let mut lii = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&mut lii) == 0 {
            return 0;
        }
        let now = GetTickCount();
        (now.wrapping_sub(lii.dwTime) / 1000) as u64
    }
}

pub fn foreground_pid() -> u32 {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return 0;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        pid
    }
}

pub fn matches_any_ci(name: &str, list: &[String]) -> bool {
    list.iter().any(|item| item.eq_ignore_ascii_case(name))
}
