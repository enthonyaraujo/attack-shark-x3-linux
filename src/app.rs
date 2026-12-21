//! Main eframe application coordinating GUI and device communication.

use eframe::egui::{self, Color32, Pos2, Rect, Vec2};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

mod confirmation;

use confirmation::WriteRequest;

use crate::config::{exchange::Transfer, AppConfig};
use crate::device::{sync::ReceiverSync, ConnectionType, DeviceManager, MouseSettings};
use crate::gui::{file_dialog::FileDialog, profiles_panel::ProfileChange, *};
use crate::permissions::PermissionSetup;
use crate::profiles::Profile;
use crate::protocol::{build_buttons_report, ApplyBurst, DeviceMacro, LEN_REPORT_BUTTONS};
use crate::tray::{AttackSharkTray, TrayEvent, TrayService};
use crate::window::WindowState;

// Compare the encoded reports so rounding to supported values is consistent.
// A button mapping is readable, but the macro sequence itself is not.
enum Verification {
    Settings(ApplyBurst, bool),
    Buttons([u8; LEN_REPORT_BUTTONS]),
}

impl Verification {
    fn check(&self, settings: &MouseSettings) -> &'static str {
        match self {
            Self::Settings(expected, uploaded_macros) => {
                let actual = ApplyBurst::build(
                    &settings.sensor,
                    &settings.power,
                    settings.polling_rate,
                    &settings.buttons,
                );
                if actual.as_ref().is_ok_and(|data| data == expected) {
                    if *uploaded_macros {
                        "Mouse settings verified. Macro sequences unverified."
                    } else {
                        "Mouse settings verified."
                    }
                } else {
                    "Mouse settings differ from the values sent. Check the mouse before retrying."
                }
            }
            Self::Buttons(expected) => {
                if build_buttons_report(&settings.buttons)
                    .as_ref()
                    .is_ok_and(|data| data == expected)
                {
                    "Button mapping verified. Macro sequence unverified."
                } else {
                    "Button mapping differs from the values sent. Macro sequence unverified."
                }
            }
        }
    }
}

pub struct AttackSharkApp {
    config: AppConfig,
    save_pending: bool,
    save_error: Option<String>,
    incomplete_upload: bool,
    device: DeviceManager,
    receiver_sync: ReceiverSync,
    connection_id: Option<u64>,
    confirmation: Option<WriteRequest>,
    verification: Option<Verification>,
    buttons_panel: ButtonsPanel,
    profiles_panel: ProfilesPanel,
    mouse_view: MouseView,
    dpi_panel: DpiPanel,
    perf_panel: PerfPanel,
    macro_dialog: MacroDialog,
    file_dialog: Option<FileDialog>,

    logo_texture: Option<egui::TextureHandle>,
    last_poll_time: Instant,
    status_message: Option<(String, Instant)>,

    tray: Option<TrayService>,
    tray_rx: Receiver<TrayEvent>,
    window: WindowState,
    permissions: PermissionSetup,
}

impl AttackSharkApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        theme::apply_theme(&cc.egui_ctx);
        let config = AppConfig::load();
        let mut device = DeviceManager::new();
        device.refresh_connection();

        let (tray_tx, tray_rx) = channel();
        let tray = AttackSharkTray::spawn_service(tray_tx, cc.egui_ctx.clone());

        Self::from_parts(config, device, tray, tray_rx)
    }

    fn from_parts(
        config: AppConfig,
        device: DeviceManager,
        tray: Option<TrayService>,
        tray_rx: Receiver<TrayEvent>,
    ) -> Self {
        let app = Self {
            config,
            save_pending: false,
            save_error: None,
            incomplete_upload: false,
            connection_id: device.connection_id(),
            confirmation: None,
            verification: None,
            device,
            receiver_sync: ReceiverSync::default(),
            buttons_panel: ButtonsPanel::default(),
            profiles_panel: ProfilesPanel::default(),
            mouse_view: MouseView::default(),
            dpi_panel: DpiPanel::default(),
            perf_panel: PerfPanel::default(),
            macro_dialog: MacroDialog::default(),
            file_dialog: None,
            logo_texture: None,
            last_poll_time: Instant::now(),
            status_message: Some(("Ready".into(), Instant::now())),
            tray,
            tray_rx,
            window: WindowState::default(),
            permissions: PermissionSetup::default(),
        };
        app.sync_tray_state();
        app
    }

    fn sync_tray_state(&self) {
        if let Some(ref tray) = self.tray {
            let status = self.device.connection_type.label().to_string();
            let battery = if self.device.connection_type == ConnectionType::WiredUsb {
                "Charging...".to_string()
            } else {
                self.device
                    .battery_status
                    .as_ref()
                    .map(|b| {
                        if b.is_sleeping {
                            format!("{}% (Sleep)", b.percentage)
                        } else {
                            format!("{}%", b.percentage)
                        }
                    })
                    .unwrap_or_default()
            };
            let visible = self.window.visible;
            let _ = tray.handle.update(|tray| {
                tray.status_text = status;
                tray.battery_text = battery;
                tray.is_visible = visible;
            });
        }
    }

    fn ensure_logo(&mut self, ctx: &egui::Context) -> Option<&egui::TextureHandle> {
        if self.logo_texture.is_none() {
            let bytes = include_bytes!("../assets/images/attack_shark_logo.png");
            if let Ok(color_img) = load_color_image_from_bytes(bytes) {
                self.logo_texture = Some(ctx.load_texture(
                    "attack_shark_logo_header",
                    color_img,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        self.logo_texture.as_ref()
    }

    fn set_status(&mut self, text: impl Into<String>) {
        self.status_message = Some((text.into(), Instant::now()));
    }

    fn reset_editors(&mut self) {
        self.confirmation = None;
        self.buttons_panel = ButtonsPanel::default();
        self.file_dialog = None;
        self.macro_dialog.cancel_recording();
        self.dpi_panel.text_buffers.clear();
        self.profiles_panel.editing_name = None;
    }

    fn reading_mouse(&self) -> bool {
        self.receiver_sync.busy() || self.verification.is_some()
    }

    fn finish_read(&mut self, result: anyhow::Result<MouseSettings>) {
        let verification = self.verification.take();
        match result {
            Ok(settings) => {
                if let Some(check) = verification {
                    self.set_status(check.check(&settings));
                    // Keep an explicitly selected local profile local. Refresh the
                    // live view from the device without dropping unrelated DPI edits.
                    if let Some(live) = &mut self.config.profiles.mouse {
                        if live.sensor.dpi_stages != settings.sensor.dpi_stages
                            || live.sensor.active_stage != settings.sensor.active_stage
                            || live.sensor.enabled_mask != settings.sensor.enabled_mask
                            || live.sensor.colors != settings.sensor.colors
                        {
                            self.dpi_panel.text_buffers.clear();
                        }
                        // Only carry our own uploads through verification on
                        // the same connection. A fresh read has no sequences.
                        let bindings = std::mem::take(&mut live.macro_bindings);
                        self.config.profiles.show_mouse(settings);
                        let refreshed = self.config.profiles.active_profile_mut();
                        refreshed.macro_bindings = bindings;
                        refreshed.discard_unmapped_macros();
                    }
                } else {
                    self.config.profiles.show_mouse(settings);
                    self.reset_editors();
                    self.set_status("Loaded settings from the mouse.");
                }
            }
            Err(error) => {
                tracing::warn!("Mouse readback unavailable: {error:#}");
                if self.config.profiles.mouse.take().is_some() {
                    self.reset_editors();
                }
                if verification.is_some() {
                    self.set_status("Changes sent but unverified. Read the mouse before retrying.");
                } else {
                    self.status_message = None;
                }
            }
        }
    }

    fn sync_mouse_settings(&mut self, ctx: &egui::Context) {
        let target = self
            .device
            .readback_target()
            .filter(|_| self.config.auto_connect);
        let can_read = target.is_some();
        let sleeping = self.device.battery_status.is_some_and(|b| b.is_sleeping);
        let reconnected = self.connection_id != self.device.connection_id();
        if reconnected {
            self.connection_id = self.device.connection_id();
            // Invalidate even a pending read if the kernel reused the same path.
            self.receiver_sync.observe(None, false);
        }
        if self.receiver_sync.observe(target, sleeping) || reconnected {
            if self.verification.take().is_some() {
                self.set_status("Connection changed. Previous changes are unverified.");
            }
            self.config.profiles.mouse = None;
            self.reset_editors();
        }
        if sleeping || !self.window.visible {
            self.confirmation = None;
        }
        if let Some(result) = self.receiver_sync.poll() {
            self.finish_read(result);
        }
        let mut retry = false;
        let mut apply_profile = false;
        if self.config.profiles.mouse.is_none() && !self.reading_mouse() {
            let draft = self
                .dpi_panel
                .has_draft(&self.config.profiles.active_profile().sensor);
            egui::TopBottomPanel::bottom("local_settings").show(ctx, |ui| {
                if self.confirmation.is_some() || self.editor_open() {
                    ui.disable();
                }
                ui.horizontal_wrapped(|ui| {
                    ui.strong("Local profile");
                    if sleeping {
                        ui.label("Mouse asleep. Move it to wake it. Edits stay local.");
                    } else if self.receiver_sync.failed {
                        ui.label(
                            "Could not read mouse settings. Move the mouse and retry. Edits stay local.",
                        );
                    } else {
                        ui.label("Edits stay on this computer until you apply the profile.");
                    }
                    if can_read {
                        retry = ui
                            .add_enabled(!sleeping, egui::Button::new("Read mouse"))
                            .clicked();
                    }
                    apply_profile = ui
                        .add_enabled(
                            self.connection_id.is_some() && !sleeping && !draft,
                            egui::Button::new("Apply profile…"),
                        )
                        .clicked();
                    if draft {
                        ui.label("Save DPI before applying the profile.");
                    }
                });
            });
        }
        if self.confirmation.is_none() && !self.editor_open() {
            self.receiver_sync
                .start(ctx, retry || self.verification.is_some());
            if apply_profile && !self.receiver_sync.busy() {
                self.confirmation = Some(WriteRequest::Profile);
            }
        }
        if self.reading_mouse() {
            egui::TopBottomPanel::bottom("reading_mouse").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(if sleeping {
                        "Mouse asleep. Move it to resume reading."
                    } else if self.verification.is_some() {
                        "Verifying changes on the mouse…"
                    } else {
                        "Reading mouse settings… Move the mouse to keep it active."
                    });
                });
            });
        }
    }

    // Only a validated, transient snapshot is eligible for a direct edit.
    // A failed, disabled or unsupported read leaves the local profile offline.
    fn apply_current_configuration(&mut self) {
        self.config
            .profiles
            .active_profile_mut()
            .discard_unmapped_macros();
        if self.config.profiles.mouse.is_some() {
            self.send_request(WriteRequest::Profile);
        } else {
            self.save_pending = true;
        }
    }

    fn request_macro(&mut self, macro_idx: usize, button: usize) {
        let Some(item) = self.config.macros.get(macro_idx) else {
            return;
        };
        let request = WriteRequest::Macro {
            button,
            item: item.to_device_macro(),
        };
        if self.config.profiles.mouse.is_some() {
            self.send_request(request);
        } else if self.connection_id.is_some()
            && !self.device.battery_status.is_some_and(|b| b.is_sleeping)
        {
            self.confirmation = Some(request);
        } else {
            self.set_status("Connect or wake the mouse to upload a macro.");
        }
    }

    fn confirm_write(&mut self, accepted: bool) {
        if let Some(request) = self.confirmation.take() {
            if accepted {
                self.send_request(request);
            }
        }
    }

    fn write_macro(
        &mut self,
        id: u64,
        button: usize,
        item: DeviceMacro,
    ) -> anyhow::Result<(String, Verification)> {
        let local = self.config.profiles.mouse.is_none();
        let active = self.config.profiles.active_profile();
        let next = active.with_macro(button, &item)?;
        if local {
            // 0x08 replaces every assignment. Check every sequence before
            // sending even the first report for the requested button.
            next.check_upload()?;
        }
        let mut buttons = active.buttons.clone();
        let result = self
            .device
            .assign_macro_for(&mut buttons, button, &item, Some(id))
            .and_then(|mapping| {
                // A live edit must leave unrelated, device-only blocks alone.
                if local {
                    self.device
                        .upload_bindings_for(&next.macro_bindings, Some(button), id)?;
                }
                Ok(mapping)
            });
        let mapping = result.inspect_err(|_| self.incomplete_upload = true)?;
        *self.config.profiles.active_profile_mut() = next;
        self.save_pending |= local;
        Ok((
            format!("Macro sent to button {button}. Sequence unverified."),
            Verification::Buttons(mapping),
        ))
    }

    fn write_settings(&mut self, id: u64, reset: bool) -> anyhow::Result<(String, Verification)> {
        let local = self.config.profiles.mouse.is_none();
        let active = self.config.profiles.active_profile();
        let profile = if reset {
            Profile {
                name: active.name.clone(),
                id: active.id.clone(),
                ..Default::default()
            }
        } else {
            active.clone()
        };
        if local {
            profile.check_upload()?;
        }
        let burst = ApplyBurst::build(
            &profile.sensor,
            &profile.power,
            profile.polling_rate,
            &profile.buttons,
        )?;
        let uploaded = local && !profile.macro_bindings.is_empty();
        self.device
            .send_burst_for(&burst, Some(id))
            .and_then(|()| {
                if uploaded {
                    self.device
                        .upload_bindings_for(&profile.macro_bindings, None, id)?;
                }
                Ok(())
            })
            .inspect_err(|_| self.incomplete_upload |= uploaded)?;
        if reset {
            self.config.profiles.mouse = Some(profile);
            self.dpi_panel.text_buffers.clear();
        }
        let message = if uploaded {
            "Settings sent. Macro sequences unverified."
        } else {
            "Settings sent to the mouse."
        };
        Ok((message.to_owned(), Verification::Settings(burst, uploaded)))
    }

    fn send_request(&mut self, request: WriteRequest) {
        let Some(id) = self.connection_id else { return };
        if self.config.load_error().is_some()
            || self.reading_mouse()
            || self.device.connection_id() != Some(id)
            || self.device.battery_status.is_some_and(|b| b.is_sleeping)
        {
            self.set_status("Mouse unavailable. Review settings and try again.");
            return;
        }

        if self.config.profiles.mouse.is_none() && self.save_error.is_some() {
            self.set_status("Resolve the local save error before applying this profile.");
            return;
        }

        let result = match request {
            WriteRequest::Macro { button, item } => self.write_macro(id, button, item),
            WriteRequest::Profile => self.write_settings(id, false),
            WriteRequest::ResetMouse => self.write_settings(id, true),
        };
        match result {
            Ok((message, check)) => {
                if self.config.auto_connect && self.device.readback_target().is_some() {
                    self.verification = Some(check);
                }
                self.set_status(message);
            }
            Err(e) => {
                // A failed or partial write must not seed the next automatic burst.
                if self.config.profiles.mouse.take().is_some() {
                    self.reset_editors();
                }
                tracing::error!("Mouse write failed: {e:#}");
                self.set_status(format!("Mouse write failed: {e:#}"));
            }
        }
    }

    fn save_changes(&mut self) {
        if std::mem::take(&mut self.save_pending) {
            self.save_error = self.config.save().err().map(|e| format!("{e:#}"));
        }
    }
}

impl eframe::App for AttackSharkApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(event) = self.tray_rx.try_recv() {
            self.window.tray_event(ctx, event);
            self.sync_tray_state();
        }
        if self.window.should_exit {
            return;
        }

        let tray_available = self.tray.as_ref().is_some_and(TrayService::is_available);
        if !tray_available && !self.window.visible {
            self.window.set_visible(ctx, true);
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.window.close_requested(ctx, tray_available);
            self.sync_tray_state();
        }
        // Schedule before polling: an idle first frame must still start the timer.
        ctx.request_repaint_after(Duration::from_secs(1));

        if self.permissions.poll() {
            if self.device.refresh_connection() == ConnectionType::PermissionDenied {
                // Allow logind a brief moment to finish applying seat ACLs before the next poll.
                self.last_poll_time = Instant::now() - Duration::from_millis(1750);
                ctx.request_repaint_after(Duration::from_millis(250));
            }
            self.sync_tray_state();
        }
        if self.device.connection_type == ConnectionType::PermissionDenied {
            self.permissions.request(ctx);
            egui::TopBottomPanel::top("mouse_permissions").show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if self.permissions.is_running() {
                        ui.spinner();
                    }
                    ui.label(self.permissions.message.as_deref().unwrap_or("Mouse access is required."));
                    if !self.permissions.is_running() && ui.button("Grant access").clicked() {
                        self.permissions.retry();
                    }
                });
            });
        }

        // Periodic background poll every 2 seconds
        if self.last_poll_time.elapsed() >= Duration::from_secs(2) {
            self.last_poll_time = Instant::now();
            self.device.refresh_connection();
            self.device.poll_battery();
            self.sync_tray_state();
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        self.show_settings(ctx);
        self.save_changes();
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_changes();
        if let Some(tray) = self.tray.take() {
            tray.handle.shutdown().wait();
        }
    }
}

impl AttackSharkApp {
    fn editor_open(&self) -> bool {
        self.buttons_panel.editor_open() || self.file_dialog.is_some()
    }

    fn show_file_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.file_dialog.take() else {
            return;
        };
        let mut open = true;
        if let Some(path) = dialog.show(ctx, &mut open) {
            match dialog.transfer.execute(&mut self.config, &path) {
                Ok(()) => {
                    if dialog.transfer.importing() {
                        if dialog.transfer == Transfer::ImportProfile {
                            self.receiver_sync.use_local();
                            self.reset_editors();
                        } else {
                            self.macro_dialog.select(self.config.macros.len() - 1);
                        }
                        self.save_pending = true;
                        self.set_status("Imported a new local copy. No changes sent to the mouse.");
                    } else {
                        self.set_status("Export complete.");
                    }
                    return;
                }
                Err(error) => dialog.error = Some(format!("{error:#}")),
            }
        }
        if open {
            self.file_dialog = Some(dialog);
        }
    }

    fn show_settings(&mut self, ctx: &egui::Context) {
        if let Some(reason) = self.config.load_error() {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.heading("Local settings protected");
                ui.label(reason);
                ui.label("Editing and mouse writes are disabled. Your file has not been changed.");
                ui.label("Close the app, repair this file or move it aside, then reopen the app.");
                ui.monospace(AppConfig::config_path().display().to_string());
            });
            return;
        }
        if let Some(error) = &self.save_error {
            egui::TopBottomPanel::bottom("unsaved_settings").show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong("Local changes not saved.");
                    ui.label(error);
                    if ui.button("Retry save").clicked() {
                        self.save_pending = true;
                    }
                });
            });
        }
        if self.incomplete_upload {
            egui::TopBottomPanel::bottom("incomplete_macro").show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong("Macro upload did not finish.");
                    ui.label("Buttons may run old or incomplete sequences. Reapply the intended macros before use.");
                    if ui.button("Dismiss").clicked() {
                        self.incomplete_upload = false;
                    }
                });
            });
        }
        self.sync_mouse_settings(ctx);
        let reading = self.reading_mouse();
        let confirming = self.confirmation.is_some();
        let live = self.config.profiles.mouse.is_some();
        let sleeping = self.device.battery_status.is_some_and(|b| b.is_sleeping);
        let blocked = reading || (live && sleeping);
        let mut trigger_apply = false;
        let mut profile_change = ProfileChange::None;
        let logo_opt = self.ensure_logo(ctx).cloned();

        // Top Header Bar matching official software
        egui::TopBottomPanel::top("header_bar")
            .frame(
                egui::Frame::none()
                    .fill(COLOR_BG_DARK)
                    .inner_margin(egui::Margin::symmetric(16.0, 10.0)),
            )
            .show(ctx, |ui| {
                let avail_w = ui.available_width();
                let header_h = 36.0;

                let (header_rect, header_resp) = ui.allocate_exact_size(
                    Vec2::new(avail_w, header_h),
                    egui::Sense::click_and_drag(),
                );

                if header_resp.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }

                let painter = ui.painter_at(header_rect);

                // Draw Attack Shark Logo in the top-center
                if let Some(logo) = logo_opt {
                    let logo_w = 140.0;
                    let logo_h = 35.0;
                    let logo_rect = Rect::from_center_size(
                        Pos2::new(header_rect.center().x, header_rect.center().y),
                        Vec2::new(logo_w, logo_h),
                    );
                    painter.image(
                        logo.id(),
                        logo_rect,
                        Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
            });

        // Bottom Status Notification (if any)
        if let Some((msg, created)) = &self.status_message {
            if created.elapsed() < Duration::from_secs(5) {
                egui::TopBottomPanel::bottom("status_bar")
                    .frame(egui::Frame::none().fill(COLOR_BG_DARK).inner_margin(4.0))
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(msg).color(COLOR_TEXT_SECONDARY).size(11.0));
                        });
                    });
            }
        }

        // Central Panel matching the 3-column layout of the screenshot
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(COLOR_BG_DARK))
            .show(ctx, |ui| {
                if blocked || confirming || self.editor_open() {
                    ui.disable();
                }
                let total_w = ui.available_width();
                let col_gap = 18.0;
                let panel_w = 262.0; // Exact width of side panels
                let content_w = panel_w * 2.0 + 380.0 + col_gap * 2.0;
                let margin_x = ((total_w - content_w) / 2.0).max(12.0);

                egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if margin_x > 0.0 {
                                ui.add_space(margin_x);
                            }

                            // LEFT COLUMN: Button Settings, Profile, Power
                            ui.vertical(|ui| {
                                ui.set_width(panel_w);
                                let profile = self.config.profiles.active_profile_mut();
                                self.buttons_panel.show(
                                    ui,
                                    &mut profile.buttons,
                                    &mut self.mouse_view.selected_button,
                                    &mut trigger_apply,
                                );

                                ui.add_space(8.0);
                                profile_change = self.profiles_panel.show(
                                    ui,
                                    &mut self.config.profiles,
                                    self.device.connection_type,
                                    self.device.battery_status,
                                );
                                if profile_change == ProfileChange::SaveLocal {
                                    self.reset_editors();
                                }
                            });

                            ui.add_space(col_gap);

                            // CENTER COLUMN: Official Mouse Image + Device Sleep overlay
                            ui.vertical(|ui| {
                                let center_w = (total_w - (panel_w * 2.0) - (col_gap * 2.0) - (margin_x * 2.0)).clamp(300.0, 480.0);
                                ui.set_width(center_w);
                                self.mouse_view
                                    .show(ui, self.device.connection_type, sleeping);
                            });

                            ui.add_space(col_gap);

                            // RIGHT COLUMN: DPI Settings & Collapsible Accordion Panels
                            ui.vertical(|ui| {
                                ui.set_width(panel_w);
                                let profile = self.config.profiles.active_profile_mut();
                                self.dpi_panel.show(ui, &mut profile.sensor, live);
                                if self.dpi_panel.pending_apply {
                                    self.dpi_panel.pending_apply = false;
                                    trigger_apply = true;
                                }

                                ui.add_space(6.0);
                                self.perf_panel.show(
                                    ui,
                                    &mut profile.sensor,
                                    &mut profile.power,
                                    &mut profile.polling_rate,
                                    &mut trigger_apply,
                                );
                            });

                            if margin_x > 0.0 {
                                ui.add_space(margin_x);
                            }
                        });
                    });
            });

        if blocked || !self.window.visible {
            self.macro_dialog.cancel_recording();
        }
        if blocked {
            return;
        }
        if let Some(request) = &self.confirmation {
            if let Some(accepted) = request.show(ctx, self.config.profiles.active_profile()) {
                self.confirm_write(accepted);
            }
            return;
        }
        if self.file_dialog.is_some() {
            self.show_file_dialog(ctx);
            return;
        }
        // Button Keybind / Macro Assignment Modals
        {
            let macros = &self.config.macros;
            let profile = self.config.profiles.active_profile_mut();
            self.buttons_panel
                .show_modals(ctx, &mut profile.buttons, macros, &mut trigger_apply);
        }

        // Macro Manager Dialog Modal
        if self.buttons_panel.open_macro_dialog {
            if let Some(button) = self.buttons_panel.macro_editor_button.take() {
                self.macro_dialog.target_button = button;
            }
            self.save_pending |= self.macro_dialog.show(
                ctx,
                &mut self.buttons_panel.open_macro_dialog,
                &mut self.config.macros,
                &mut self.buttons_panel.pending_macro_upload,
                if self.config.profiles.mouse.is_some() {
                    None
                } else {
                    Some(self.config.profiles.active_profile_mut())
                },
            );
        }

        if let Some(transfer) = self.macro_dialog.transfer.take() {
            self.file_dialog = Some(FileDialog::new(transfer));
        } else if let Some((macro_idx, button)) = self.buttons_panel.pending_macro_upload.take() {
            self.request_macro(macro_idx, button);
        } else {
            match profile_change {
                ProfileChange::SaveLocal | ProfileChange::Renamed => self.save_pending = true,
                ProfileChange::Import | ProfileChange::Export => {
                    if self
                        .dpi_panel
                        .has_draft(&self.config.profiles.active_profile().sensor)
                    {
                        self.set_status(
                            "Save or apply your DPI edits before transferring a profile.",
                        );
                    } else {
                        let action = if profile_change == ProfileChange::Import {
                            Transfer::ImportProfile
                        } else {
                            Transfer::ExportProfile
                        };
                        self.file_dialog = Some(FileDialog::new(action));
                    }
                }
                ProfileChange::ResetMouse => self.confirmation = Some(WriteRequest::ResetMouse),
                ProfileChange::None if trigger_apply => self.apply_current_configuration(),
                ProfileChange::None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests;
