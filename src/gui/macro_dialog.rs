//! Macro manager modal window.

mod recording;

use crate::config::exchange::Transfer;
use crate::gui::theme::*;
use crate::macros::{DeviceMacro, MacroEvent, MacroItem, PlaybackMode};
use crate::protocol::macro_upload::{event_name, MACRO_KEYS};
use eframe::egui::{self, Color32, Vec2};
use recording::{Recording, Timing};

pub struct MacroDialog {
    pub selected_macro_idx: usize,
    pub new_key_usage: u8,
    pub target_button: usize,
    selected_event: Option<usize>,
    recording: Option<Recording>,
    timing: Timing,
    notice: Option<String>,
    pub(crate) transfer: Option<Transfer>,
}

impl Default for MacroDialog {
    fn default() -> Self {
        Self {
            selected_macro_idx: 0,
            new_key_usage: 0x06, // 'C'
            target_button: 5,
            selected_event: None,
            recording: None,
            timing: Timing::default(),
            notice: None,
            transfer: None,
        }
    }
}

impl MacroDialog {
    pub(crate) fn cancel_recording(&mut self) {
        if self.recording.take().is_some() {
            self.notice = Some("Recording cancelled.".into());
        }
    }

    pub(crate) fn select(&mut self, index: usize) {
        self.selected_macro_idx = index;
        self.selected_event = None;
        self.notice = None;
        self.recording = None;
    }

    fn edited(&mut self, result: anyhow::Result<()>, selection: Option<usize>) -> bool {
        match result {
            Ok(()) => {
                self.notice = None;
                self.selected_event = selection;
                true
            }
            Err(err) => {
                self.notice = Some(err.to_string());
                false
            }
        }
    }

    fn record(&mut self, ui: &mut egui::Ui, current: &mut MacroItem) -> bool {
        let Some(mut recording) = self.recording.take() else {
            return false;
        };
        ui.colored_label(COLOR_ACCENT_RED_HOVER, "Recording keyboard and mouse");
        ui.label("Click inside the pad to record mouse buttons. Esc cancels.");
        let (rect, _) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), 150.),
            egui::Sense::click_and_drag(),
        );
        ui.painter().rect_filled(rect, 4., COLOR_CARD_BG);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            format!(
                "{} / {} events",
                current.events.len() + recording.events.len(),
                DeviceMacro::MAX_EVENTS
            ),
            egui::FontId::proportional(18.),
            COLOR_TEXT_PRIMARY,
        );
        if let Err(err) = ui.input(|input| recording.capture(input, rect)) {
            self.notice = Some(err.to_string());
            return false;
        }
        ui.label("Stop appends the recording. Cancel discards it.");
        ui.horizontal(|ui| {
            if ui.button("Stop recording").clicked() {
                let start = current.events.len();
                let result = recording
                    .finish()
                    .and_then(|events| current.insert(start, events));
                return self.edited(result, Some(start));
            }
            if !ui.button("Cancel").clicked() {
                self.recording = Some(recording);
            }
            false
        })
        .inner
    }

    fn sequence(&mut self, ui: &mut egui::Ui, current: &mut MacroItem) -> bool {
        let mut changed = false;
        let count = current.events.len();
        let room = count + 2 <= DeviceMacro::MAX_EVENTS;
        let selection = self.selected_event.filter(|i| *i < count);
        ui.horizontal(|ui| {
            ui.strong(format!("Events   {count} / {}", DeviceMacro::MAX_EVENTS));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(room, egui::Button::new("Record")).clicked() {
                    self.notice = None;
                    self.recording = Some(Recording::start(self.timing, count));
                    ui.memory_mut(|m| m.stop_text_input());
                }
                egui::ComboBox::from_id_salt("record_delay")
                    .selected_text(match self.timing {
                        Timing::Recorded => "Record delays",
                        Timing::Default => "Default delay",
                        Timing::Minimum => "Minimum (10 ms)",
                    })
                    .width(130.)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.timing, Timing::Recorded, "Record delays");
                        ui.selectable_value(&mut self.timing, Timing::Default, "Default delay");
                        ui.selectable_value(&mut self.timing, Timing::Minimum, "Minimum (10 ms)");
                    })
                    .response
                    .on_hover_text("Recorded delays use 10 ms steps, limited to 1270 ms.");
            });
        });
        egui::Frame::none()
            .fill(COLOR_BG_DARK)
            .inner_margin(6.)
            .rounding(4.)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("macro_events", &current.id))
                    .max_height(142.)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if count == 0 {
                            ui.label("Add a keystroke or record a sequence.");
                        }
                        for (index, event) in current.events.iter_mut().enumerate() {
                            ui.push_id(index, |ui| {
                                ui.horizontal(|ui| {
                                    ui.monospace(format!("{:02}", index + 1));
                                    let action = if event.is_release { "Release" } else { "Press" };
                                    let label = format!(
                                        "{action}   {}",
                                        event_name(event.hid_usage).unwrap_or("?")
                                    );
                                    if ui
                                        .add_sized(
                                            [185., 22.],
                                            egui::SelectableLabel::new(
                                                selection == Some(index),
                                                label,
                                            ),
                                        )
                                        .clicked()
                                    {
                                        self.selected_event = Some(index);
                                        self.new_key_usage = event.hid_usage;
                                        self.notice = None;
                                    }
                                    let mut delay = event.delay_ms.unwrap_or(current.delay_ms);
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut delay)
                                                .range(10..=1270)
                                                .speed(10.)
                                                .suffix(" ms"),
                                        )
                                        .on_hover_text("Delay after this event")
                                        .changed()
                                    {
                                        event.delay_ms = Some(((delay + 5) / 10) * 10);
                                        changed = true;
                                    }
                                    if ui
                                        .add_enabled(
                                            event.delay_ms.is_some(),
                                            egui::Button::new("Default").small(),
                                        )
                                        .on_hover_text("Follow the default event delay")
                                        .clicked()
                                    {
                                        event.delay_ms = None;
                                        changed = true;
                                    }
                                    let sent = event.device_delay_ms(current.delay_ms);
                                    if sent != event.delay_ms.unwrap_or(current.delay_ms) {
                                        ui.small(format!("X3: {sent} ms")).on_hover_text(
                                            "The Windows encoder rounds this delay up by 10 ms on upload. Files keep the entered delay.",
                                        );
                                    }
                                });
                            });
                        }
                    });
            });
        ui.horizontal(|ui| {
            for (label, delta) in [("Move up", -1), ("Move down", 1)] {
                let dest = selection
                    .and_then(|i| i.checked_add_signed(delta))
                    .filter(|i| *i < count);
                if ui
                    .add_enabled(dest.is_some(), egui::Button::new(label))
                    .clicked()
                {
                    if let (Some(index), Some(to)) = (selection, dest) {
                        changed |= self.edited(current.move_event(index, to), dest);
                    }
                }
            }
            if ui
                .add_enabled(selection.is_some(), egui::Button::new("Delete pair"))
                .clicked()
            {
                if let Some(index) = selection {
                    current.remove_keystroke(index);
                    self.selected_event = None;
                    self.notice = None;
                    changed = true;
                }
            }
            if ui
                .add_enabled(count > 0, egui::Button::new("Clear All"))
                .clicked()
            {
                current.events.clear();
                self.selected_event = None;
                self.notice = None;
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("macro_add_key_combo")
                .selected_text(event_name(self.new_key_usage).unwrap_or("?"))
                .width(100.)
                .show_ui(ui, |ui| {
                    for &(code, name) in MACRO_KEYS
                        .iter()
                        .chain(crate::protocol::buttons::SUPPORTED_HID_KEYS)
                    {
                        ui.selectable_value(&mut self.new_key_usage, code, name);
                    }
                });
            let add = ui
                .add_enabled(room, egui::Button::new("+ Add Keystroke"))
                .clicked();
            let insert = ui
                .add_enabled(
                    room && selection.is_some(),
                    egui::Button::new("Insert after"),
                )
                .clicked();
            if add || insert {
                let pos = if add {
                    count
                } else {
                    selection.map_or(count, |i| i + 1)
                };
                let pair = vec![
                    MacroEvent::press(self.new_key_usage),
                    MacroEvent::release(self.new_key_usage),
                ];
                changed |= self.edited(current.insert(pos, pair), Some(pos + 1));
            }
            if ui
                .add_enabled(selection.is_some(), egui::Button::new("Replace pair"))
                .clicked()
            {
                if let Some(index) = selection {
                    changed |=
                        self.edited(current.replace_key(index, self.new_key_usage), selection);
                }
            }
        });
        if let Some(message) = &self.notice {
            ui.colored_label(egui::Color32::LIGHT_RED, message);
        }
        changed
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        is_open: &mut bool,
        macros: &mut Vec<MacroItem>,
        pending: &mut Option<(usize, usize)>,
        local_profile: Option<&mut crate::profiles::Profile>,
    ) -> bool {
        if !*is_open {
            return false;
        }

        let mut changed = false;
        let mut open = *is_open;
        let mut assigned = false;
        let mut copy = None;
        egui::Window::new("Macro Manager — Attack Shark X3")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_size(Vec2::new(690.0, 460.0))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    // Left list of macros
                    ui.vertical(|ui| {
                        ui.set_width(164.0);
                        if self.recording.is_some() {
                            ui.disable();
                        }
                        ui.strong("Macro library");
                        egui::ScrollArea::vertical()
                            .id_salt("macro_list")
                            .max_height(258.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for (idx, m) in macros.iter().enumerate() {
                                    let is_selected = idx == self.selected_macro_idx;
                                    if ui
                                        .add(
                                            egui::Label::new(egui::RichText::new(&m.name).color(
                                                if is_selected {
                                                    COLOR_ACCENT_RED_HOVER
                                                } else {
                                                    COLOR_TEXT_PRIMARY
                                                },
                                            ))
                                            .truncate()
                                            .sense(egui::Sense::click()),
                                        )
                                        .clicked()
                                    {
                                        self.select(idx);
                                    }
                                }
                            });

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.button("+ Add").clicked() {
                                macros.push(MacroItem::new_in(macros));
                                changed = true;
                                self.select(macros.len() - 1);
                            }
                            if ui
                                .add_enabled(macros.len() > 1, egui::Button::new("Delete"))
                                .clicked()
                            {
                                macros.remove(self.selected_macro_idx);
                                changed = true;
                                self.select(self.selected_macro_idx.min(macros.len() - 1));
                            }
                        });
                        ui.separator();
                        if ui.button("Import macro").clicked() {
                            self.transfer = Some(Transfer::ImportMacro);
                        }
                        if ui
                            .add_enabled(!macros.is_empty(), egui::Button::new("Export macro"))
                            .clicked()
                        {
                            self.transfer = Some(Transfer::ExportMacro(self.selected_macro_idx));
                        }
                    });

                    ui.separator();

                    // Right side: Events list and actions
                    ui.vertical(|ui| {
                        ui.set_width(500.0);
                        if let Some(current) = macros.get_mut(self.selected_macro_idx) {
                            if self.recording.is_some() {
                                changed |= self.record(ui, current);
                                return;
                            }
                            ui.horizontal(|ui| {
                                ui.label("Name:");
                                changed |= ui.text_edit_singleline(&mut current.name).changed();
                            });

                            ui.horizontal(|ui| {
                                ui.label("Playback");
                                let modes = [
                                    (PlaybackMode::Fixed, "Fixed count"),
                                    (PlaybackMode::UntilKey, "Until a key is pressed"),
                                    (PlaybackMode::WhileHeld, "While held"),
                                ];
                                egui::ComboBox::from_id_salt("playback")
                                    .selected_text(modes[current.mode as usize].1)
                                    .width(154.0)
                                    .show_ui(ui, |ui| {
                                        for (mode, text) in modes {
                                            changed |= ui
                                                .selectable_value(&mut current.mode, mode, text)
                                                .changed();
                                        }
                                    });
                                if current.mode == PlaybackMode::Fixed {
                                    ui.label("Runs");
                                    changed |= ui
                                        .add(
                                            egui::DragValue::new(&mut current.repeat_count)
                                                .range(1..=255),
                                        )
                                        .changed();
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label("Event delay");
                                changed |= ui
                                    .add(
                                        egui::Slider::new(&mut current.delay_ms, 10..=1270)
                                            .step_by(10.0)
                                            .suffix(" ms"),
                                    )
                                    .changed();
                                if ui
                                    .add_enabled(
                                        current.events.iter().any(|e| e.delay_ms.is_some()),
                                        egui::Button::new("Use default for all"),
                                    )
                                    .on_hover_text("Remove individual delays from this sequence")
                                    .clicked()
                                {
                                    for event in &mut current.events {
                                        event.delay_ms = None;
                                    }
                                    changed = true;
                                }
                            });

                            ui.add_space(6.0);
                            changed |= self.sequence(ui, current);
                            ui.add_space(10.0);
                            ui.separator();
                            ui.add_space(6.0);

                            let targets = [
                                "1 · Left",
                                "2 · Right",
                                "3 · Middle",
                                "4 · Forward",
                                "5 · Back",
                            ];
                            ui.horizontal(|ui| {
                                ui.label("Button");
                                egui::ComboBox::from_id_salt("macro_target")
                                    .selected_text(targets[self.target_button - 1])
                                    .width(112.0)
                                    .show_ui(ui, |ui| {
                                        for (i, text) in targets.iter().enumerate() {
                                            ui.selectable_value(
                                                &mut self.target_button,
                                                i + 1,
                                                *text,
                                            );
                                        }
                                    });
                                if let Some(profile) = &local_profile {
                                    let binding = profile
                                        .macro_bindings
                                        .iter()
                                        .find(|b| b.button == self.target_button);
                                    let response = ui
                                        .add_enabled(
                                            binding.is_some(),
                                            egui::Button::new("Copy from profile"),
                                        )
                                        .on_disabled_hover_text(
                                            "No saved sequence on this button.",
                                        );
                                    if let Some(binding) = binding {
                                        let tip = format!(
                                            "Add “{}” to the library for editing",
                                            binding.sequence.name
                                        );
                                        if response.on_hover_text(tip).clicked() {
                                            copy = Some(binding.sequence.clone());
                                        }
                                    }
                                }
                            });
                            let can_assign =
                                !current.events.is_empty() && !current.name.trim().is_empty();
                            ui.horizontal(|ui| {
                                if let Some(profile) = local_profile {
                                    let staged = profile
                                        .with_macro(self.target_button, &current.to_device_macro());
                                    let save = ui
                                        .add_enabled(
                                            staged.is_ok(),
                                            egui::Button::new("Save to profile"),
                                        )
                                        .on_hover_text(format!(
                                            "Save a copy in “{}” without writing to the mouse",
                                            profile.name
                                        ));
                                    match staged {
                                        Ok(next) if save.clicked() => {
                                            *profile = next;
                                            changed = true;
                                            assigned = true;
                                        }
                                        Err(error) => {
                                            save.on_disabled_hover_text(error.to_string());
                                        }
                                        _ => {}
                                    }
                                }
                                if ui
                                    .add_enabled(
                                        can_assign,
                                        egui::Button::new(
                                            egui::RichText::new("Assign & Upload")
                                                .color(Color32::WHITE)
                                                .strong(),
                                        )
                                        .min_size(Vec2::new(142.0, 26.0))
                                        .fill(COLOR_ACCENT_RED),
                                    )
                                    .clicked()
                                {
                                    *pending = Some((self.selected_macro_idx, self.target_button));
                                    assigned = true;
                                }
                            });
                        }
                    });
                });
            });

        if let Some(sequence) = copy {
            macros.push(MacroItem::copy_from_profile(macros, sequence));
            self.select(macros.len() - 1);
            changed = true;
        }
        *is_open = open && !assigned;
        if !*is_open {
            self.cancel_recording();
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macro_controls_render_at_minimum_window_size_without_uploading() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut dialog = MacroDialog::default();
        let mut open = true;
        let mut pending = None;
        let mut items = vec![MacroItem::default()];
        items[0].delay_ms = 40;
        items[0].events[1].delay_ms = Some(1260);
        let mut profile = crate::profiles::Profile::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(960., 680.));
        for (mode, local) in [
            PlaybackMode::Fixed,
            PlaybackMode::UntilKey,
            PlaybackMode::WhileHeld,
        ]
        .into_iter()
        .flat_map(|mode| [(mode, true), (mode, false)])
        {
            items[0].mode = mode;
            let mut labels = Vec::new();
            for _ in 0..3 {
                labels.clear();
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        dialog.show(
                            ctx,
                            &mut open,
                            &mut items,
                            &mut pending,
                            local.then_some(&mut profile),
                        );
                    },
                );
                for clipped in output.shapes {
                    if let egui::Shape::Text(text) = clipped.shape {
                        if text.galley.text().is_empty() {
                            continue;
                        }
                        assert!(
                            screen.contains_rect(text.visual_bounding_rect()),
                            "{} {:?}",
                            text.galley.text(),
                            text.visual_bounding_rect()
                        );
                        labels.push(text.galley.text().to_owned());
                    }
                }
            }
            assert_eq!(
                labels.iter().any(|s| s == "Runs"),
                mode == PlaybackMode::Fixed
            );
            assert!(labels.iter().any(|s| s == "Assign & Upload"));
            assert_eq!(labels.iter().any(|s| s == "Save to profile"), local);
            assert!(labels.iter().any(|s| s == "Event delay"));
            assert!(labels.iter().any(|s| s == "X3: 50 ms"));
            assert!(labels.iter().any(|s| s == "X3: 1270 ms"));
            assert!(pending.is_none());
        }
    }
}
