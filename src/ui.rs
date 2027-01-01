use eframe::egui;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

use crate::config::{self, Config};
use crate::updater::{self, UpdateState, Updater};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ACCENT: egui::Color32 = egui::Color32::from_rgb(61, 174, 233);
const BG_DARK: egui::Color32 = egui::Color32::from_rgb(24, 27, 30);
const BG_SIDEBAR: egui::Color32 = egui::Color32::from_rgb(18, 20, 23);
const BG_CARD: egui::Color32 = egui::Color32::from_rgb(32, 36, 40);
const BG_CARD_HOVER: egui::Color32 = egui::Color32::from_rgb(40, 46, 52);

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Home,
    Settings,
    Updates,
}

pub struct NuPresenceApp {
    tab: Tab,
    cfg: Config,
    cfg_path: PathBuf,
    base_dir: PathBuf,
    log_path: PathBuf,
    status_toast: String,
    active_preview: String,
    // Smooth drag-and-drop state
    dragging_idx: Option<usize>,
    drag_offset_y: f32,
    hover_slot: Option<usize>,
    toast_timer: f32,
    updater: Updater,
}

impl NuPresenceApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        base_dir: PathBuf,
        cfg_path: PathBuf,
        log_path: PathBuf,
    ) -> Self {
        apply_breeze_dark_theme(&cc.egui_ctx);
        let mut cfg = config::ensure_config(&cfg_path);
        // Ensure every known app appears once in priority list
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

        let active_preview = read_last_active(&log_path);
        Self {
            tab: Tab::Settings,
            cfg,
            cfg_path,
            base_dir,
            log_path,
            status_toast: String::new(),
            active_preview,
            dragging_idx: None,
            drag_offset_y: 0.0,
            hover_slot: None,
            toast_timer: 0.0,
            updater: Updater::new(),
        }
    }

    fn save_cfg(&mut self, msg: &str) {
        if let Ok(json) = serde_json::to_string_pretty(&self.cfg) {
            if std::fs::write(&self.cfg_path, json).is_ok() {
                self.status_toast = msg.to_string();
                self.toast_timer = 2.6;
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
}

fn read_last_active(log_path: &PathBuf) -> String {
    let Ok(raw) = std::fs::read_to_string(log_path) else {
        return "Idle".to_string();
    };
    raw.lines()
        .rev()
        .find(|l| l.contains("ACTIVE ->"))
        .map(|l| {
            l.split("ACTIVE ->")
                .nth(1)
                .unwrap_or("Idle")
                .trim()
                .to_string()
        })
        .unwrap_or_else(|| "Idle".to_string())
}

fn open_shell(target: &PathBuf) {
    if let Some(s) = target.to_str() {
        let _ = Command::new("cmd")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["/C", "start", "", s])
            .spawn();
    }
}

fn apply_breeze_dark_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG_DARK;
    visuals.panel_fill = BG_DARK;
    visuals.extreme_bg_color = egui::Color32::from_rgb(16, 18, 21);
    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(44, 49, 55);
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(56, 63, 71);
    visuals.widgets.active.bg_fill = ACCENT;
    visuals.selection.bg_fill = ACCENT.linear_multiply(0.40);
    visuals.selection.stroke = egui::Stroke::new(1.0, ACCENT);
    visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(7);
    visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(7);
    visuals.widgets.active.corner_radius = egui::CornerRadius::same(7);
    ctx.set_visuals(visuals);
}

fn activity_type_label(t: u8) -> &'static str {
    match t {
        0 => "Playing",
        2 => "Listening",
        3 => "Watching",
        _ => "Playing",
    }
}

fn friendly_name(id: &str) -> &str {
    match id {
        "poe2" => "Path of Exile 2",
        "youtube" => "YouTube",
        "antigravity" => "Antigravity",
        "clipstudiopaint" => "Clip Studio Paint",
        other => other,
    }
}

fn app_accent(id: &str) -> egui::Color32 {
    match id {
        "poe2" => egui::Color32::from_rgb(234, 179, 8),
        "youtube" => egui::Color32::from_rgb(255, 59, 92),
        "antigravity" => egui::Color32::from_rgb(61, 174, 233),
        "clipstudiopaint" => egui::Color32::from_rgb(168, 85, 247),
        _ => ACCENT,
    }
}

impl eframe::App for NuPresenceApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        self.updater.poll();
        if self.updater.is_busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }

        if self.toast_timer > 0.0 {
            self.toast_timer = (self.toast_timer - ctx.input(|i| i.stable_dt)).max(0.0);
            if self.toast_timer == 0.0 {
                self.status_toast.clear();
            } else {
                ctx.request_repaint();
            }
        }

        // Left Sidebar
        egui::Panel::left("sidebar")
            .resizable(false)
            .exact_size(190.0)
            .frame(egui::Frame::default().fill(BG_SIDEBAR).inner_margin(16.0))
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let (dot_rect, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot_rect.center(), 5.0, ACCENT);
                    ui.label(
                        egui::RichText::new("Nu Presence")
                            .size(18.0)
                            .strong()
                            .color(egui::Color32::WHITE),
                    );
                });
                ui.label(
                    egui::RichText::new("Discord Rich Presence Hub")
                        .size(11.0)
                        .weak(),
                );
                ui.add_space(20.0);

                for (t, label) in [
                    (Tab::Home, "  Home"),
                    (Tab::Settings, "  Settings"),
                    (Tab::Updates, "  Updates"),
                ] {
                    let active = self.tab == t;
                    let fill = if active {
                        ACCENT.linear_multiply(0.18)
                    } else {
                        egui::Color32::TRANSPARENT
                    };
                    let text_col = if active {
                        ACCENT
                    } else {
                        egui::Color32::from_rgb(200, 208, 216)
                    };
                    let resp = ui.add(
                        egui::Button::new(egui::RichText::new(label).size(14.0).color(text_col))
                            .fill(fill)
                            .min_size(egui::vec2(ui.available_width(), 34.0))
                            .corner_radius(egui::CornerRadius::same(7)),
                    );
                    if resp.clicked() {
                        if t == Tab::Home {
                            self.active_preview = read_last_active(&self.log_path);
                        }
                        self.tab = t;
                    }
                    ui.add_space(4.0);
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.label(
                        egui::RichText::new("Close window keeps Tray running")
                            .size(10.0)
                            .weak(),
                    );
                    ui.add_space(6.0);
                    if ui
                        .add(
                            egui::Button::new("Open Folder")
                                .min_size(egui::vec2(ui.available_width(), 28.0)),
                        )
                        .clicked()
                    {
                        open_shell(&self.base_dir);
                    }
                    ui.add_space(4.0);
                    if ui
                        .add(
                            egui::Button::new("View Log")
                                .min_size(egui::vec2(ui.available_width(), 28.0)),
                        )
                        .clicked()
                    {
                        open_shell(&self.log_path);
                    }
                });
            });

        // Main Area
        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(BG_DARK).inner_margin(24.0))
            .show(ui, |ui| match self.tab {
                Tab::Home => self.render_home(ui),
                Tab::Settings => self.render_settings(ui, &ctx),
                Tab::Updates => self.render_updates(ui),
            });
    }
}

impl NuPresenceApp {
    fn render_home(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Home").size(22.0).strong());
        ui.label(
            egui::RichText::new("Live overview of your Discord status")
                .size(12.0)
                .weak(),
        );
        ui.add_space(16.0);

        egui::Frame::default()
            .fill(BG_CARD)
            .corner_radius(egui::CornerRadius::same(10))
            .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(48, 54, 60)))
            .inner_margin(16.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    egui::RichText::new("NOW SHOWING ON DISCORD")
                        .size(11.0)
                        .strong()
                        .color(ACCENT),
                );
                ui.add_space(6.0);
                ui.label(egui::RichText::new(&self.active_preview).size(14.5));
                ui.add_space(10.0);
                if ui.button("Refresh").clicked() {
                    self.active_preview = read_last_active(&self.log_path);
                }
            });

        ui.add_space(18.0);
        ui.label(egui::RichText::new("Quick Toggles").size(14.0).strong());
        ui.add_space(8.0);

        let ids: Vec<String> = self.cfg.priority.clone();
        let mut changed = false;
        egui::Frame::default()
            .fill(BG_CARD)
            .corner_radius(egui::CornerRadius::same(10))
            .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(48, 54, 60)))
            .inner_margin(14.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                for id in ids {
                    let mut on = self.is_enabled(&id);
                    ui.horizontal(|ui| {
                        let (dot, _) =
                            ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                        let col = if on {
                            app_accent(&id)
                        } else {
                            egui::Color32::from_rgb(80, 86, 94)
                        };
                        ui.painter().circle_filled(dot.center(), 4.0, col);
                        if ui.checkbox(&mut on, friendly_name(&id)).changed() {
                            self.set_enabled(&id, on);
                            changed = true;
                        }
                    });
                }
            });
        if changed {
            self.save_cfg("Updated!");
        }
    }

    fn render_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(egui::RichText::new("Settings").size(22.0).strong());
                ui.label(
                    egui::RichText::new("Drag cards up or down to rank which app shows first")
                        .size(12.0)
                        .weak(),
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
                        .fill(ACCENT.linear_multiply(0.85))
                        .min_size(egui::vec2(82.0, 32.0)),
                    )
                    .clicked()
                {
                    self.save_cfg("Saved!");
                }
                if !self.status_toast.is_empty() {
                    let alpha = (self.toast_timer / 0.5).clamp(0.0, 1.0);
                    ui.label(
                        egui::RichText::new(&self.status_toast)
                            .size(12.0)
                            .color(egui::Color32::from_rgb(74, 222, 128).linear_multiply(alpha)),
                    );
                }
            });
        });
        ui.add_space(16.0);

        // 1. General Slider Card
        egui::Frame::default()
            .fill(BG_CARD)
            .corner_radius(egui::CornerRadius::same(10))
            .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(48, 54, 60)))
            .inner_margin(14.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Update Speed").strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!("{}s", self.cfg.poll_interval_seconds))
                                .color(ACCENT)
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
                        ui.label(egui::RichText::new("Multi-Presence").strong());
                        ui.label(
                            egui::RichText::new("Show multiple active apps stacked on Discord at once")
                                .size(11.0)
                                .weak(),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if pill_switch(ui, ctx, "multi_presence", &mut self.cfg.multi_presence, ACCENT) {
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
                        ui.label(egui::RichText::new("YouTube Bar Style").strong());
                        ui.label(
                            egui::RichText::new("Choose how YouTube progress appears in Active Now")
                                .size(11.0)
                                .weak(),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let cur_style = self.cfg.youtube_bar_style.clone();
                        let mut sel_style = cur_style.clone();
                        let style_label = |s: &str| match s {
                            "clean" => "Clean (No Bar)",
                            "live" => "Live Timer",
                            _ => "Progress Bar",
                        };
                        egui::ComboBox::from_id_salt("yt_bar_style")
                            .width(132.0)
                            .selected_text(style_label(&sel_style))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut sel_style,
                                    "bar".to_string(),
                                    "Progress Bar  (▰▱)",
                                );
                                ui.selectable_value(
                                    &mut sel_style,
                                    "clean".to_string(),
                                    "Clean (No Bar)",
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
            });

        ui.add_space(16.0);
        ui.label(
            egui::RichText::new("PRIORITY RANKING  (DRAG TO REORDER)")
                .size(11.0)
                .strong()
                .color(egui::Color32::from_rgb(148, 163, 184)),
        );
        ui.add_space(8.0);

        // 2. Smooth Drag-and-Drop Priority Cards (NO Client IDs or GIF URLs shown!)
        let row_h = 56.0;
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

        // Compute target slot while dragging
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

        // Collect interactive states outside overlapping draws
        let mut toggle_change: Option<(String, bool)> = None;
        let mut type_change: Option<(String, u8)> = None;
        let mut started_drag: Option<(usize, f32)> = None;

        // Draw non-dragged cards first with smooth animated Y interpolation!
        let ids_snapshot = self.cfg.priority.clone();
        for (i, id) in ids_snapshot.iter().enumerate() {
            if self.dragging_idx == Some(i) {
                continue;
            }
            // Compute visual slot accounting for the open gap under dragged card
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

        // Draw subtle cyan drop-slot outline where dragged card will land
        if let Some(to) = self.hover_slot {
            let slot_y = list_rect.top() + to as f32 * stride;
            let slot_rect = egui::Rect::from_min_size(
                egui::pos2(list_rect.left(), slot_y),
                egui::vec2(list_rect.width(), row_h),
            );
            ui.painter().rect_stroke(
                slot_rect,
                egui::CornerRadius::same(10),
                egui::Stroke::new(1.5, ACCENT.linear_multiply(0.65)),
                egui::StrokeKind::Inside,
            );
        }

        // Draw floating dragged card on top following pointer smoothly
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
        ui.label(egui::RichText::new("Updates").size(22.0).strong());
        ui.label(
            egui::RichText::new("Check GitHub Releases and install the latest Nu Presence")
                .size(12.0)
                .weak(),
        );
        ui.add_space(16.0);
        self.render_update_card(ui);

        ui.add_space(16.0);
        ui.label(
            egui::RichText::new("UPDATE LOG")
                .size(11.0)
                .strong()
                .color(egui::Color32::from_rgb(148, 163, 184)),
        );
        ui.add_space(8.0);

        let remote_notes = match &self.updater.state {
            UpdateState::Available { version, notes, .. } if !notes.is_empty() => {
                Some((version.clone(), notes.clone()))
            }
            _ => None,
        };

        egui::Frame::default()
            .fill(BG_CARD)
            .corner_radius(egui::CornerRadius::same(10))
            .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(48, 54, 60)))
            .inner_margin(14.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                egui::ScrollArea::vertical()
                    .max_height(260.0)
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
                                "v1.0.4",
                                "SMTC Timer Fix",
                                &[
                                    "Fixed YouTube timer looping 1-12s when using Windows Media (SMTC) without extension",
                                    "Extrapolated live playback position from SMTC LastUpdatedTime so Active Now bar moves smoothly",
                                ][..],
                            ),
                            (
                                "v1.0.3",
                                "All-in-One",
                                &[
                                    "Built-in YouTube & Shorts detection via Windows Media (no browser extension needed!)",
                                    "Automatic thumbnail lookup with zero extra tools required",
                                    "3 selectable YouTube Bar Styles (Progress Bar / Clean / Live Timer)",
                                    "Locked minimum Update Speed to 4s + 5s IPC timeout for rock-solid Discord stability",
                                ][..],
                            ),
                            (
                                "v1.0.2",
                                "Stability & Log",
                                &[
                                    "Auto-start background daemon when opening Nu Presence",
                                    "Added Update Log inside the Updates tab",
                                    "Marked Path of Exile 2 as Coming soon",
                                    "Removed legacy .bat helper scripts",
                                ][..],
                            ),
                            (
                                "v1.0.1",
                                "Plug & Play",
                                &[
                                    "Built-in default Client IDs and animated GIF links",
                                    "Single public NuPresence-Setup.exe installer",
                                ][..],
                            ),
                            (
                                "v1.0.0",
                                "Initial Release",
                                &[
                                    "Multi-Presence support (YouTube, Antigravity, Clip Studio Paint)",
                                    "Drag-and-drop priority ranking & GitHub updater",
                                    "IPC timeout & error logging",
                                ][..],
                            ),
                        ] {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(ver).strong().color(ACCENT));
                                ui.label(egui::RichText::new(title).size(11.0).weak());
                            });
                            for item in items {
                                ui.label(
                                    egui::RichText::new(format!("  •  {item}"))
                                        .size(12.0)
                                        .color(egui::Color32::from_rgb(210, 218, 226)),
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

        egui::Frame::default()
            .fill(BG_CARD)
            .corner_radius(egui::CornerRadius::same(10))
            .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(48, 54, 60)))
            .inner_margin(14.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "Nu Presence  v{}",
                                updater::CURRENT_VERSION
                            ))
                            .strong(),
                        );
                        match &self.updater.state {
                            UpdateState::Idle => {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "GitHub: {}",
                                        updater::REPO
                                    ))
                                    .size(11.0)
                                    .weak(),
                                );
                            }
                            UpdateState::Checking => {
                                ui.label(
                                    egui::RichText::new("Checking GitHub releases...")
                                        .size(11.0)
                                        .color(ACCENT),
                                );
                            }
                            UpdateState::UpToDate(v) => {
                                ui.label(
                                    egui::RichText::new(format!("Up to date (latest: v{v})"))
                                        .size(11.0)
                                        .color(egui::Color32::from_rgb(74, 222, 128)),
                                );
                            }
                            UpdateState::Available { version, html_url, .. } => {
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
                                        .color(ACCENT),
                                );
                            }
                            UpdateState::Launched(v) => {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Installer for v{v} launched!"
                                    ))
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
                                    .size(12.0),
                                )
                                .min_size(egui::vec2(124.0, 30.0)),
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
                                                .size(12.0),
                                        )
                                        .fill(ACCENT.linear_multiply(0.9))
                                        .min_size(egui::vec2(100.0, 30.0)),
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
        let is_coming_soon = id == "poe2";
        let enabled = !is_coming_soon && self.is_enabled(id);
        let cur_type = self.get_activity_type(id);
        let accent = app_accent(id);

        let painter = ui.painter();
        if is_dragged {
            let shadow = rect.translate(egui::vec2(0.0, 6.0));
            painter.rect_filled(
                shadow,
                egui::CornerRadius::same(10),
                egui::Color32::from_black_alpha(120),
            );
        }

        // Handle region (left side of card initiates drag)
        let handle_rect = egui::Rect::from_min_size(
            rect.min,
            egui::vec2((rect.width() - 210.0).max(160.0), rect.height()),
        );
        let handle_resp = ui.interact(
            handle_rect,
            egui::Id::unique(("drag_handle", id)),
            egui::Sense::drag(),
        );
        let hovered = handle_resp.hovered();

        let fill = if is_dragged {
            egui::Color32::from_rgb(46, 54, 62)
        } else if hovered {
            BG_CARD_HOVER
        } else {
            BG_CARD
        };
        let border = if is_dragged {
            egui::Stroke::new(1.8, ACCENT)
        } else if enabled {
            egui::Stroke::new(1.0, egui::Color32::from_rgb(56, 63, 70))
        } else {
            egui::Stroke::new(1.0, egui::Color32::from_rgb(38, 42, 46))
        };

        painter.rect(rect, egui::CornerRadius::same(10), fill, border, egui::StrokeKind::Inside);

        // Left vertical color bar indicator
        let bar_rect = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 1.0, rect.top() + 10.0),
            egui::vec2(4.0, rect.height() - 20.0),
        );
        let bar_col = if enabled {
            accent
        } else {
            egui::Color32::from_rgb(65, 72, 80)
        };
        painter.rect_filled(bar_rect, egui::CornerRadius::same(2), bar_col);

        // Drag grip dots (2x3)
        let gx = rect.left() + 18.0;
        let gy = rect.center().y - 7.0;
        for row in 0..3 {
            for col in 0..2 {
                let p = egui::pos2(gx + col as f32 * 5.0, gy + row as f32 * 7.0);
                painter.circle_filled(p, 1.5, egui::Color32::from_rgb(130, 140, 152));
            }
        }

        // Rank badge (#1, #2, #3, #4)
        let badge_rect = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 48.0, rect.center().y),
            egui::vec2(28.0, 24.0),
        );
        painter.rect_filled(
            badge_rect,
            egui::CornerRadius::same(6),
            if enabled {
                accent.linear_multiply(0.20)
            } else {
                egui::Color32::from_rgb(44, 48, 52)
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
                egui::Color32::from_rgb(120, 128, 138)
            },
        );

        // App name
        let name_col = if enabled {
            egui::Color32::WHITE
        } else {
            egui::Color32::from_rgb(130, 138, 148)
        };
        painter.text(
            egui::pos2(rect.left() + 72.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            friendly_name(id),
            egui::FontId::proportional(14.5),
            name_col,
        );

        // Right-side controls (Coming soon badge for PoE2, else Type selector + ON/OFF switch)
        if !is_dragged {
            let controls_rect = egui::Rect::from_min_max(
                egui::pos2(rect.right() - 196.0, rect.top()),
                egui::pos2(rect.right() - 12.0, rect.bottom()),
            );
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(controls_rect));
            child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if is_coming_soon {
                    egui::Frame::default()
                        .fill(egui::Color32::from_rgb(44, 48, 54))
                        .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(72, 79, 88)))
                        .corner_radius(egui::CornerRadius::same(12))
                        .inner_margin(egui::Margin::symmetric(12, 4))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new("Coming soon")
                                    .size(11.5)
                                    .color(egui::Color32::from_rgb(180, 188, 198)),
                            );
                        });
                    return;
                }

                // Smooth pill toggle switch
                let mut on = enabled;
                if pill_switch(ui, ctx, id, &mut on, accent) {
                    *toggle_out = Some((id.to_string(), on));
                }
                ui.add_space(10.0);

                // Activity type dropdown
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

/// Smooth animated pill toggle switch
fn pill_switch(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    id: &str,
    on: &mut bool,
    on_color: egui::Color32,
) -> bool {
    let desired = egui::vec2(42.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    let mut changed = false;
    if resp.clicked() {
        *on = !*on;
        changed = true;
    }
    let how_on = ctx.animate_bool_responsive(egui::Id::unique(("sw", id)), *on);
    let bg = egui::Color32::from_rgb(56, 62, 70).lerp_to_gamma(on_color, how_on);
    let radius = rect.height() * 0.5;
    ui.painter().rect_filled(rect, egui::CornerRadius::same(radius as u8), bg);
    let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
    ui.painter().circle_filled(
        egui::pos2(knob_x, rect.center().y),
        radius - 3.0,
        egui::Color32::WHITE,
    );
    changed
}

pub fn run_window(base_dir: PathBuf, cfg_path: PathBuf, log_path: PathBuf) {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([740.0, 575.0])
            .with_min_inner_size([600.0, 460.0])
            .with_title("Nu Presence"),
        ..Default::default()
    };
    let _ = eframe::run_native(
        "Nu Presence",
        options,
        Box::new(move |cc| Ok(Box::new(NuPresenceApp::new(cc, base_dir, cfg_path, log_path)))),
    );
}
