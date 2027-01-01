use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    FindWindowW, GetCursorPos, GetMessageW, IsIconic, LoadIconW, LoadImageW, PostQuitMessage,
    RegisterClassW, SetForegroundWindow, ShowWindow, TrackPopupMenu, TranslateMessage,
    IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE, LR_LOADFROMFILE, MF_CHECKED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SW_RESTORE, SW_SHOW, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_RETURNCMD, WM_APP, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW,
};

const WM_TRAY: u32 = WM_APP + 42;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// Menu command IDs
const CMD_TOGGLE_POE2: u32 = 101;
const CMD_TOGGLE_YT: u32 = 102;
const CMD_TOGGLE_AG: u32 = 103;
const CMD_TOGGLE_CSP: u32 = 104;
const CMD_PAUSE_ALL: u32 = 200;
const CMD_OPEN_UI: u32 = 300;
const CMD_OPEN_CONFIG: u32 = 301;
const CMD_OPEN_FOLDER: u32 = 302;
const CMD_OPEN_LOG: u32 = 303;
const CMD_QUIT: u32 = 999;

#[derive(Default, Clone)]
pub struct TrayState {
    pub active_label: String,
    pub poe2_on: bool,
    pub yt_on: bool,
    pub ag_on: bool,
    pub csp_on: bool,
    pub paused_all: bool,
}

#[derive(Default)]
struct TrayPaths {
    base_dir: PathBuf,
    cfg_path: PathBuf,
    log_path: PathBuf,
}

static STATE: OnceLock<Mutex<TrayState>> = OnceLock::new();
static PATHS: OnceLock<TrayPaths> = OnceLock::new();
static PENDING_TOGGLE: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static PAUSED_ALL: AtomicBool = AtomicBool::new(false);
static SHOULD_QUIT: AtomicBool = AtomicBool::new(false);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn state_cell() -> &'static Mutex<TrayState> {
    STATE.get_or_init(|| Mutex::new(TrayState::default()))
}

fn pending_cell() -> &'static Mutex<Option<String>> {
    PENDING_TOGGLE.get_or_init(|| Mutex::new(None))
}

pub fn update_state(s: TrayState) {
    if let Ok(mut g) = state_cell().lock() {
        *g = s;
    }
}

pub fn take_pending_toggle() -> Option<String> {
    pending_cell().lock().ok()?.take()
}

pub fn is_paused_all() -> bool {
    PAUSED_ALL.load(Ordering::Relaxed)
}

pub fn should_quit() -> bool {
    SHOULD_QUIT.load(Ordering::Relaxed)
}

/// If the Nu Presence window already exists (open or minimized), bring it to the front!
/// Otherwise spawn a new `--ui` window. Zero duplicate windows ever.
pub fn open_or_focus_ui() {
    unsafe {
        let title = wide("Nu Presence");
        // FindWindowW only matches top-level windows; ensure it's not our hidden tray message window
        // by checking the window class name used by winit/eframe (not "DiscordPresenceRSTray").
        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
        if !hwnd.is_null() {
            let mut cls = [0u16; 64];
            let n = windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW(
                hwnd,
                cls.as_mut_ptr(),
                cls.len() as i32,
            );
            let cls_name = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
            if cls_name != "DiscordPresenceRSTray" {
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                } else {
                    ShowWindow(hwnd, SW_SHOW);
                }
                SetForegroundWindow(hwnd);
                return;
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).arg("--ui").spawn();
    }
}

fn open_path(target: &PathBuf) {
    if let Some(s) = target.to_str() {
        let _ = Command::new("cmd")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["/C", "start", "", s])
            .spawn();
    }
}

unsafe fn show_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }

    let st = state_cell().lock().map(|g| g.clone()).unwrap_or_default();

    // Header: current live status
    let header = if st.paused_all {
        "● Status: Paused".to_string()
    } else if st.active_label.is_empty() {
        "● Status: Idle".to_string()
    } else {
        format!("● Active: {}", st.active_label)
    };
    AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, wide(&header).as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

    // App toggles (checkmarks!)
    let flag = |on: bool| MF_STRING | if on { MF_CHECKED } else { MF_UNCHECKED };
    AppendMenuW(menu, flag(st.poe2_on), CMD_TOGGLE_POE2 as usize, wide("Path of Exile 2").as_ptr());
    AppendMenuW(menu, flag(st.yt_on), CMD_TOGGLE_YT as usize, wide("YouTube").as_ptr());
    AppendMenuW(menu, flag(st.ag_on), CMD_TOGGLE_AG as usize, wide("Antigravity").as_ptr());
    AppendMenuW(menu, flag(st.csp_on), CMD_TOGGLE_CSP as usize, wide("Clip Studio Paint").as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

    // Pause all toggle
    AppendMenuW(menu, flag(st.paused_all), CMD_PAUSE_ALL as usize, wide("Pause All Presence").as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

    // Quick settings / files
    AppendMenuW(menu, MF_STRING, CMD_OPEN_UI as usize, wide("Open Nu Presence").as_ptr());
    AppendMenuW(menu, MF_STRING, CMD_OPEN_CONFIG as usize, wide("Edit config.json").as_ptr());
    AppendMenuW(menu, MF_STRING, CMD_OPEN_FOLDER as usize, wide("Open Project Folder").as_ptr());
    AppendMenuW(menu, MF_STRING, CMD_OPEN_LOG as usize, wide("View Log (presence.log)").as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

    AppendMenuW(menu, MF_STRING, CMD_QUIT as usize, wide("Quit").as_ptr());

    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        std::ptr::null(),
    ) as u32;
    DestroyMenu(menu);

    match cmd {
        CMD_TOGGLE_POE2 => {
            if let Ok(mut p) = pending_cell().lock() {
                *p = Some("poe2".to_string());
            }
        }
        CMD_TOGGLE_YT => {
            if let Ok(mut p) = pending_cell().lock() {
                *p = Some("youtube".to_string());
            }
        }
        CMD_TOGGLE_AG => {
            if let Ok(mut p) = pending_cell().lock() {
                *p = Some("antigravity".to_string());
            }
        }
        CMD_TOGGLE_CSP => {
            if let Ok(mut p) = pending_cell().lock() {
                *p = Some("clipstudiopaint".to_string());
            }
        }
        CMD_PAUSE_ALL => {
            let cur = PAUSED_ALL.load(Ordering::Relaxed);
            PAUSED_ALL.store(!cur, Ordering::Relaxed);
        }
        CMD_OPEN_UI => {
            open_or_focus_ui();
        }
        CMD_OPEN_CONFIG => {
            if let Some(paths) = PATHS.get() {
                open_path(&paths.cfg_path);
            }
        }
        CMD_OPEN_FOLDER => {
            if let Some(paths) = PATHS.get() {
                open_path(&paths.base_dir);
            }
        }
        CMD_OPEN_LOG => {
            if let Some(paths) = PATHS.get() {
                open_path(&paths.log_path);
            }
        }
        CMD_QUIT => {
            SHOULD_QUIT.store(true, Ordering::Relaxed);
            PostQuitMessage(0);
        }
        _ => {}
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            let event = (lparam & 0xFFFF) as u32;
            if event == WM_LBUTTONUP {
                // Left-click tray icon -> immediately open or focus Nu Presence window!
                open_or_focus_ui();
            } else if event == WM_RBUTTONUP {
                // Right-click tray icon -> quick settings context menu
                show_menu(hwnd);
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn start_tray(base_dir: PathBuf, cfg_path: PathBuf, log_path: PathBuf) {
    let _ = PATHS.set(TrayPaths {
        base_dir,
        cfg_path,
        log_path,
    });

    thread::spawn(|| unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        // Load our embedded cute white mouse icon (resource ID 1), with file fallback then default
        let mut hicon = LoadImageW(
            hinstance,
            1usize as *const u16,
            IMAGE_ICON,
            32,
            32,
            0,
        );
        if hicon.is_null() {
            if let Some(paths) = PATHS.get() {
                let ico_path = paths.base_dir.join("nu_presence.ico");
                if let Some(s) = ico_path.to_str() {
                    hicon = LoadImageW(
                        std::ptr::null_mut(),
                        wide(s).as_ptr(),
                        IMAGE_ICON,
                        32,
                        32,
                        LR_LOADFROMFILE | LR_DEFAULTSIZE,
                    );
                }
            }
        }
        if hicon.is_null() {
            hicon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        }

        let cls_name = wide("DiscordPresenceRSTray");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: hicon,
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            0,
            cls_name.as_ptr(),
            wide("Nu Presence Tray").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }

        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = hicon;
        let tip = wide("Nu Presence");
        let copy_len = tip.len().min(nid.szTip.len());
        nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);
        Shell_NotifyIconW(NIM_ADD, &nid);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        Shell_NotifyIconW(NIM_DELETE, &nid);
    });
}
