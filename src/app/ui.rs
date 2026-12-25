//! The main window.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, ColorImage, CornerRadius, Layout, RichText, Sense, Stroke, TextureHandle,
    TextureOptions, Ui, Vec2, ViewportCommand,
};
use ttpal::config::{DeviceConfig, Profile, Settings};
use ttpal::controller::{Controller, DeviceView};
use ttpal::devices::{DisplayShape, EncodedFrame};
use ttpal::media::transform::{Rotation, Scaling};
use ttpal::player::Status;
use ttpal::system;

use super::preview::Preview;
use super::shell::{self, Event, Shell};
use super::{autostart, icon, logging};

const BACKGROUND: Color32 = Color32::from_rgb(24, 27, 33);
const SIDEBAR: Color32 = Color32::from_rgb(18, 20, 25);
const SURFACE: Color32 = Color32::from_rgb(38, 42, 51);
const SURFACE_HOVER: Color32 = Color32::from_rgb(50, 56, 68);
const TEXT: Color32 = Color32::from_rgb(222, 226, 233);
const MUTED: Color32 = Color32::from_rgb(150, 157, 170);
const ACCENT: Color32 = Color32::from_rgb(34, 211, 238);
const GOOD: Color32 = Color32::from_rgb(74, 222, 128);
const WARNING: Color32 = Color32::from_rgb(251, 191, 36);
const ERROR: Color32 = Color32::from_rgb(248, 113, 113);

const PREVIEW_INTERVAL: Duration = Duration::from_millis(50);
const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "bmp", "gif", "webp"];
// Set these once the project owner has provided them.
const REPOSITORY_URL: Option<&str> = None;
const DONATION_URL: Option<&str> = None;

#[derive(Debug, Clone, PartialEq, Default)]
enum Page {
    /// The first display, until the user picks one.
    #[default]
    Start,
    Device(String),
    Settings,
    Diagnostics,
    About,
}

/// Survives closing the window to the tray.
#[derive(Default)]
pub struct UiState {
    page: Page,
    /// Unsaved changes by device ID.
    drafts: HashMap<String, DeviceConfig>,
    /// Set when the application should end rather than stay in the tray.
    pub exit: bool,
}

impl UiState {
    pub fn open_settings(&mut self) {
        self.page = Page::Settings;
    }
}

/// Results of file dialogs, which run on their own threads.
enum Picked {
    Media(String, PathBuf),
    Import(String, PathBuf),
    Export(Box<Profile>, PathBuf),
    Diagnostics(PathBuf),
}

/// Shows the window and returns when it has been closed.
pub fn show(
    controller: &Controller,
    shell: &Shell,
    events: &Receiver<Event>,
    state: &mut UiState,
) -> anyhow::Result<()> {
    let icon = egui::IconData {
        rgba: icon::pixels(),
        width: icon::SIZE,
        height: icon::SIZE,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TTPal")
            .with_inner_size([940.0, 640.0])
            .with_min_inner_size([760.0, 480.0])
            .with_icon(icon),
        ..Default::default()
    };
    let result = eframe::run_native(
        "TTPal",
        options,
        Box::new(|creation| {
            style(&creation.egui_ctx);
            shell.set_window(Some(creation.egui_ctx.clone()));
            Ok(Box::new(Window {
                controller,
                events,
                state,
                picked: channel(),
                preview: None,
                texture: None,
                rates: HashMap::new(),
                autostart: autostart::enabled(),
                usage: (Instant::now(), system::cpu_time(), 0.0),
            }))
        }),
    );
    shell.set_window(None);
    result.map_err(|e| anyhow::anyhow!("cannot open the window: {e}"))
}

fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.spacing.item_spacing = Vec2::new(8.0, 7.0);
        style.spacing.button_padding = Vec2::new(10.0, 5.0);
        style.spacing.slider_width = 150.0;
        let v = &mut style.visuals;
        v.panel_fill = BACKGROUND;
        v.window_fill = BACKGROUND;
        v.extreme_bg_color = SIDEBAR;
        v.override_text_color = Some(TEXT);
        v.hyperlink_color = ACCENT;
        v.selection.bg_fill = Color32::from_rgb(14, 90, 105);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.slider_trailing_fill = true;
        for (widget, fill) in [
            (&mut v.widgets.inactive, SURFACE),
            (&mut v.widgets.hovered, SURFACE_HOVER),
            (&mut v.widgets.active, SURFACE_HOVER),
            (&mut v.widgets.open, SURFACE),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.corner_radius = CornerRadius::same(5);
        }
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, SURFACE);
    });
}

struct Window<'a> {
    controller: &'a Controller,
    events: &'a Receiver<Event>,
    state: &'a mut UiState,
    picked: (Sender<Picked>, Receiver<Picked>),
    preview: Option<Preview>,
    /// The frame last uploaded to the GPU.
    texture: Option<(EncodedFrame, Rotation, TextureHandle)>,
    /// Frame counters for the measured rate, by device ID.
    rates: HashMap<String, (Instant, u64, f64)>,
    autostart: bool,
    /// Last sample time, CPU time at that point, and percent of one core.
    usage: (Instant, Duration, f64),
}

impl eframe::App for Window<'_> {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Open | Event::Settings => {
                    if event == Event::Settings {
                        self.state.open_settings();
                    }
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                Event::Exit => {
                    self.state.exit = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                other => shell::handle(other, self.controller),
            }
        }
        while let Ok(picked) = self.picked.1.try_recv() {
            self.picked(picked);
        }
        let settings = self.controller.settings();
        let (closing, minimized) = ctx.input(|i| {
            let viewport = i.viewport();
            (viewport.close_requested(), viewport.minimized == Some(true))
        });
        if minimized && settings.minimize_to_tray && !closing {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if closing && !minimized && !settings.close_to_tray {
            self.state.exit = true;
        }
        if minimized {
            self.preview = None;
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let devices = self.controller.devices();
        for device in &devices {
            self.measure(device);
        }
        if self.state.page == Page::Start
            && let Some(first) = devices.first()
        {
            self.state.page = Page::Device(first.id.clone());
        }

        egui::Panel::left("sidebar")
            .exact_size(210.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(14.0))
            .show(ui, |ui| self.sidebar(ui, &devices));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BACKGROUND).inner_margin(18.0))
            .show(ui, |ui| {
                self.banners(ui);
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| match self.state.page.clone() {
                        Page::Start => self.no_devices(ui),
                        Page::Device(id) => match devices.iter().find(|d| d.id == id) {
                            Some(device) => self.device(ui, device),
                            None => self.no_devices(ui),
                        },
                        Page::Settings => self.settings(ui),
                        Page::Diagnostics => self.diagnostics(ui, &devices),
                        Page::About => about(ui),
                    });
            });

        // Frequent repaints only while a moving picture is visible.
        let focused_wait = match self.state.page {
            Page::Device(_) => PREVIEW_INTERVAL,
            _ => Duration::from_millis(500),
        };
        ui.ctx().request_repaint_after(focused_wait);
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }
}

impl Window<'_> {
    fn sidebar(&mut self, ui: &mut Ui, devices: &[DeviceView]) {
        ui.label(RichText::new("TTPal").size(24.0).strong().color(ACCENT));
        ui.label(
            RichText::new("Your hardware. Your pixels.")
                .small()
                .color(MUTED),
        );
        ui.add_space(14.0);
        ui.label(RichText::new("DISPLAYS").small().color(MUTED));
        if devices.is_empty() {
            ui.label(RichText::new("None found").color(MUTED));
        }
        for device in devices {
            let page = Page::Device(device.id.clone());
            let selected = self.state.page == page;
            let (color, text) = self.connection(&device.status);
            let response = nav(ui, selected, short_name(device), Some(color));
            if response.on_hover_text(text).clicked() {
                self.state.page = page;
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            for (page, name) in [
                (Page::About, "About"),
                (Page::Diagnostics, "Diagnostics"),
                (Page::Settings, "Settings"),
            ] {
                if nav(ui, self.state.page == page, name, None).clicked() {
                    self.state.page = page;
                }
            }
        });
    }

    fn connection(&self, status: &Status) -> (Color32, &'static str) {
        if status.connected {
            (GOOD, "Connected")
        } else if self.controller.vendor_running() {
            (WARNING, "In use by TT RGB PLUS")
        } else {
            (ERROR, "Disconnected")
        }
    }

    fn banners(&mut self, ui: &mut Ui) {
        if self.controller.vendor_running() {
            banner(
                ui,
                WARNING,
                "TT RGB PLUS is running and controls the same displays. Close it to continue; \
                 TTPal connects by itself.",
                false,
            );
        }
        if let Some(notice) = self.controller.notice()
            && banner(ui, ERROR, &notice, true)
        {
            self.controller.set_notice(None);
        }
    }

    fn no_devices(&mut self, ui: &mut Ui) {
        ui.heading("No supported display found");
        ui.label(
            RichText::new("TTPal supports the Thermaltake LCDs 264A:233C and 264A:233D.")
                .color(MUTED),
        );
        if ui.button("Rescan").clicked() {
            self.controller.rescan();
        }
    }

    fn device(&mut self, ui: &mut Ui, device: &DeviceView) {
        let saved = &device.config;
        let mut draft = self
            .state
            .drafts
            .remove(&device.id)
            .unwrap_or(saved.clone());

        let dropped = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
        if let Some(path) = dropped {
            draft.profile.media = Some(path);
        }

        ui.horizontal(|ui| {
            ui.heading(device.name);
            let caps = device.capabilities;
            ui.label(RichText::new(format!("{} x {}", caps.width, caps.height)).color(MUTED));
            let (color, text) = self.connection(&device.status);
            ui.label(RichText::new(text).color(color));
        });
        ui.add_space(6.0);

        let changed = draft != *saved;
        let status = self.preview_status(device, &draft, changed);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(300.0);
                self.picture(ui, device, &mut draft, &status, changed);
                self.playback(ui, device, &mut draft, changed);
            });
            ui.add_space(16.0);
            ui.vertical(|ui| {
                self.media_controls(ui, device, &mut draft.profile);
                picture_controls(ui, &mut draft.profile);
                playback_options(ui, device, &mut draft.profile);
                orientation_controls(ui, &mut draft.orientation);
            });
        });

        if draft != *saved {
            self.state.drafts.insert(device.id.clone(), draft);
        }
    }

    /// The preview player's status while there are unsaved changes, otherwise
    /// the display's.
    fn preview_status(
        &mut self,
        device: &DeviceView,
        draft: &DeviceConfig,
        changed: bool,
    ) -> Status {
        if !changed {
            self.preview = None;
            return device.status.clone();
        }
        let cache = self.controller.settings().cache_mb;
        if self.preview.as_ref().is_none_or(|p| !p.is_for(&device.id)) {
            self.preview = Preview::start(&device.id, device.capabilities, draft, cache).ok();
        }
        self.preview.as_mut().map_or_else(Status::default, |p| {
            p.update(draft, cache);
            p.status()
        })
    }

    fn picture(
        &mut self,
        ui: &mut Ui,
        device: &DeviceView,
        draft: &mut DeviceConfig,
        status: &Status,
        changed: bool,
    ) {
        let caps = device.capabilities;
        let (width, height) = caps.visible_size(draft.orientation);
        let scale = 300.0 / width.max(height) as f32;
        let size = Vec2::new(width as f32, height as f32) * scale;
        let radius = match caps.shape {
            DisplayShape::Circle => CornerRadius::same((size.x / 2.0).min(255.0) as u8),
            DisplayShape::Rectangle => CornerRadius::same(4),
        };
        let (rect, response) = ui.allocate_exact_size(size, Sense::drag());
        crop_with_mouse(ui, &response, &mut draft.profile.transform.scaling, scale);
        ui.painter().rect_filled(rect, radius, Color32::BLACK);
        if let Some(frame) = &status.frame {
            self.upload(ui.ctx(), frame, draft.orientation);
            if let Some((_, _, texture)) = &self.texture {
                egui::Image::new((texture.id(), size))
                    .corner_radius(radius)
                    .paint_at(ui, rect);
            }
        } else {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "No picture",
                egui::FontId::proportional(14.0),
                MUTED,
            );
        }
        let outline = if changed { WARNING } else { SURFACE_HOVER };
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.5, outline),
            egui::StrokeKind::Outside,
        );
        ui.add_space(4.0);
        if changed {
            ui.label(RichText::new("Preview only, not applied yet").color(WARNING));
        } else {
            let rate = self.rates.get(&device.id).map_or(0.0, |r| r.2);
            let text = match (&status.playing, status.paused) {
                (None, _) => "Stopped".into(),
                (Some(_), true) => "Paused".into(),
                (Some(_), false) => format!("On the display, {rate:.0} frames sent per second"),
            };
            ui.label(RichText::new(text).color(MUTED));
        }
        for error in [&status.media_error, &status.device_error]
            .into_iter()
            .flatten()
        {
            ui.colored_label(ERROR, error);
        }
    }

    /// Turns the frame back, so the preview shows what the viewer sees.
    fn upload(&mut self, ctx: &egui::Context, frame: &EncodedFrame, orientation: Rotation) {
        if let Some((current, turned, _)) = &self.texture
            && *turned == orientation
            && Arc::ptr_eq(&current.jpeg, &frame.jpeg)
        {
            return;
        }
        let Ok(picture) = image::load_from_memory(&frame.jpeg) else {
            return;
        };
        let picture = orientation.inverse().apply(picture.into_rgb8());
        let size = [picture.width() as usize, picture.height() as usize];
        let pixels = ColorImage::from_rgb(size, &picture);
        match &mut self.texture {
            Some((current, turned, texture)) => {
                texture.set(pixels, TextureOptions::LINEAR);
                *current = frame.clone();
                *turned = orientation;
            }
            empty => {
                let texture = ctx.load_texture("preview", pixels, TextureOptions::LINEAR);
                *empty = Some((frame.clone(), orientation, texture));
            }
        }
    }

    fn playback(
        &mut self,
        ui: &mut Ui,
        device: &DeviceView,
        draft: &mut DeviceConfig,
        changed: bool,
    ) {
        let status = &device.status;
        ui.horizontal(|ui| {
            let playing = status.playing.is_some();
            let playable = device.config.profile.media.is_some() && status.connected;
            if playing && !status.paused {
                if ui.button("Pause").clicked() {
                    self.controller.set_paused(&device.id, true);
                }
            } else if ui
                .add_enabled(playable, egui::Button::new("Play"))
                .clicked()
            {
                if playing {
                    self.controller.set_paused(&device.id, false);
                } else {
                    self.controller.restore(&device.id);
                }
            }
            if ui
                .add_enabled(playing, egui::Button::new("Stop"))
                .on_hover_text("The display returns to its own screen")
                .clicked()
            {
                self.controller.stop(&device.id);
            }
        });
        ui.horizontal(|ui| {
            let apply = RichText::new("Apply and save").color(SIDEBAR).strong();
            let button = egui::Button::new(apply).fill(ACCENT);
            if ui.add_enabled(changed, button).clicked() {
                self.controller.apply(&device.id, draft.clone());
            }
            if ui
                .add_enabled(changed, egui::Button::new("Discard changes"))
                .clicked()
            {
                *draft = device.config.clone();
            }
        });
    }

    fn media_controls(&mut self, ui: &mut Ui, device: &DeviceView, draft: &mut Profile) {
        section(ui, "Media");
        let name = draft
            .media
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        ui.add(egui::Label::new(name.as_deref().unwrap_or("No file selected")).truncate());
        ui.horizontal(|ui| {
            if ui
                .button("Open file...")
                .on_hover_text("PNG, JPEG, BMP, GIF or WebP. You can also drop a file here.")
                .clicked()
            {
                let id = device.id.clone();
                self.pick(ui.ctx(), move || {
                    let dialog = rfd::FileDialog::new().add_filter("Pictures", EXTENSIONS);
                    Some(Picked::Media(id, dialog.pick_file()?))
                });
            }
            ui.menu_button("Profile", |ui| {
                if ui.button("Import...").clicked() {
                    let id = device.id.clone();
                    self.pick(ui.ctx(), move || {
                        let dialog = rfd::FileDialog::new().add_filter("TTPal profile", &["json"]);
                        Some(Picked::Import(id, dialog.pick_file()?))
                    });
                    ui.close();
                }
                if ui.button("Export...").clicked() {
                    let profile = Box::new(draft.clone());
                    self.pick(ui.ctx(), move || {
                        let dialog = rfd::FileDialog::new()
                            .add_filter("TTPal profile", &["json"])
                            .set_file_name("ttpal-profile.json");
                        Some(Picked::Export(profile, dialog.save_file()?))
                    });
                    ui.close();
                }
                if ui.button("Reset to defaults").clicked() {
                    *draft = Profile {
                        max_fps: self.controller.settings().default_fps,
                        ..Default::default()
                    };
                    ui.close();
                }
            });
        });
    }

    fn pick(&self, ctx: &egui::Context, dialog: impl FnOnce() -> Option<Picked> + Send + 'static) {
        let (sender, ctx) = (self.picked.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            if let Some(picked) = dialog() {
                let _ = sender.send(picked);
                ctx.request_repaint();
            }
        });
    }

    fn picked(&mut self, picked: Picked) {
        let result = match picked {
            Picked::Media(id, path) => {
                let saved = self.controller.devices().into_iter().find(|d| d.id == id);
                if let Some(device) = saved {
                    let draft = self.state.drafts.entry(id).or_insert(device.config);
                    draft.profile.media = Some(path);
                }
                return;
            }
            Picked::Import(id, path) => Profile::import(&path)
                .map(|profile| {
                    let saved = self.controller.devices().into_iter().find(|d| d.id == id);
                    if let Some(device) = saved {
                        let draft = self.state.drafts.entry(id).or_insert(device.config);
                        draft.profile = profile;
                    }
                })
                .map_err(|e| format!("Cannot import the profile: {e}")),
            Picked::Export(profile, path) => profile
                .export(&path)
                .map_err(|e| format!("Cannot export the profile: {e}")),
            Picked::Diagnostics(path) => {
                let report = self.report(&self.controller.devices());
                std::fs::write(path, report).map_err(|e| format!("Cannot save the report: {e}"))
            }
        };
        if let Err(e) = result {
            self.controller.set_notice(Some(e));
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        let before = self.controller.settings();
        let mut s = before.clone();
        ui.heading("Settings");
        section(ui, "Window");
        let mut autostart = self.autostart;
        if ui
            .checkbox(&mut autostart, "Launch with Windows (in the tray)")
            .changed()
        {
            match autostart::set(autostart) {
                Ok(()) => self.autostart = autostart,
                Err(e) => self
                    .controller
                    .set_notice(Some(format!("Cannot change automatic start: {e}"))),
            }
        }
        ui.checkbox(&mut s.start_minimized, "Start in the tray");
        ui.checkbox(&mut s.minimize_to_tray, "Minimize to the tray");
        ui.checkbox(&mut s.close_to_tray, "Keep running in the tray when closed");
        section(ui, "Displays");
        ui.checkbox(&mut s.auto_reconnect, "Reconnect displays automatically");
        egui::Grid::new("numbers").show(ui, |ui| {
            ui.label("FPS limit for new displays");
            ui.add(egui::Slider::new(&mut s.default_fps, 1..=60));
            ui.end_row();
            ui.label("Animation cache per display");
            ui.add(egui::Slider::new(&mut s.cache_mb, 0..=64).suffix(" MB"))
                .on_hover_text(
                    "Longer animations are decoded again on every pass, which uses more CPU. \
                     Takes effect when media is started.",
                );
            ui.end_row();
            ui.label("Log level");
            egui::ComboBox::from_id_salt("log")
                .selected_text(s.log_level.to_string())
                .show_ui(ui, |ui| {
                    for level in log::LevelFilter::iter() {
                        ui.selectable_value(&mut s.log_level, level, level.to_string());
                    }
                });
            ui.end_row();
        });
        ui.add_space(10.0);
        if ui
            .button("Restore default settings")
            .on_hover_text("Display profiles are kept")
            .clicked()
        {
            s = Settings::default();
        }
        if s != before {
            log::set_max_level(s.log_level);
            self.controller.set_settings(s);
        }
    }

    fn diagnostics(&mut self, ui: &mut Ui, devices: &[DeviceView]) {
        ui.heading("Diagnostics");
        ui.horizontal(|ui| {
            if ui.button("Rescan displays").clicked() {
                self.controller.rescan();
            }
            if ui
                .button("Save report...")
                .on_hover_text("Saved on this computer only. Nothing is uploaded.")
                .clicked()
            {
                self.pick(ui.ctx(), || {
                    let dialog = rfd::FileDialog::new()
                        .add_filter("Text", &["txt"])
                        .set_file_name("ttpal-diagnostics.txt");
                    Some(Picked::Diagnostics(dialog.save_file()?))
                });
            }
        });
        let (at, cpu, _) = self.usage;
        if at.elapsed() > Duration::from_secs(2) {
            let now = system::cpu_time();
            let busy = (now - cpu).as_secs_f64() / at.elapsed().as_secs_f64() * 100.0;
            self.usage = (Instant::now(), now, busy);
        }
        ui.add(
            egui::Label::new(RichText::new(self.report(devices)).monospace().size(12.0))
                .wrap_mode(egui::TextWrapMode::Extend),
        );
    }

    /// Text without media names, serial numbers or the user's folder.
    fn report(&self, devices: &[DeviceView]) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        let _ = writeln!(out, "TTPal {}", env!("CARGO_PKG_VERSION"));
        let _ = writeln!(out, "Windows {}", windows_version());
        let _ = writeln!(
            out,
            "CPU {:.1}% of one core, working set {:.1} MB",
            self.usage.2,
            system::working_set() as f64 / 1e6
        );
        let _ = writeln!(
            out,
            "TT RGB PLUS running: {}",
            self.controller.vendor_running()
        );
        for (index, device) in devices.iter().enumerate() {
            let (caps, s) = (device.capabilities, &device.status);
            let rate = self.rates.get(&device.id).map_or(0.0, |r| r.2);
            let model = device.id.split('-').next().unwrap_or_default();
            let _ = writeln!(
                out,
                "\nDisplay {}: {} (264a:{model}), {}x{}, {:?}\n  connected {}, playing {}, paused {}\n  \
                 {rate:.1} FPS, sent {}, skipped {}, unanswered {}\n  cache {:.1} MB, complete {}\n  \
                 device error: {}\n  media error: {}",
                index + 1,
                device.name,
                caps.width,
                caps.height,
                caps.shape,
                s.connected,
                s.playing.is_some(),
                s.paused,
                s.sent,
                s.skipped,
                s.unanswered,
                s.cached_bytes as f64 / 1e6,
                s.fully_cached,
                s.device_error.as_deref().unwrap_or("none"),
                s.media_error.as_deref().unwrap_or("none"),
            );
        }
        let _ = writeln!(out, "\nRecent log:\n{}", logging::recent(40));
        for device in devices {
            if let Some((_, serial)) = device.id.split_once('-') {
                out = out.replace(serial, "(serial)");
            }
        }
        if let Some(home) = std::env::var_os("USERPROFILE") {
            out = out.replace(&*home.to_string_lossy(), "%USERPROFILE%");
        }
        out
    }

    fn measure(&mut self, device: &DeviceView) {
        let sent = device.status.sent;
        let entry = self
            .rates
            .entry(device.id.clone())
            .or_insert((Instant::now(), sent, 0.0));
        let elapsed = entry.0.elapsed().as_secs_f64();
        if elapsed >= 1.0 {
            let rate = sent.saturating_sub(entry.1) as f64 / elapsed;
            *entry = (Instant::now(), sent, rate);
        }
    }
}

fn short_name(device: &DeviceView) -> &'static str {
    device
        .name
        .strip_prefix("Thermaltake ")
        .unwrap_or(device.name)
}

fn nav(ui: &mut Ui, selected: bool, text: &str, dot: Option<Color32>) -> egui::Response {
    let color = if selected { ACCENT } else { TEXT };
    let mut job = egui::text::LayoutJob::default();
    let format = |color| egui::TextFormat::simple(egui::FontId::proportional(14.0), color);
    if let Some(dot) = dot {
        job.append("\u{25CF}  ", 0.0, format(dot));
    }
    job.append(text, 0.0, format(color));
    let fill = if selected { SURFACE } else { SIDEBAR };
    ui.add(
        egui::Button::new(job)
            .fill(fill)
            .min_size(Vec2::new(ui.available_width(), 30.0))
            .right_text(""),
    )
}

/// Returns whether the message was dismissed.
fn banner(ui: &mut Ui, color: Color32, text: &str, dismissible: bool) -> bool {
    let mut dismissed = false;
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, color))
        .corner_radius(5)
        .inner_margin(10.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.colored_label(color, text);
            dismissed = dismissible && ui.small_button("Dismiss").clicked();
        });
    ui.add_space(8.0);
    dismissed
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(title).strong().color(ACCENT));
}

/// Dragging the preview moves the picture, the wheel zooms.
fn crop_with_mouse(ui: &Ui, response: &egui::Response, scaling: &mut Scaling, preview_scale: f32) {
    let response = response
        .clone()
        .on_hover_cursor(egui::CursorIcon::Grab)
        .on_hover_text("Drag to move the picture, use the mouse wheel to zoom");
    let drag = response.drag_delta() / preview_scale;
    let wheel = if response.hovered() {
        // Taken, so that the page does not scroll as well.
        ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta).y)
    } else {
        0.0
    };
    if drag == Vec2::ZERO && wheel == 0.0 {
        return;
    }
    let (old, x, y) = match *scaling {
        Scaling::Manual { scale, x, y } => (scale, x, y),
        _ => (1.0, 0.0, 0.0),
    };
    let scale = (old * f64::from(wheel / 400.0).exp()).clamp(0.05, 20.0);
    // Zooming keeps the middle of the display in place.
    let zoom = scale / old;
    *scaling = Scaling::Manual {
        scale,
        x: x * zoom + f64::from(drag.x),
        y: y * zoom + f64::from(drag.y),
    };
}

fn orientation_controls(ui: &mut Ui, orientation: &mut Rotation) {
    section(ui, "How the display is mounted");
    ui.horizontal(|ui| {
        rotation_buttons(ui, orientation);
    })
    .response
    .on_hover_text(
        "If pictures appear upside down or sideways on the hardware, turn them here. \
         The preview always shows what you should see.",
    );
}

fn rotation_buttons(ui: &mut Ui, rotation: &mut Rotation) {
    for (value, name) in [
        (Rotation::R0, "0°"),
        (Rotation::R90, "90°"),
        (Rotation::R180, "180°"),
        (Rotation::R270, "270°"),
    ] {
        ui.selectable_value(rotation, value, name);
    }
}

fn picture_controls(ui: &mut Ui, draft: &mut Profile) {
    section(ui, "Picture");
    let t = &mut draft.transform;
    ui.horizontal_wrapped(|ui| {
        for (scaling, name) in [
            (Scaling::Fit, "Fit"),
            (Scaling::Fill, "Fill"),
            (Scaling::Stretch, "Stretch"),
            (Scaling::CenterCrop, "Original size"),
        ] {
            ui.selectable_value(&mut t.scaling, scaling, name);
        }
        let manual = matches!(t.scaling, Scaling::Manual { .. });
        if ui.selectable_label(manual, "Custom crop").clicked() && !manual {
            t.scaling = Scaling::Manual {
                scale: 1.0,
                x: 0.0,
                y: 0.0,
            };
        }
    });
    if let Scaling::Manual { scale, x, y } = &mut t.scaling {
        ui.horizontal(|ui| {
            ui.label("Zoom");
            ui.add(egui::DragValue::new(scale).range(0.05..=20.0).speed(0.01));
            ui.label("X");
            ui.add(egui::DragValue::new(x).range(-2000.0..=2000.0));
            ui.label("Y");
            ui.add(egui::DragValue::new(y).range(-2000.0..=2000.0));
        });
    }
    ui.horizontal(|ui| {
        ui.label("Rotation");
        rotation_buttons(ui, &mut t.rotation);
    });
    ui.horizontal(|ui| {
        ui.checkbox(&mut t.flip_horizontal, "Flip horizontally");
        ui.checkbox(&mut t.flip_vertical, "Flip vertically");
    });
    ui.horizontal(|ui| {
        ui.label("Background");
        ui.color_edit_button_srgb(&mut t.background);
        ui.label("JPEG quality");
        ui.add(egui::Slider::new(&mut draft.quality, 30..=100));
    });
}

fn playback_options(ui: &mut Ui, device: &DeviceView, draft: &mut Profile) {
    section(ui, "Playback");
    egui::Grid::new("playback").show(ui, |ui| {
        ui.label("FPS limit");
        ui.add(egui::Slider::new(&mut draft.max_fps, 1..=60))
            .on_hover_text(
                "An upper limit: slower animations keep their own speed. The round display \
                 accepts about 34 frames per second at most.",
            );
        ui.end_row();
        ui.label("Speed");
        ui.add(
            egui::Slider::new(&mut draft.speed, 0.1..=4.0)
                .suffix("x")
                .max_decimals(2),
        );
        ui.end_row();
        if device.capabilities.brightness {
            let mut custom = draft.brightness.is_some();
            ui.checkbox(&mut custom, "Set brightness");
            let mut percent = draft.brightness.unwrap_or(100);
            ui.add_enabled(custom, egui::Slider::new(&mut percent, 0..=100).suffix("%"));
            draft.brightness = custom.then_some(percent);
            ui.end_row();
        }
    });
    ui.checkbox(&mut draft.looping, "Repeat");
}

fn about(ui: &mut Ui) {
    ui.heading("TTPal");
    ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
    ui.label("A lightweight, open-source LCD controller for Thermaltake devices.");
    section(ui, "Project");
    match REPOSITORY_URL {
        Some(url) => {
            ui.hyperlink_to("GitHub repository", url);
            ui.hyperlink_to("Report an issue", format!("{url}/issues"));
        }
        None => {
            ui.label(RichText::new("GitHub repository: not published yet").color(MUTED));
        }
    }
    match DONATION_URL {
        Some(url) => {
            ui.hyperlink_to("Support on Ko-fi", url);
        }
        None => {
            ui.label(RichText::new("Ko-fi: not set up yet").color(MUTED));
        }
    }
    section(ui, "License");
    ui.collapsing("MIT License", |ui| {
        ui.label(include_str!("../../LICENSE"));
    });
    ui.collapsing("Third-party notices", |ui| {
        ui.label(include_str!("../../THIRD_PARTY_NOTICES.md"));
    });
    section(ui, "Disclaimer");
    ui.label(
        "TTPal is an independent, unofficial open-source project. It is not affiliated with, \
         endorsed by, or sponsored by Thermaltake. Thermaltake and related product names belong \
         to their respective owners.",
    );
}

fn windows_version() -> String {
    windows_registry::LOCAL_MACHINE
        .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|key| key.get_string("CurrentBuildNumber"))
        .map_or("unknown".into(), |build| format!("build {build}"))
}
