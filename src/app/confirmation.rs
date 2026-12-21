//! Confirm a full replacement from a local profile or a reset of the mouse.
use super::{egui, Color32, Vec2, COLOR_ACCENT_RED};
use crate::buttons::menu_label;
use crate::macros::{DeviceMacro, PlaybackMode};
use crate::profiles::Profile;

pub(super) enum WriteRequest {
    Profile,
    ResetMouse,
    Macro { button: usize, item: DeviceMacro },
}

impl WriteRequest {
    /// The caller disables all other controls while this window is open.
    pub(super) fn show(&self, ctx: &egui::Context, profile: &Profile) -> Option<bool> {
        let mut answer = None;
        let mut open = true;
        egui::Window::new("Confirm mouse changes")
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.set_width(390.0);
                let mut can_submit = true;
                let action = match self {
                    Self::Profile => {
                        ui.strong(format!("Apply “{}” to the mouse?", profile.name));
                        ui.label("This replaces DPI, sensor options, power, polling rate and all button assignments on the mouse.");
                        profile_summary(ui, profile);
                        can_submit = macro_summary(ui, profile);
                        "Replace settings"
                    }
                    Self::ResetMouse => {
                        ui.strong("Reset the mouse to the app defaults?");
                        ui.label("This replaces DPI, sensor options, power, polling rate and button assignments. Saved profiles stay unchanged.");
                        "Reset mouse"
                    }
                    Self::Macro { button, item } => {
                        ui.strong(format!("Assign “{}” to button {button}?", item.name));
                        ui.label(format!(
                            "This replaces all button assignments using “{}”. DPI, power and polling rate stay unchanged.",
                            profile.name
                        ));
                        can_submit = match profile.with_macro(*button, item) {
                            Ok(next) => macro_summary(ui, &next),
                            Err(error) => {
                                ui.label(error.to_string());
                                false
                            }
                        };
                        "Replace buttons & upload"
                    }
                };
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        answer = Some(false);
                    }
                    let replace = egui::Button::new(egui::RichText::new(action).color(Color32::WHITE))
                        .fill(COLOR_ACCENT_RED);
                    if ui.add_enabled(can_submit, replace).clicked() {
                        answer = Some(true);
                    }
                });
            });
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return Some(false);
        }
        answer
    }
}

fn macro_summary(ui: &mut egui::Ui, profile: &Profile) -> bool {
    if let Err(error) = profile.check_upload() {
        ui.strong(error.to_string());
        return false;
    }
    if !profile.macro_bindings.is_empty() {
        ui.separator();
        ui.strong("These sequences replace the shared macros on the mouse");
        for binding in &profile.macro_bindings {
            let item = &binding.sequence;
            let playback = match item.mode {
                PlaybackMode::Fixed => format!("{}×", item.repeat_count),
                PlaybackMode::UntilKey => "until key press".into(),
                PlaybackMode::WhileHeld => "while held".into(),
            };
            ui.add(
                egui::Label::new(format!(
                    "Button {} · {playback} · {} events · {} · {}",
                    binding.button,
                    item.events.len(),
                    if item.events.iter().any(|e| e.delay_ms.is_some()) {
                        "per-event delays".into()
                    } else {
                        format!("{} ms", item.delay_ms)
                    },
                    item.name
                ))
                .truncate(),
            )
            .on_hover_ui(|ui| {
                ui.label(&item.name);
                ui.horizontal_wrapped(|ui| {
                    for event in &item.events {
                        let key = crate::protocol::macro_upload::event_name(event.hid_usage)
                            .unwrap_or("?");
                        let action = if event.is_release { "↑" } else { "↓" };
                        ui.label(format!(
                            "{key}{action} {} ms",
                            event.delay_ms.unwrap_or(item.delay_ms)
                        ));
                    }
                });
            });
        }
    }
    true
}

fn profile_summary(ui: &mut egui::Ui, profile: &Profile) {
    let enabled = profile.sensor.enabled_mask.unwrap_or(u8::MAX);
    let stages = profile
        .sensor
        .dpi_stages
        .iter()
        .enumerate()
        .map(|(index, dpi)| {
            if index == profile.sensor.active_stage {
                format!("{dpi} (active)")
            } else if enabled & (1 << index) == 0 {
                format!("{dpi} (off)")
            } else {
                dpi.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" / ");
    ui.separator();
    ui.label(format!("DPI stages  {stages}"));
    ui.label(format!(
        "{} Hz  ·  LOD {} mm  ·  Debounce {} ms",
        profile.polling_rate as u16,
        profile.sensor.lod as u8 + 1,
        profile.power.key_debounce_ms
    ));
    ui.label(format!(
        "Sleep {} min  ·  Deep sleep {} min",
        profile.power.sleep_minutes, profile.power.deep_sleep_minutes
    ));
    let state = |enabled| if enabled { "on" } else { "off" };
    ui.label(format!(
        "Ripple {}  ·  Angle snap {}  ·  Motion sync {}",
        state(profile.sensor.ripple_control),
        state(profile.sensor.angle_snap),
        state(profile.sensor.motion_sync)
    ));
    let b = &profile.buttons;
    ui.separator();
    ui.label(format!(
        "1  {}   ·   2  {}   ·   3  {}",
        menu_label(b.button1_left),
        menu_label(b.button2_right),
        menu_label(b.button3_middle)
    ));
    ui.label(format!(
        "4  {}   ·   5  {}",
        menu_label(b.button4_forward),
        menu_label(b.button5_backward)
    ));
}
