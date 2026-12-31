use eframe::egui;
use std::path::PathBuf;
use std::process::Command;
use std::os::windows::process::CommandExt;

use crate::config::{self, Config};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Home,
    Settings,
}

pub struct PresenceUiApp {
    tab: Tab,
    cfg: Config,
    cfg_path: PathBuf,
    base_dir: PathBuf,
    log_path: PathBuf,
    status_toast: String,
    active_preview: String,
}

impl PresenceUiApp {
    fn new(cc: &eframe::CreationContext<'_>, base_dir: PathBuf, cfg_path: PathBuf, log_path: PathBuf) -> Self {
        apply_breeze_dark_theme(&cc.egui_ctx);
        let cfg = config::load_raw(&cfg_path).expect("config.json readable");
        let active_preview = read_last_active(&log_path);
        Self {
            tab: Tab::Settings, // Open directly on Settings as requested!
            cfg,
            cfg_path,
            base_dir,
            log_path,
            status_toast: String::new(),
            active_preview,
        }
    }

    fn save_cfg(&mut self) {
        if let Ok(json) = serde_json::to_string_pretty(&self.cfg) {
            if std::fs::write(&self.cfg_path, json).is_ok() {
                self.status_toast = "Saved! Live daemon reloads automatically.".to_string();
            } else {
                self.status_toast = "Error: could not write config.json".to_string();
            }
        }
    }

    fn move_priority(&mut self, idx: usize, dir: i32) {
        let len = self.cfg.priority.len();
        let target = idx as i32 + dir;
        if target >= 0 && (target as usize) < len {
            self.cfg.priority.swap(idx, target as usize);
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
    // Match KDE Plasma Breeze Dark (#1B1E20 / #232629 + #3DAEE9 accent)
    let bg_dark = egui::Color32::from_rgb(27, 30, 32);
    let bg_panel = egui::Color32::from_rgb(35, 38, 41);
    let bg_widget = egui::Color32::from_rgb(44, 48, 52);
    let accent = egui::Color32::from_rgb(61, 174, 233);

    visuals.window_fill = bg_dark;
    visuals.panel_fill = bg_dark;
    visuals.extreme_bg_color = egui::Color32::from_rgb(20, 22, 24);
    visuals.widgets.noninteractive.bg_fill = bg_panel;
    visuals.widgets.inactive.bg_fill = bg_widget;
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(56, 62, 68);
    visuals.widgets.active.bg_fill = accent;
    visuals.selection.bg_fill = accent.linear_multiply(0.45);
    visuals.selection.stroke = egui::Stroke::new(1.0, accent);
    visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(6);
    visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(6);
    visuals.widgets.active.corner_radius = egui::CornerRadius::same(6);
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

impl eframe::App for PresenceUiApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // Left sidebar navigation
        egui::Panel::left("sidebar")
            .resizable(false)
            .exact_size(180.0)
            .frame(egui::Frame::default().fill(egui::Color32::from_rgb(22, 25, 27)).inner_margin(14.0))
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("Discord Presence")
                        .size(16.0)
                        .strong()
                        .color(egui::Color32::from_rgb(61, 174, 233)),
                );
                ui.label(egui::RichText::new("Pure Rust Hub").size(11.0).weak());
                ui.add_space(16.0);

                if ui
                    .selectable_label(self.tab == Tab::Home, egui::RichText::new("  Home").size(14.0))
                    .clicked()
                {
                    self.active_preview = read_last_active(&self.log_path);
                    self.tab = Tab::Home;
                }
                ui.add_space(4.0);
                if ui
                    .selectable_label(self.tab == Tab::Settings, egui::RichText::new("  Settings").size(14.0))
                    .clicked()
                {
                    self.tab = Tab::Settings;
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    if ui.button("Open Folder").clicked() {
                        open_shell(&self.base_dir);
                    }
                    if ui.button("View Log").clicked() {
                        open_shell(&self.log_path);
                    }
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("Runs in System Tray").size(10.5).weak());
                });
            });

        // Main content area
        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(egui::Color32::from_rgb(27, 30, 32)).inner_margin(20.0))
            .show(ui, |ui| {
                match self.tab {
                    Tab::Home => self.render_home(ui),
                    Tab::Settings => self.render_settings(ui),
                }
            });

        // Suppress unused warning cleanly
        let _ = ctx;
    }
}

impl PresenceUiApp {
    fn render_home(&mut self, ui: &mut egui::Ui) {
        ui.heading("Home");
        ui.add_space(8.0);

        egui::Frame::group(ui.style())
            .fill(egui::Color32::from_rgb(35, 38, 41))
            .corner_radius(egui::CornerRadius::same(8))
            .inner_margin(14.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(egui::RichText::new("Current Discord Status").strong().size(13.0).color(egui::Color32::from_rgb(61, 174, 233)));
                ui.add_space(6.0);
                ui.label(egui::RichText::new(&self.active_preview).size(14.0));
                ui.add_space(8.0);
                if ui.button("Refresh").clicked() {
                    self.active_preview = read_last_active(&self.log_path);
                }
            });

        ui.add_space(16.0);
        ui.label(egui::RichText::new("Quick Toggles").strong().size(13.0));
        ui.add_space(6.0);

        let mut dirty = false;
        egui::Frame::group(ui.style())
            .fill(egui::Color32::from_rgb(35, 38, 41))
            .corner_radius(egui::CornerRadius::same(8))
            .inner_margin(14.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                for key in ["poe2", "youtube", "antigravity"] {
                    if let Some(app) = self.cfg.apps.get_mut(key) {
                        if ui.checkbox(&mut app.enabled, friendly_name(key)).changed() {
                            dirty = true;
                        }
                    }
                }
                for c in &mut self.cfg.custom_apps {
                    if ui.checkbox(&mut c.enabled, friendly_name(&c.id)).changed() {
                        dirty = true;
                    }
                }
            });
        if dirty {
            self.save_cfg();
        }
    }

    fn render_settings(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Settings");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(
                        egui::RichText::new("  Save & Apply  ")
                            .strong()
                            .color(egui::Color32::WHITE),
                    )
                    .clicked()
                {
                    self.save_cfg();
                }
                if !self.status_toast.is_empty() {
                    ui.label(
                        egui::RichText::new(&self.status_toast)
                            .size(12.0)
                            .color(egui::Color32::from_rgb(74, 222, 128)),
                    );
                }
            });
        });
        ui.add_space(8.0);

        egui::ScrollArea::vertical().show(ui, |ui| {
            // 1. General
            egui::Frame::group(ui.style())
                .fill(egui::Color32::from_rgb(35, 38, 41))
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(14.0)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(egui::RichText::new("General").strong().color(egui::Color32::from_rgb(61, 174, 233)));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Poll Interval (seconds):");
                        ui.add(egui::Slider::new(&mut self.cfg.poll_interval_seconds, 2..=15));
                    });
                });

            ui.add_space(12.0);

            // 2. Priority Order (Up / Down)
            egui::Frame::group(ui.style())
                .fill(egui::Color32::from_rgb(35, 38, 41))
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(14.0)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(egui::RichText::new("Priority Order (top shows first)").strong().color(egui::Color32::from_rgb(61, 174, 233)));
                    ui.add_space(6.0);

                    let len = self.cfg.priority.len();
                    let mut swap: Option<(usize, i32)> = None;
                    for (i, id) in self.cfg.priority.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(format!("{}. {}", i + 1, friendly_name(id)));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add_enabled(i + 1 < len, egui::Button::new("Down")).clicked() {
                                    swap = Some((i, 1));
                                }
                                if ui.add_enabled(i > 0, egui::Button::new("Up")).clicked() {
                                    swap = Some((i, -1));
                                }
                            });
                        });
                    }
                    if let Some((idx, dir)) = swap {
                        self.move_priority(idx, dir);
                    }
                });

            ui.add_space(12.0);

            // 3. Built-in Apps
            for key in ["poe2", "youtube", "antigravity"] {
                if let Some(app) = self.cfg.apps.get_mut(key) {
                    egui::Frame::group(ui.style())
                        .fill(egui::Color32::from_rgb(35, 38, 41))
                        .corner_radius(egui::CornerRadius::same(8))
                        .inner_margin(14.0)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut app.enabled, egui::RichText::new(friendly_name(key)).strong());
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    egui::ComboBox::from_id_salt(format!("type_{key}"))
                                        .selected_text(activity_type_label(app.activity_type))
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(&mut app.activity_type, 0, "Playing");
                                            ui.selectable_value(&mut app.activity_type, 2, "Listening");
                                            ui.selectable_value(&mut app.activity_type, 3, "Watching");
                                        });
                                    ui.label("Type:");
                                });
                            });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label("Client ID:");
                                ui.add(egui::TextEdit::singleline(&mut app.client_id).desired_width(240.0));
                            });
                            if key == "antigravity" {
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new("Animated GIF URLs:").size(11.5).weak());
                                for sk in ["typing", "thinking", "sleeping"] {
                                    let entry = app.state_images.entry(sk.to_string()).or_default();
                                    ui.horizontal(|ui| {
                                        ui.add_sized([68.0, 20.0], egui::Label::new(format!("{sk}:")));
                                        ui.add(egui::TextEdit::singleline(entry).desired_width(ui.available_width() - 8.0));
                                    });
                                }
                            }
                        });
                    ui.add_space(10.0);
                }
            }

            // 4. Custom Apps (Clip Studio Paint etc.)
            for c in &mut self.cfg.custom_apps {
                egui::Frame::group(ui.style())
                    .fill(egui::Color32::from_rgb(35, 38, 41))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(14.0)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut c.enabled, egui::RichText::new(friendly_name(&c.id)).strong());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                egui::ComboBox::from_id_salt(format!("ctype_{}", c.id))
                                    .selected_text(activity_type_label(c.activity_type))
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut c.activity_type, 0, "Playing");
                                        ui.selectable_value(&mut c.activity_type, 2, "Listening");
                                        ui.selectable_value(&mut c.activity_type, 3, "Watching");
                                    });
                                ui.label("Type:");
                            });
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("Client ID:");
                            ui.add(egui::TextEdit::singleline(&mut c.client_id).desired_width(240.0));
                        });
                        ui.horizontal(|ui| {
                            ui.label("Details:");
                            ui.add(egui::TextEdit::singleline(&mut c.details).desired_width(240.0));
                        });
                        ui.horizontal(|ui| {
                            ui.label("State:");
                            ui.add(egui::TextEdit::singleline(&mut c.state).desired_width(240.0));
                        });
                        ui.horizontal(|ui| {
                            ui.label("Image Key:");
                            ui.add(egui::TextEdit::singleline(&mut c.large_image_key).desired_width(180.0));
                        });
                    });
                ui.add_space(10.0);
            }
        });
    }
}

pub fn run_window(base_dir: PathBuf, cfg_path: PathBuf, log_path: PathBuf) {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([760.0, 560.0])
            .with_min_inner_size([620.0, 440.0])
            .with_title("Discord Presence RS"),
        ..Default::default()
    };
    let _ = eframe::run_native(
        "Discord Presence RS",
        options,
        Box::new(move |cc| Ok(Box::new(PresenceUiApp::new(cc, base_dir, cfg_path, log_path)))),
    );
}
