use eframe::egui;
use image::codecs::gif::GifDecoder;
use image::AnimationDecoder;
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::config::{self, Config};
use crate::updater::{self, UpdateState, Updater};
use crate::LiveActivityItem;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_MEDIA_CACHE: usize = 6;

// Embedded assets (tiny, compiled straight into the exe — zero missing files!)
const FONT_MALI: &[u8] = include_bytes!("../assets/Mali-Medium.ttf");
const ICON_MOUSE_PNG: &[u8] = include_bytes!("../assets/nu_mouse_64.png");
const LOGO_YOUTUBE: &[u8] = include_bytes!("../assets/logo_youtube.png");
const LOGO_ANTIGRAVITY: &[u8] = include_bytes!("../assets/logo_antigravity.png");
const LOGO_CSP: &[u8] = include_bytes!("../assets/logo_csp.png");

// Vibrant Aurora Glass Palette
const ACCENT_CYAN: egui::Color32 = egui::Color32::from_rgb(56, 200, 255);
const ACCENT_PINK: egui::Color32 = egui::Color32::from_rgb(244, 114, 182);
const ACCENT_PURPLE: egui::Color32 = egui::Color32::from_rgb(168, 120, 255);
const BG_BASE: egui::Color32 = egui::Color32::from_rgb(17, 15, 34);
const GLASS_SIDEBAR: egui::Color32 = egui::Color32::from_rgba_premultiplied(22, 19, 44, 210);
const GLASS_CARD: egui::Color32 = egui::Color32::from_rgba_premultiplied(32, 28, 60, 178);
const GLASS_CARD_HOVER: egui::Color32 = egui::Color32::from_rgba_premultiplied(46, 40, 82, 202);
const GLASS_BORDER: egui::Color32 = egui::Color32::from_rgba_premultiplied(255, 255, 255, 38);

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: *mut std::ffi::c_void,
        dw_attribute: u32,
        pv_attribute: *const std::ffi::c_void,
        cb_attribute: u32,
    ) -> i32;
}

/// Applies native Windows 11 dark titlebar + rounded corners + subtle acrylic backdrop hint.
fn apply_win11_glass_frame() {
    let title: Vec<u16> = "Nu Presence\0".encode_utf16().collect();
    unsafe {
        let hwnd = windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(
            std::ptr::null(),
            title.as_ptr(),
        );
        if hwnd.is_null() {
            return;
        }
        let dark: u32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            20, // DWMWA_USE_IMMERSIVE_DARK_MODE
            &dark as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        let corner: u32 = 2; // DWMWCP_ROUND
        let _ = DwmSetWindowAttribute(
            hwnd,
            33, // DWMWA_WINDOW_CORNER_PREFERENCE
            &corner as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        // Subtle vibrant purple-indigo titlebar tint matching the aurora UI
        let caption_color: u32 = 0x0026_1215; // COLORREF BGR (#151226)
        let _ = DwmSetWindowAttribute(
            hwnd,
            35, // DWMWA_CAPTION_COLOR
            &caption_color as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Home,
    Settings,
    Updates,
}

struct DecodedFrame {
    image: egui::ColorImage,
    delay_ms: u64,
}

struct MediaFetchResult {
    url: String,
    frames: Vec<DecodedFrame>,
}

struct CachedMedia {
    textures: Vec<(egui::TextureHandle, u64)>, // (texture, delay_ms)
    frame_idx: usize,
    last_advance: Instant,
}

pub struct NuPresenceApp {
    tab: Tab,
    cfg: Config,
    cfg_path: PathBuf,
    base_dir: PathBuf,
    log_path: PathBuf,
    state_path: PathBuf,
    status_toast: String,
    toast_timer: f32,
    // Smooth drag-and-drop state
    dragging_idx: Option<usize>,
    drag_offset_y: f32,
    hover_slot: Option<usize>,
    // Updater
    updater: Updater,
    // Embedded crisp icon & logo textures
    mouse_tex: Option<egui::TextureHandle>,
    app_logos: HashMap<String, egui::TextureHandle>,
    // Live Home preview state + async media/GIF cache
    live_items: Vec<LiveActivityItem>,
    last_state_poll: Instant,
    media_cache: HashMap<String, CachedMedia>,
    media_inflight: HashSet<String>,
    media_tx: Sender<MediaFetchResult>,
    media_rx: Receiver<MediaFetchResult>,
    dwm_applied: bool,
}

impl NuPresenceApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        base_dir: PathBuf,
        cfg_path: PathBuf,
        log_path: PathBuf,
    ) -> Self {
        install_playful_fonts(&cc.egui_ctx);
        apply_aurora_glass_theme(&cc.egui_ctx);

        let mut cfg = config::ensure_config(&cfg_path);
        for key in ["poe2", "youtube", "antigravity"] {
            if cfg.apps.contains_key(key) && !cfg.priority.iter().any(|p| p == key) {
                cfg.priority.push(key.to_string());
            }
        }
        let custom_ids: Vec<String> = cfg.custom_apps.iter().map(|c| c.id.clone()).collect();
        for cid in custom_ids {
            if !cfg.priority.iter().any(|p| p == &cid) {
                cfg.priority.push(cid);
            }
        }
        if !cfg.priority.iter().any(|p| p == "roblox") {
            cfg.priority.push("roblox".to_string());
        }

        let mouse_tex = load_png_texture(&cc.egui_ctx, "nu_mouse", ICON_MOUSE_PNG);
        let mut app_logos = HashMap::new();
        for (id, bytes) in [
            ("youtube", LOGO_YOUTUBE),
            ("antigravity", LOGO_ANTIGRAVITY),
            ("clipstudiopaint", LOGO_CSP),
        ] {
            if let Some(tex) = load_png_texture(&cc.egui_ctx, &format!("logo_{id}"), bytes) {
                app_logos.insert(id.to_string(), tex);
            }
        }

        let state_path = base_dir.join("active_state.json");
        let live_items = read_live_items(&state_path);
        let (media_tx, media_rx) = mpsc::channel();

        Self {
            tab: Tab::Home,
            cfg,
            cfg_path,
            base_dir,
            log_path,
            state_path,
            status_toast: String::new(),
            toast_timer: 0.0,
            dragging_idx: None,
            drag_offset_y: 0.0,
            hover_slot: None,
            updater: Updater::new(),
            mouse_tex,
            app_logos,
            live_items,
            last_state_poll: Instant::now(),
            media_cache: HashMap::new(),
            media_inflight: HashSet::new(),
            media_tx,
            media_rx,
            dwm_applied: false,
        }
    }

    fn save_cfg(&mut self, msg: &str) {
        if let Ok(json) = serde_json::to_string_pretty(&self.cfg) {
            if std::fs::write(&self.cfg_path, json).is_ok() {
                self.status_toast = msg.to_string();
                self.toast_timer = 2.4;
            } else {
                self.status_toast = "Could not save settings".to_string();
                self.toast_timer = 3.0;
            }
        }
    }

    fn is_enabled(&self, id: &str) -> bool {
        if let Some(a) = self.cfg.apps.get(id) {
            a.enabled
        } else if let Some(c) = self.cfg.custom_apps.iter().find(|c| c.id == id) {
            c.enabled
        } else {
            false
        }
    }

    fn set_enabled(&mut self, id: &str, val: bool) {
        if let Some(a) = self.cfg.apps.get_mut(id) {
            a.enabled = val;
        } else if let Some(c) = self.cfg.custom_apps.iter_mut().find(|c| c.id == id) {
            c.enabled = val;
        }
    }

    fn get_activity_type(&self, id: &str) -> u8 {
        if let Some(a) = self.cfg.apps.get(id) {
            a.activity_type
        } else if let Some(c) = self.cfg.custom_apps.iter().find(|c| c.id == id) {
            c.activity_type
        } else {
            0
        }
    }

    fn set_activity_type(&mut self, id: &str, val: u8) {
        if let Some(a) = self.cfg.apps.get_mut(id) {
            a.activity_type = val;
        } else if let Some(c) = self.cfg.custom_apps.iter_mut().find(|c| c.id == id) {
            c.activity_type = val;
        }
    }

    fn poll_media_results(&mut self, ctx: &egui::Context) {
        while let Ok(res) = self.media_rx.try_recv() {
            self.media_inflight.remove(&res.url);
            if res.frames.is_empty() {
                continue;
            }
            if self.media_cache.len() >= MAX_MEDIA_CACHE {
                // Evict an entry not currently displayed to keep RAM tiny
                let active_urls: HashSet<&str> = self
                    .live_items
                    .iter()
                    .map(|i| i.large_image.as_str())
                    .collect();
                if let Some(evict) = self
                    .media_cache
                    .keys()
                    .find(|k| !active_urls.contains(k.as_str()))
                    .cloned()
                {
                    self.media_cache.remove(&evict);
                }
            }
            let mut textures = Vec::with_capacity(res.frames.len());
            for (idx, frame) in res.frames.into_iter().enumerate() {
                let tex = ctx.load_texture(
                    format!("media_{}_{}", res.url, idx),
                    frame.image,
                    egui::TextureOptions::LINEAR,
                );
                textures.push((tex, frame.delay_ms.max(40)));
            }
            self.media_cache.insert(
                res.url,
                CachedMedia {
                    textures,
                    frame_idx: 0,
                    last_advance: Instant::now(),
                },
            );
        }
    }

    fn request_media_if_needed(&mut self, url: &str) {
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return;
        }
        if self.media_cache.contains_key(url) || self.media_inflight.contains(url) {
            return;
        }
        self.media_inflight.insert(url.to_string());
        let tx = self.media_tx.clone();
        let u = url.to_string();
        thread::spawn(move || {
            let frames = fetch_and_decode_media(&u);
            let _ = tx.send(MediaFetchResult { url: u, frames });
        });
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn fmt_mmss(secs: u64) -> String {
    let m = secs / 60;
    let s = secs % 60;
    format!("{m}:{s:02}")
}

fn read_live_items(path: &PathBuf) -> Vec<LiveActivityItem> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn load_png_texture(
    ctx: &egui::Context,
    name: &str,
    bytes: &[u8],
) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture(name, color, egui::TextureOptions::LINEAR))
}

fn load_window_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(ICON_MOUSE_PNG).ok()?.to_rgba8();
    Some(egui::IconData {
        rgba: img.as_raw().to_vec(),
        width: img.width(),
        height: img.height(),
    })
}

/// Downloads a remote thumbnail (JPG/PNG) or animated GIF using built-in Windows `curl.exe`
/// and decodes it safely (bounded to max 40 frames & 128px to keep UI RAM tiny!).
fn fetch_and_decode_media(url: &str) -> Vec<DecodedFrame> {
    let Ok(out) = Command::new("curl.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-fsSL",
            "-m",
            "10",
            "-H",
            "User-Agent: NuPresence/1.0",
            url,
        ])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() || out.stdout.is_empty() || out.stdout.len() > 6 * 1024 * 1024 {
        return Vec::new();
    }
    let bytes = &out.stdout;

    // Animated GIF path
    if bytes.starts_with(b"GIF8") {
        if let Ok(decoder) = GifDecoder::new(Cursor::new(bytes)) {
            if let Ok(raw_frames) = decoder.into_frames().collect_frames() {
                let step = (raw_frames.len() / 36).max(1);
                let mut decoded = Vec::new();
                for f in raw_frames.into_iter().step_by(step).take(36) {
                    let (num, den) = f.delay().numer_denom_ms();
                    let delay_ms = if den == 0 {
                        60
                    } else {
                        ((num as u64) * (step as u64) / (den as u64)).clamp(40, 500)
                    };
                    let rgba = f.into_buffer();
                    let dyn_img = image::DynamicImage::ImageRgba8(rgba);
                    let thumb = dyn_img.thumbnail(144, 144).to_rgba8();
                    let size = [thumb.width() as usize, thumb.height() as usize];
                    decoded.push(DecodedFrame {
                        image: egui::ColorImage::from_rgba_unmultiplied(size, thumb.as_raw()),
                        delay_ms,
                    });
                }
                if !decoded.is_empty() {
                    return decoded;
                }
            }
        }
    }

    // Static PNG / JPEG path
    if let Ok(dyn_img) = image::load_from_memory(bytes) {
        let thumb = dyn_img.thumbnail(144, 144).to_rgba8();
        let size = [thumb.width() as usize, thumb.height() as usize];
        return vec![DecodedFrame {
            image: egui::ColorImage::from_rgba_unmultiplied(size, thumb.as_raw()),
            delay_ms: 1000,
        }];
    }

    Vec::new()
}

fn install_playful_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "mali".to_owned(),
        egui::FontData::from_static(FONT_MALI).into(),
    );

    let mut chain: Vec<String> = vec!["mali".to_owned()];

    // Dynamically load built-in Windows multilingual fallback fonts (0 bytes added to .exe!):
    // - Symbols (bar glyphs ▰▱◉◆♥⏸✦☾✎)
    // - Japanese (Yu Gothic Medium / MS Gothic)
    // - Korean (Malgun Gothic)
    // - Chinese (Microsoft YaHei)
    // - Cyrillic / Vietnamese / Latin Extended (Segoe UI)
    let fallbacks: &[(&str, &[&str])] = &[
        ("win_sym", &[r"C:\Windows\Fonts\seguisym.ttf"]),
        (
            "win_jp",
            &[
                r"C:\Windows\Fonts\YuGothM.ttc",
                r"C:\Windows\Fonts\YuGothR.ttc",
                r"C:\Windows\Fonts\msgothic.ttc",
            ],
        ),
        ("win_kr", &[r"C:\Windows\Fonts\malgun.ttf"]),
        ("win_cn", &[r"C:\Windows\Fonts\msyh.ttc"]),
        ("win_intl", &[r"C:\Windows\Fonts\segoeui.ttf"]),
    ];

    for (key, candidates) in fallbacks {
        for path in *candidates {
            if let Ok(bytes) = std::fs::read(path) {
                fonts
                    .font_data
                    .insert((*key).to_owned(), egui::FontData::from_owned(bytes).into());
                chain.push((*key).to_owned());
                break;
            }
        }
    }

    if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        for (idx, name) in chain.into_iter().enumerate() {
            fam.insert(idx, name);
        }
    }
    ctx.set_fonts(fonts);
}

fn apply_aurora_glass_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG_BASE;
    visuals.panel_fill = egui::Color32::TRANSPARENT;
    visuals.faint_bg_color = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 10);
    visuals.widgets.noninteractive.bg_fill = GLASS_CARD;
    visuals.widgets.noninteractive.fg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(240, 242, 255));
    visuals.widgets.inactive.bg_fill = egui::Color32::from_rgba_unmultiplied(46, 40, 84, 195);
    visuals.widgets.inactive.bg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 36));
    visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(10);
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgba_unmultiplied(68, 56, 120, 220);
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.2, ACCENT_CYAN);
    visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(10);
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(64, 156, 224);
    visuals.widgets.active.corner_radius = egui::CornerRadius::same(10);
    visuals.selection.bg_fill = egui::Color32::from_rgba_unmultiplied(56, 200, 255, 85);
    visuals.selection.stroke = egui::Stroke::new(1.2, ACCENT_CYAN);
    visuals.popup_shadow = egui::Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: egui::Color32::from_black_alpha(110),
    };
    ctx.set_visuals(visuals);
}

/// Paints a lush vibrant aurora mesh gradient with multi-layered soft-blur color halos.
fn paint_aurora_background(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect_filled(rect, 0.0, BG_BASE);

    // Soft multi-ring blurred glow orbs (zero texture overhead, buttery smooth on any GPU!)
    let blobs: &[((f32, f32), f32, (u8, u8, u8), u8)] = &[
        ((0.12, 0.14), 0.56, (56, 189, 248), 54),  // Vivid Sky Cyan (top-left)
        ((0.88, 0.16), 0.54, (244, 114, 182), 52), // Sakura Pink (top-right)
        ((0.52, 0.88), 0.62, (168, 85, 247), 48),  // Electric Lavender (bottom-center)
        ((0.86, 0.82), 0.42, (52, 211, 153), 38),  // Mint Aqua (bottom-right)
        ((0.20, 0.78), 0.40, (99, 102, 241), 40),  // Indigo Mist (bottom-left)
    ];

    let min_dim = rect.width().max(rect.height());
    for &((nx, ny), radius_f, (r, g, b), peak_alpha) in blobs {
        let center = egui::pos2(rect.left() + rect.width() * nx, rect.top() + rect.height() * ny);
        let max_r = min_dim * radius_f;
        // 7 concentric soft rings simulate Gaussian radial blur cleanly
        for step in (1..=7).rev() {
            let t = step as f32 / 7.0;
            let rad = max_r * t;
            let a = ((peak_alpha as f32) * (1.0 - t * 0.82) * 0.34).round() as u8;
            painter.circle_filled(center, rad, egui::Color32::from_rgba_unmultiplied(r, g, b, a));
        }
    }

    // Gentle translucent glass sheen across the whole canvas
    painter.rect_filled(
        rect,
        0.0,
        egui::Color32::from_rgba_unmultiplied(15, 13, 30, 82),
    );
}

fn glass_frame() -> egui::Frame {
    egui::Frame::default()
        .fill(GLASS_CARD)
        .corner_radius(egui::CornerRadius::same(14))
        .stroke(egui::Stroke::new(1.0, GLASS_BORDER))
        .inner_margin(15.0)
}

fn open_shell(target: &PathBuf) {
    if let Some(s) = target.to_str() {
        let _ = Command::new("cmd")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["/C", "start", "", s])
            .spawn();
    }
}

fn activity_type_label(t: u8) -> &'static str {
    match t {
        2 => "Listening",
        3 => "Watching",
        _ => "Playing",
    }
}

fn activity_verb(t: u8) -> &'static str {
    match t {
        2 => "Listening to",
        3 => "Watching",
        _ => "Playing",
    }
}

fn friendly_name(id: &str) -> &str {
    match id {
        "poe2" => "Path of Exile 2",
        "roblox" => "Roblox",
        "youtube" => "YouTube",
        "antigravity" => "Antigravity",
        "clipstudiopaint" => "Clip Studio Paint",
        other => other,
    }
}

fn app_accent(id: &str) -> egui::Color32 {
    match id {
        "poe2" => egui::Color32::from_rgb(250, 204, 21),
        "roblox" => egui::Color32::from_rgb(148, 163, 184),
        "youtube" => egui::Color32::from_rgb(255, 78, 114),
        "antigravity" => ACCENT_CYAN,
        "clipstudiopaint" => ACCENT_PURPLE,
        _ => ACCENT_PINK,
    }
}

impl eframe::App for NuPresenceApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        if !self.dwm_applied {
            apply_win11_glass_frame();
            self.dwm_applied = true;
        }

        // Paint full-window vibrant aurora blur gradient on the background layer
        let screen_rect = ctx.content_rect();
        let bg_painter = ctx.layer_painter(egui::LayerId::background());
        paint_aurora_background(&bg_painter, screen_rect);

        self.updater.poll();
        if self.updater.is_busy() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        if self.toast_timer > 0.0 {
            self.toast_timer = (self.toast_timer - ctx.input(|i| i.stable_dt)).max(0.0);
            if self.toast_timer == 0.0 {
                self.status_toast.clear();
            } else {
                ctx.request_repaint();
            }
        }

        // Only poll active_state.json and animate GIFs when user is viewing Home (zero wasted CPU/GPU!)
        if self.tab == Tab::Home {
            self.poll_media_results(&ctx);
            if self.last_state_poll.elapsed() >= Duration::from_millis(1500) {
                self.live_items = read_live_items(&self.state_path);
                self.last_state_poll = Instant::now();
            }
            let urls: Vec<String> = self
                .live_items
                .iter()
                .map(|i| i.large_image.clone())
                .collect();
            for u in urls {
                self.request_media_if_needed(&u);
            }

            // Advance any multi-frame GIF textures smoothly
            let mut min_delay_ms: Option<u64> = None;
            let now = Instant::now();
            for item in &self.live_items {
                if let Some(media) = self.media_cache.get_mut(&item.large_image) {
                    if media.textures.len() > 1 {
                        let cur_delay = media.textures[media.frame_idx].1;
                        if now.duration_since(media.last_advance).as_millis() as u64 >= cur_delay {
                            media.frame_idx = (media.frame_idx + 1) % media.textures.len();
                            media.last_advance = now;
                        }
                        let next_delay = media.textures[media.frame_idx].1;
                        min_delay_ms =
                            Some(min_delay_ms.map_or(next_delay, |m| m.min(next_delay)));
                    }
                }
            }
            if let Some(ms) = min_delay_ms {
                ctx.request_repaint_after(Duration::from_millis(ms.max(40)));
            } else if !self.live_items.is_empty() {
                ctx.request_repaint_after(Duration::from_millis(1000));
            } else {
                ctx.request_repaint_after(Duration::from_millis(1800));
            }
        }

        // Frosted Glass Left Sidebar
        egui::Panel::left("sidebar")
            .resizable(false)
            .exact_size(204.0)
            .frame(
                egui::Frame::default()
                    .fill(GLASS_SIDEBAR)
                    .stroke(egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 24),
                    ))
                    .inner_margin(16.0),
            )
            .show(ui, |ui| {
                ui.add_space(4.0);
                // Cute White Mouse Mascot + App Brand
                ui.horizontal(|ui| {
                    if let Some(tex) = &self.mouse_tex {
                        ui.add(
                            egui::Image::new(tex)
                                .fit_to_exact_size(egui::vec2(38.0, 38.0))
                                .corner_radius(egui::CornerRadius::same(10)),
                        );
                    }
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("Nu Presence")
                                .size(17.5)
                                .strong()
                                .color(egui::Color32::WHITE),
                        );
                        ui.label(
                            egui::RichText::new(format!("v{}  ·  Aurora", updater::CURRENT_VERSION))
                                .size(10.5)
                                .color(ACCENT_PINK),
                        );
                    });
                });
                ui.add_space(20.0);

                for (t, icon, label, col) in [
                    (Tab::Home, "✦", "Home", ACCENT_CYAN),
                    (Tab::Settings, "⚙", "Settings", ACCENT_PINK),
                    (Tab::Updates, "↑", "Updates", ACCENT_PURPLE),
                ] {
                    let active = self.tab == t;
                    let fill = if active {
                        egui::Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 46)
                    } else {
                        egui::Color32::TRANSPARENT
                    };
                    let stroke = if active {
                        egui::Stroke::new(
                            1.2,
                            egui::Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 150),
                        )
                    } else {
                        egui::Stroke::NONE
                    };
                    let text_col = if active {
                        egui::Color32::WHITE
                    } else {
                        egui::Color32::from_rgb(206, 210, 232)
                    };
                    let resp = ui.add(
                        egui::Button::new(
                            egui::RichText::new(format!("  {icon}   {label}"))
                                .size(14.5)
                                .color(text_col),
                        )
                        .fill(fill)
                        .stroke(stroke)
                        .min_size(egui::vec2(ui.available_width(), 38.0))
                        .corner_radius(egui::CornerRadius::same(11)),
                    );
                    if resp.clicked() {
                        if t == Tab::Home {
                            self.live_items = read_live_items(&self.state_path);
                            self.last_state_poll = Instant::now();
                        }
                        self.tab = t;
                    }
                    ui.add_space(6.0);
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.label(
                        egui::RichText::new("Closing keeps Tray running")
                            .size(10.0)
                            .color(egui::Color32::from_rgb(165, 170, 200)),
                    );
                    ui.add_space(8.0);
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("Open Folder").size(12.5))
                                .min_size(egui::vec2(ui.available_width(), 30.0)),
                        )
                        .clicked()
                    {
                        open_shell(&self.base_dir);
                    }
                    ui.add_space(5.0);
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("View Log").size(12.5))
                                .min_size(egui::vec2(ui.available_width(), 30.0)),
                        )
                        .clicked()
                    {
                        open_shell(&self.log_path);
                    }
                });
            });

        // Transparent Main Panel (shows vibrant blurred aurora behind glass cards!)
        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(egui::Color32::TRANSPARENT).inner_margin(24.0))
            .show(ui, |ui| match self.tab {
                Tab::Home => self.render_home(ui),
                Tab::Settings => {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            self.render_settings(ui, &ctx);
                        });
                }
                Tab::Updates => self.render_updates(ui),
            });
    }
}

impl NuPresenceApp {
    fn render_home(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new("Now Playing on Discord")
                        .size(22.0)
                        .strong()
                        .color(egui::Color32::WHITE),
                );
                ui.label(
                    egui::RichText::new("Live preview of your active Rich Presence cards")
                        .size(12.0)
                        .color(egui::Color32::from_rgb(190, 198, 226)),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("  Refresh  ")
                                .size(12.5)
                                .color(egui::Color32::WHITE),
                        )
                        .min_size(egui::vec2(86.0, 32.0)),
                    )
                    .clicked()
                {
                    self.live_items = read_live_items(&self.state_path);
                    self.last_state_poll = Instant::now();
                }
            });
        });
        ui.add_space(16.0);

        if self.live_items.is_empty() {
            glass_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.add_space(18.0);
                    if let Some(tex) = &self.mouse_tex {
                        ui.add(
                            egui::Image::new(tex)
                                .fit_to_exact_size(egui::vec2(64.0, 64.0))
                                .corner_radius(egui::CornerRadius::same(16)),
                        );
                    }
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new("Waiting for an app...")
                            .size(16.0)
                            .strong()
                            .color(egui::Color32::WHITE),
                    );
                    ui.label(
                        egui::RichText::new(
                            "Open YouTube, Antigravity, or Clip Studio Paint to see your live status here!",
                        )
                        .size(12.0)
                        .color(egui::Color32::from_rgb(188, 196, 224)),
                    );
                    ui.add_space(18.0);
                });
            });
        } else {
            let now = now_secs();
            let items_snapshot = self.live_items.clone();
            egui::ScrollArea::vertical().show(ui, |ui| {
                for item in &items_snapshot {
                    let accent = app_accent(&item.id);
                    egui::Frame::default()
                        .fill(GLASS_CARD)
                        .corner_radius(egui::CornerRadius::same(16))
                        .stroke(egui::Stroke::new(
                            1.2,
                            egui::Color32::from_rgba_unmultiplied(
                                accent.r(),
                                accent.g(),
                                accent.b(),
                                120,
                            ),
                        ))
                        .inner_margin(16.0)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                // Left: Live Animated GIF / Thumbnail / App Logo artwork (84x84)
                                let tex_to_draw = self
                                    .media_cache
                                    .get(&item.large_image)
                                    .and_then(|m| m.textures.get(m.frame_idx))
                                    .map(|(t, _)| t)
                                    .or_else(|| self.app_logos.get(&item.id));

                                let art_size = egui::vec2(84.0, 84.0);
                                if let Some(tex) = tex_to_draw {
                                    ui.add(
                                        egui::Image::new(tex)
                                            .fit_to_exact_size(art_size)
                                            .corner_radius(egui::CornerRadius::same(14)),
                                    );
                                } else {
                                    let (r, _) =
                                        ui.allocate_exact_size(art_size, egui::Sense::hover());
                                    ui.painter().rect_filled(
                                        r,
                                        egui::CornerRadius::same(14),
                                        egui::Color32::from_rgba_unmultiplied(
                                            accent.r(),
                                            accent.g(),
                                            accent.b(),
                                            55,
                                        ),
                                    );
                                }

                                ui.add_space(12.0);

                                // Right: App Logo + Verb + Details + State + Live Progress Bar
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        if let Some(logo) = self.app_logos.get(&item.id) {
                                            ui.add(
                                                egui::Image::new(logo)
                                                    .fit_to_exact_size(egui::vec2(18.0, 18.0))
                                                    .corner_radius(egui::CornerRadius::same(5)),
                                            );
                                        }
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} {}",
                                                activity_verb(item.activity_type),
                                                friendly_name(&item.id)
                                            ))
                                            .size(12.0)
                                            .strong()
                                            .color(accent),
                                        );
                                        // Animated GIF pill indicator if playing multi-frame GIF
                                        if self
                                            .media_cache
                                            .get(&item.large_image)
                                            .is_some_and(|m| m.textures.len() > 1)
                                        {
                                            egui::Frame::default()
                                                .fill(egui::Color32::from_rgba_unmultiplied(
                                                    244, 114, 182, 50,
                                                ))
                                                .corner_radius(egui::CornerRadius::same(6))
                                                .inner_margin(egui::Margin::symmetric(6, 1))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        egui::RichText::new("GIF")
                                                            .size(9.5)
                                                            .strong()
                                                            .color(ACCENT_PINK),
                                                    );
                                                });
                                        }
                                    });
                                    ui.add_space(3.0);

                                    ui.label(
                                        egui::RichText::new(&item.details)
                                            .size(15.0)
                                            .strong()
                                            .color(egui::Color32::WHITE),
                                    );
                                    if !item.state.is_empty() {
                                        ui.label(
                                            egui::RichText::new(&item.state)
                                                .size(12.0)
                                                .color(egui::Color32::from_rgb(200, 206, 232)),
                                        );
                                    }
                                    ui.add_space(6.0);

                                    // Live progress bar (YouTube) or live elapsed time
                                    if let Some(end_ts) = item.end_ts {
                                        let dur = end_ts.saturating_sub(item.start_ts).max(1);
                                        let elapsed = now.saturating_sub(item.start_ts).min(dur);
                                        let frac = (elapsed as f32 / dur as f32).clamp(0.0, 1.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new(fmt_mmss(elapsed))
                                                    .size(11.0)
                                                    .color(egui::Color32::from_rgb(185, 194, 224)),
                                            );
                                            let bar_w = (ui.available_width() - 52.0).max(80.0);
                                            let (bar_rect, _) = ui.allocate_exact_size(
                                                egui::vec2(bar_w, 6.0),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                bar_rect,
                                                egui::CornerRadius::same(3),
                                                egui::Color32::from_rgba_unmultiplied(
                                                    255, 255, 255, 36,
                                                ),
                                            );
                                            let fill_rect = egui::Rect::from_min_size(
                                                bar_rect.min,
                                                egui::vec2(bar_w * frac, 6.0),
                                            );
                                            ui.painter().rect_filled(
                                                fill_rect,
                                                egui::CornerRadius::same(3),
                                                accent,
                                            );
                                            ui.label(
                                                egui::RichText::new(fmt_mmss(dur))
                                                    .size(11.0)
                                                    .color(egui::Color32::from_rgb(185, 194, 224)),
                                            );
                                        });
                                    } else {
                                        let elapsed = now.saturating_sub(item.start_ts);
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "●  {} elapsed",
                                                fmt_mmss(elapsed)
                                            ))
                                            .size(11.5)
                                            .color(egui::Color32::from_rgb(74, 222, 128)),
                                        );
                                    }
                                });
                            });
                        });
                    ui.add_space(10.0);
                }
            });
        }
    }

    fn render_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new("Settings")
                        .size(22.0)
                        .strong()
                        .color(egui::Color32::WHITE),
                );
                ui.label(
                    egui::RichText::new("Drag cards up or down to rank which app shows first")
                        .size(12.0)
                        .color(egui::Color32::from_rgb(190, 198, 226)),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("  Save  ")
                                .strong()
                                .color(egui::Color32::WHITE),
                        )
                        .fill(ACCENT_CYAN.linear_multiply(0.88))
                        .min_size(egui::vec2(86.0, 34.0))
                        .corner_radius(egui::CornerRadius::same(11)),
                    )
                    .clicked()
                {
                    self.save_cfg("Saved!");
                }
                if !self.status_toast.is_empty() {
                    let alpha = (self.toast_timer / 0.5).clamp(0.0, 1.0);
                    ui.label(
                        egui::RichText::new(&self.status_toast)
                            .size(12.5)
                            .color(egui::Color32::from_rgb(74, 222, 128).linear_multiply(alpha)),
                    );
                }
            });
        });
        ui.add_space(14.0);

        // 1. Frosted Glass General Card
        glass_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Update Speed")
                        .strong()
                        .color(egui::Color32::WHITE),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!("{}s", self.cfg.poll_interval_seconds))
                            .color(ACCENT_CYAN)
                            .strong(),
                    );
                    let resp = ui.add(
                        egui::Slider::new(&mut self.cfg.poll_interval_seconds, 4..=15)
                            .show_value(false),
                    );
                    if resp.drag_stopped() {
                        self.save_cfg("Speed saved!");
                    }
                });
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new("Multi-Presence")
                            .strong()
                            .color(egui::Color32::WHITE),
                    );
                    ui.label(
                        egui::RichText::new("Show multiple active apps stacked on Discord at once")
                            .size(11.0)
                            .color(egui::Color32::from_rgb(185, 192, 222)),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if pill_switch(
                        ui,
                        ctx,
                        "multi_presence",
                        &mut self.cfg.multi_presence,
                        ACCENT_PINK,
                    ) {
                        self.save_cfg(if self.cfg.multi_presence {
                            "Multi-Presence ON"
                        } else {
                            "Multi-Presence OFF"
                        });
                    }
                });
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new("YouTube Bar Style")
                            .strong()
                            .color(egui::Color32::WHITE),
                    );
                    ui.label(
                        egui::RichText::new("Choose how YouTube progress appears in Active Now")
                            .size(11.0)
                            .color(egui::Color32::from_rgb(185, 192, 222)),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let cur_style = self.cfg.youtube_bar_style.clone();
                    let mut sel_style = cur_style.clone();
                    let style_label = |s: &str| match s {
                        "dot" => "Smooth Dot  (─◉─)",
                        "gem" => "Neon Gems  (◆◇)",
                        "heart" => "Cute Hearts  (♥♡)",
                        "clean" => "Clean  (No Bar)",
                        "live" => "Live Timer  (1:34)",
                        _ => "Progress Bar  (▰▱)",
                    };
                    egui::ComboBox::from_id_salt("yt_bar_style")
                        .width(156.0)
                        .selected_text(style_label(&sel_style))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut sel_style,
                                "bar".to_string(),
                                "Progress Bar  (▰▱)",
                            );
                            ui.selectable_value(
                                &mut sel_style,
                                "dot".to_string(),
                                "Smooth Dot  (─◉─)",
                            );
                            ui.selectable_value(
                                &mut sel_style,
                                "gem".to_string(),
                                "Neon Gems  (◆◇)",
                            );
                            ui.selectable_value(
                                &mut sel_style,
                                "heart".to_string(),
                                "Cute Hearts  (♥♡)",
                            );
                            ui.selectable_value(
                                &mut sel_style,
                                "clean".to_string(),
                                "Clean  (No Bar)",
                            );
                            ui.selectable_value(
                                &mut sel_style,
                                "live".to_string(),
                                "Live Timer  (1:34 ▰▱)",
                            );
                        });
                    if sel_style != cur_style {
                        self.cfg.youtube_bar_style = sel_style;
                        self.save_cfg("YouTube bar style updated!");
                    }
                });
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new("YouTube Cover")
                            .strong()
                            .color(egui::Color32::WHITE),
                    );
                    ui.label(
                        egui::RichText::new("Show static thumbnail or animated GIF preview")
                            .size(11.0)
                            .color(egui::Color32::from_rgb(185, 192, 222)),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let cur_cov = self.cfg.youtube_cover_mode.clone();
                    let mut sel_cov = cur_cov.clone();
                    let cov_label = |s: &str| match s {
                        "static" => "Static",
                        _ => "Animated",
                    };
                    egui::ComboBox::from_id_salt("yt_cover_mode")
                        .width(156.0)
                        .selected_text(cov_label(&sel_cov))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut sel_cov,
                                "animated".to_string(),
                                "Animated",
                            );
                            ui.selectable_value(
                                &mut sel_cov,
                                "static".to_string(),
                                "Static",
                            );
                        });
                    if sel_cov != cur_cov {
                        self.cfg.youtube_cover_mode = sel_cov;
                        self.save_cfg("YouTube cover mode updated!");
                    }
                });
            });
        });

        ui.add_space(16.0);
        ui.label(
            egui::RichText::new("PRIORITY RANKING  (DRAG TO REORDER)")
                .size(11.0)
                .strong()
                .color(ACCENT_CYAN),
        );
        ui.add_space(8.0);

        // 2. Smooth Drag-and-Drop Frosted Glass Priority Cards with App Logos!
        let row_h = 58.0;
        let row_gap = 8.0;
        let stride = row_h + row_gap;
        let count = self.cfg.priority.len();
        let list_h = count as f32 * stride;

        let (list_rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), list_h),
            egui::Sense::hover(),
        );

        let pointer_pos = ctx.input(|i| i.pointer.interact_pos());
        let pointer_released = ctx.input(|i| i.pointer.any_released());

        if let Some(from) = self.dragging_idx {
            ctx.request_repaint();
            if let Some(pos) = pointer_pos {
                let rel_y = (pos.y - self.drag_offset_y - list_rect.top()) / stride;
                let target = (rel_y.round() as i32).clamp(0, count as i32 - 1) as usize;
                self.hover_slot = Some(target);
                if pointer_released {
                    if target != from {
                        let item = self.cfg.priority.remove(from);
                        self.cfg.priority.insert(target, item);
                        self.save_cfg("Priority updated!");
                    }
                    self.dragging_idx = None;
                    self.hover_slot = None;
                }
            } else if pointer_released {
                self.dragging_idx = None;
                self.hover_slot = None;
            }
        }

        let mut toggle_change: Option<(String, bool)> = None;
        let mut type_change: Option<(String, u8)> = None;
        let mut started_drag: Option<(usize, f32)> = None;

        let ids_snapshot = self.cfg.priority.clone();
        for (i, id) in ids_snapshot.iter().enumerate() {
            if self.dragging_idx == Some(i) {
                continue;
            }
            let mut visual_slot = i as f32;
            if let (Some(from), Some(to)) = (self.dragging_idx, self.hover_slot) {
                if from < to && i > from && i <= to {
                    visual_slot -= 1.0;
                } else if from > to && i >= to && i < from {
                    visual_slot += 1.0;
                }
            }

            let target_y = list_rect.top() + visual_slot * stride;
            let anim_y = ctx.animate_value_with_time(
                egui::Id::unique(("card_y", id.as_str())),
                target_y,
                0.14,
            );
            let card_rect = egui::Rect::from_min_size(
                egui::pos2(list_rect.left(), anim_y),
                egui::vec2(list_rect.width(), row_h),
            );

            let (drag_hit, row_hovered) = self.draw_app_card(
                ui,
                ctx,
                card_rect,
                visual_slot.round() as usize,
                id,
                false,
                &mut toggle_change,
                &mut type_change,
            );
            if drag_hit && self.dragging_idx.is_none() {
                if let Some(pos) = pointer_pos {
                    started_drag = Some((i, pos.y - card_rect.top()));
                }
            }
            if row_hovered {
                ctx.set_cursor_icon(egui::CursorIcon::Grab);
            }
        }

        if let Some(to) = self.hover_slot {
            let slot_y = list_rect.top() + to as f32 * stride;
            let slot_rect = egui::Rect::from_min_size(
                egui::pos2(list_rect.left(), slot_y),
                egui::vec2(list_rect.width(), row_h),
            );
            ui.painter().rect_stroke(
                slot_rect,
                egui::CornerRadius::same(13),
                egui::Stroke::new(1.8, ACCENT_PINK),
                egui::StrokeKind::Inside,
            );
        }

        if let Some(from) = self.dragging_idx {
            let id = &ids_snapshot[from];
            let raw_y = pointer_pos
                .map(|p| p.y - self.drag_offset_y)
                .unwrap_or(list_rect.top() + from as f32 * stride);
            let clamped_y = raw_y.clamp(list_rect.top() - 8.0, list_rect.bottom() - row_h + 8.0);
            let card_rect = egui::Rect::from_min_size(
                egui::pos2(list_rect.left() + 4.0, clamped_y),
                egui::vec2(list_rect.width() - 8.0, row_h),
            );
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            let mut dummy_t = None;
            let mut dummy_ty = None;
            self.draw_app_card(
                ui,
                ctx,
                card_rect,
                self.hover_slot.unwrap_or(from),
                id,
                true,
                &mut dummy_t,
                &mut dummy_ty,
            );
        }

        if let Some((idx, off_y)) = started_drag {
            self.dragging_idx = Some(idx);
            self.drag_offset_y = off_y;
            self.hover_slot = Some(idx);
        }
        if let Some((id, val)) = toggle_change {
            self.set_enabled(&id, val);
            self.save_cfg("Toggled!");
        }
        if let Some((id, val)) = type_change {
            self.set_activity_type(&id, val);
            self.save_cfg("Type updated!");
        }
    }

    fn render_updates(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new("Updates")
                .size(22.0)
                .strong()
                .color(egui::Color32::WHITE),
        );
        ui.label(
            egui::RichText::new("Check GitHub Releases and install the latest Nu Presence")
                .size(12.0)
                .color(egui::Color32::from_rgb(190, 198, 226)),
        );
        ui.add_space(16.0);
        self.render_update_card(ui);

        ui.add_space(16.0);
        ui.label(
            egui::RichText::new("UPDATE LOG")
                .size(11.0)
                .strong()
                .color(ACCENT_PINK),
        );
        ui.add_space(8.0);

        let remote_notes = match &self.updater.state {
            UpdateState::Available { version, notes, .. } if !notes.is_empty() => {
                Some((version.clone(), notes.clone()))
            }
            _ => None,
        };

        glass_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::ScrollArea::vertical()
                .max_height(280.0)
                .show(ui, |ui| {
                    if let Some((ver, notes)) = remote_notes {
                        ui.label(
                            egui::RichText::new(format!("v{ver}  (New Release)"))
                                .strong()
                                .color(egui::Color32::from_rgb(250, 204, 21)),
                        );
                        ui.add_space(2.0);
                        ui.label(egui::RichText::new(notes).size(12.0));
                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(8.0);
                    }

                    for (ver, title, items) in [
                        (
                            "v1.0.5",
                            "Aurora Glass Redesign",
                            &[
                                "Brand-new Aurora Glass UI with vibrant gradients, soft blur, and playful Mali font",
                                "Full multilingual font support (EN, TH, JP, KR, CN & more — no more □□□ boxes)",
                                "Minimalist pure-white mouse icon across the app, Taskbar, Start Menu, and System Tray",
                                "Live Home preview now shows real Discord cover thumbnails and animated GIFs",
                                "Added app logos (YouTube, Antigravity, Clip Studio Paint) on priority cards",
                                "New YouTube Cover setting: switch between Animated (GIF) and Static thumbnail",
                                "Added 3 new YouTube Bar Styles: Smooth Dot, Neon Gems, and Cute Hearts (6 total)",
                                "Added Roblox (Coming soon) alongside Path of Exile 2",
                                "Lighter and smoother background performance with lower RAM & GPU usage",
                            ][..],
                        ),
                        (
                            "v1.0.4",
                            "SMTC Timer Fix",
                            &[
                                "Fixed YouTube timer looping 1-12s using SMTC LastUpdatedTime",
                                "Smooth Active Now progress bar without browser extension",
                            ][..],
                        ),
                        (
                            "v1.0.3",
                            "All-in-One",
                            &[
                                "Built-in YouTube & Shorts detection via Windows Media (SMTC)",
                                "Automatic thumbnail lookup with zero extra tools required",
                                "Locked minimum Update Speed to 4s + 5s IPC timeout",
                            ][..],
                        ),
                        (
                            "v1.0.2",
                            "Stability & Log",
                            &[
                                "Auto-start background daemon when opening Nu Presence",
                                "Added Update Log inside the Updates tab",
                                "Marked Path of Exile 2 as Coming soon",
                            ][..],
                        ),
                    ] {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(ver).strong().color(ACCENT_CYAN));
                            ui.label(
                                egui::RichText::new(title)
                                    .size(11.0)
                                    .color(ACCENT_PINK),
                            );
                        });
                        for item in items {
                            ui.label(
                                egui::RichText::new(format!("  •  {item}"))
                                    .size(12.0)
                                    .color(egui::Color32::from_rgb(220, 224, 244)),
                            );
                        }
                        ui.add_space(8.0);
                    }
                });
        });
    }

    fn render_update_card(&mut self, ui: &mut egui::Ui) {
        let mut do_check = false;
        let mut do_install: Option<(String, String)> = None;

        glass_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "Nu Presence  v{}",
                            updater::CURRENT_VERSION
                        ))
                        .strong()
                        .color(egui::Color32::WHITE),
                    );
                    match &self.updater.state {
                        UpdateState::Idle => {
                            ui.label(
                                egui::RichText::new(format!("GitHub: {}", updater::REPO))
                                    .size(11.0)
                                    .color(egui::Color32::from_rgb(185, 192, 222)),
                            );
                        }
                        UpdateState::Checking => {
                            ui.label(
                                egui::RichText::new("Checking GitHub releases...")
                                    .size(11.0)
                                    .color(ACCENT_CYAN),
                            );
                        }
                        UpdateState::UpToDate(v) => {
                            ui.label(
                                egui::RichText::new(format!("Up to date (latest: v{v})"))
                                    .size(11.0)
                                    .color(egui::Color32::from_rgb(74, 222, 128)),
                            );
                        }
                        UpdateState::Available {
                            version, html_url, ..
                        } => {
                            ui.label(
                                egui::RichText::new(format!(
                                    "New version v{version} is available!"
                                ))
                                .size(11.0)
                                .color(egui::Color32::from_rgb(250, 204, 21)),
                            );
                            if !html_url.is_empty() {
                                ui.hyperlink_to(
                                    egui::RichText::new("View release notes").size(10.5),
                                    html_url,
                                );
                            }
                        }
                        UpdateState::Downloading(v) => {
                            ui.label(
                                egui::RichText::new(format!("Downloading v{v}..."))
                                    .size(11.0)
                                    .color(ACCENT_CYAN),
                            );
                        }
                        UpdateState::Launched(v) => {
                            ui.label(
                                egui::RichText::new(format!("Installer for v{v} launched!"))
                                    .size(11.0)
                                    .color(egui::Color32::from_rgb(74, 222, 128)),
                            );
                        }
                        UpdateState::Error(msg) => {
                            ui.label(
                                egui::RichText::new(msg)
                                    .size(11.0)
                                    .color(egui::Color32::from_rgb(248, 113, 113)),
                            );
                        }
                    }
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let busy = self.updater.is_busy();
                    if ui
                        .add_enabled(
                            !busy,
                            egui::Button::new(
                                egui::RichText::new(if busy {
                                    " Working... "
                                } else {
                                    " Check for Updates "
                                })
                                .size(12.5),
                            )
                            .min_size(egui::vec2(132.0, 32.0)),
                        )
                        .clicked()
                    {
                        do_check = true;
                    }

                    if let UpdateState::Available {
                        version,
                        download_url,
                        ..
                    } = &self.updater.state
                    {
                        if !download_url.is_empty()
                            && ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(" Update Now ")
                                            .strong()
                                            .color(egui::Color32::WHITE)
                                            .size(12.5),
                                    )
                                    .fill(ACCENT_PINK.linear_multiply(0.92))
                                    .min_size(egui::vec2(104.0, 32.0)),
                                )
                                .clicked()
                        {
                            do_install = Some((version.clone(), download_url.clone()));
                        }
                    }
                });
            });
        });

        if do_check {
            self.updater.check_now();
        }
        if let Some((ver, url)) = do_install {
            self.updater.download_and_install(ver, url);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_app_card(
        &self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        rect: egui::Rect,
        rank: usize,
        id: &str,
        is_dragged: bool,
        toggle_out: &mut Option<(String, bool)>,
        type_out: &mut Option<(String, u8)>,
    ) -> (bool, bool) {
        let is_coming_soon = id == "poe2" || id == "roblox";
        let enabled = !is_coming_soon && self.is_enabled(id);
        let cur_type = self.get_activity_type(id);
        let accent = app_accent(id);

        let painter = ui.painter();
        if is_dragged {
            let shadow = rect.translate(egui::vec2(0.0, 8.0));
            painter.rect_filled(
                shadow,
                egui::CornerRadius::same(13),
                egui::Color32::from_black_alpha(120),
            );
        }

        let handle_rect = egui::Rect::from_min_size(
            rect.min,
            egui::vec2((rect.width() - 210.0).max(170.0), rect.height()),
        );
        let handle_resp = ui.interact(
            handle_rect,
            egui::Id::unique(("drag_handle", id)),
            egui::Sense::drag(),
        );
        let hovered = handle_resp.hovered();

        let fill = if is_dragged {
            egui::Color32::from_rgba_unmultiplied(64, 52, 110, 230)
        } else if hovered {
            GLASS_CARD_HOVER
        } else {
            GLASS_CARD
        };
        let border = if is_dragged {
            egui::Stroke::new(1.8, ACCENT_PINK)
        } else if enabled {
            egui::Stroke::new(
                1.0,
                egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 105),
            )
        } else {
            egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 24))
        };

        painter.rect(
            rect,
            egui::CornerRadius::same(13),
            fill,
            border,
            egui::StrokeKind::Inside,
        );

        // Left glowing color bar
        let bar_rect = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 2.0, rect.top() + 10.0),
            egui::vec2(4.0, rect.height() - 20.0),
        );
        let bar_col = if enabled {
            accent
        } else {
            egui::Color32::from_rgba_unmultiplied(150, 156, 185, 90)
        };
        painter.rect_filled(bar_rect, egui::CornerRadius::same(2), bar_col);

        // Drag grip dots (2x3)
        let gx = rect.left() + 18.0;
        let gy = rect.center().y - 7.0;
        for row in 0..3 {
            for col in 0..2 {
                let p = egui::pos2(gx + col as f32 * 5.0, gy + row as f32 * 7.0);
                painter.circle_filled(p, 1.5, egui::Color32::from_rgb(160, 168, 200));
            }
        }

        // Rank badge (#1..#4)
        let badge_rect = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 47.0, rect.center().y),
            egui::vec2(28.0, 24.0),
        );
        painter.rect_filled(
            badge_rect,
            egui::CornerRadius::same(7),
            if enabled {
                egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 52)
            } else {
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 18)
            },
        );
        painter.text(
            badge_rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("#{}", rank + 1),
            egui::FontId::proportional(12.0),
            if enabled {
                accent
            } else {
                egui::Color32::from_rgb(150, 158, 184)
            },
        );

        // Crisp App Logo (28x28) right in front of the App Name!
        let mut name_x = rect.left() + 72.0;
        if let Some(logo) = self.app_logos.get(id) {
            let logo_rect = egui::Rect::from_center_size(
                egui::pos2(rect.left() + 82.0, rect.center().y),
                egui::vec2(28.0, 28.0),
            );
            let tint = if enabled {
                egui::Color32::WHITE
            } else {
                egui::Color32::from_rgba_unmultiplied(210, 210, 225, 140)
            };
            painter.image(
                logo.id(),
                logo_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                tint,
            );
            name_x = rect.left() + 106.0;
        }

        // App name
        let name_col = if enabled {
            egui::Color32::WHITE
        } else {
            egui::Color32::from_rgb(165, 172, 198)
        };
        painter.text(
            egui::pos2(name_x, rect.center().y),
            egui::Align2::LEFT_CENTER,
            friendly_name(id),
            egui::FontId::proportional(15.0),
            name_col,
        );

        // Right-side controls
        if !is_dragged {
            let controls_rect = egui::Rect::from_min_max(
                egui::pos2(rect.right() - 196.0, rect.top()),
                egui::pos2(rect.right() - 12.0, rect.bottom()),
            );
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(controls_rect));
            child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if is_coming_soon {
                    egui::Frame::default()
                        .fill(egui::Color32::from_rgba_unmultiplied(255, 255, 255, 22))
                        .stroke(egui::Stroke::new(
                            1.0,
                            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 50),
                        ))
                        .corner_radius(egui::CornerRadius::same(12))
                        .inner_margin(egui::Margin::symmetric(12, 4))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new("Coming soon")
                                    .size(11.5)
                                    .color(egui::Color32::from_rgb(212, 218, 240)),
                            );
                        });
                    return;
                }

                let mut on = enabled;
                if pill_switch(ui, ctx, id, &mut on, accent) {
                    *toggle_out = Some((id.to_string(), on));
                }
                ui.add_space(10.0);

                let mut selected_t = cur_type;
                egui::ComboBox::from_id_salt(("atype", id))
                    .width(96.0)
                    .selected_text(activity_type_label(selected_t))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut selected_t, 0, "Playing");
                        ui.selectable_value(&mut selected_t, 2, "Listening");
                        ui.selectable_value(&mut selected_t, 3, "Watching");
                    });
                if selected_t != cur_type {
                    *type_out = Some((id.to_string(), selected_t));
                }
            });
        }

        (handle_resp.drag_started(), hovered)
    }
}

/// Smooth animated glowing pill toggle switch
fn pill_switch(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    id: &str,
    on: &mut bool,
    on_color: egui::Color32,
) -> bool {
    let desired = egui::vec2(44.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    let mut changed = false;
    if resp.clicked() {
        *on = !*on;
        changed = true;
    }
    let how_on = ctx.animate_bool_responsive(egui::Id::unique(("sw", id)), *on);
    let bg = egui::Color32::from_rgba_unmultiplied(92, 96, 130, 150).lerp_to_gamma(on_color, how_on);
    let radius = rect.height() * 0.5;
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(radius as u8), bg);
    let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
    ui.painter().circle_filled(
        egui::pos2(knob_x, rect.center().y),
        radius - 3.0,
        egui::Color32::WHITE,
    );
    changed
}

pub fn run_window(base_dir: PathBuf, cfg_path: PathBuf, log_path: PathBuf) {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([770.0, 660.0])
        .with_min_inner_size([640.0, 520.0])
        .with_title("Nu Presence");
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let _ = eframe::run_native(
        "Nu Presence",
        options,
        Box::new(move |cc| Ok(Box::new(NuPresenceApp::new(cc, base_dir, cfg_path, log_path)))),
    );
}
