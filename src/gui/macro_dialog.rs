//! Macro manager modal window.

use crate::gui::theme::*;
use crate::macros::{DeviceMacro, MacroEvent, MacroItem, PlaybackMode};
use eframe::egui::{self, Color32, Vec2};

pub struct MacroDialog {
    pub selected_macro_idx: usize,
    pub new_key_usage: u8,
    pub target_button: usize,
}

impl Default for MacroDialog {
    fn default() -> Self {
        Self {
            selected_macro_idx: 0,
            new_key_usage: 0x06, // 'C'
            target_button: 5,
        }
    }
}

impl MacroDialog {
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        is_open: &mut bool,
        macros: &mut Vec<MacroItem>,
        pending: &mut Option<(usize, usize)>,
    ) {
        if !*is_open {
            return;
        }

        let mut open = *is_open;
        let mut assigned = false;
        egui::Window::new("Macro Manager — Attack Shark X3")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_size(Vec2::new(540.0, 390.0))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    // Left list of macros
                    ui.vertical(|ui| {
                        ui.set_width(140.0);
                        ui.label(egui::RichText::new("Macros:").strong());
                        egui::ScrollArea::vertical()
                            .id_salt("macro_list")
                            .max_height(240.0)
                            .show(ui, |ui| {
                                for (idx, m) in macros.iter().enumerate() {
                                    let is_selected = idx == self.selected_macro_idx;
                                    if ui.selectable_label(is_selected, &m.name).clicked() {
                                        self.selected_macro_idx = idx;
                                    }
                                }
                            });

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.button("+ Add").clicked() {
                                let new_m = MacroItem {
                                    name: format!("Macro {}", macros.len() + 1),
                                    ..Default::default()
                                };
                                macros.push(new_m);
                                self.selected_macro_idx = macros.len() - 1;
                            }
                            if ui.button("Delete").clicked() && macros.len() > 1 {
                                macros.remove(self.selected_macro_idx);
                                if self.selected_macro_idx >= macros.len() {
                                    self.selected_macro_idx = macros.len().saturating_sub(1);
                                }
                            }
                        });
                    });

                    ui.separator();

                    // Right side: Events list and actions
                    ui.vertical(|ui| {
                        ui.set_width(365.0);
                        if let Some(current) = macros.get_mut(self.selected_macro_idx) {
                            ui.horizontal(|ui| {
                                ui.label("Name:");
                                ui.text_edit_singleline(&mut current.name);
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
                                            ui.selectable_value(&mut current.mode, mode, text);
                                        }
                                    });
                                if current.mode == PlaybackMode::Fixed {
                                    ui.label("Runs");
                                    ui.add(
                                        egui::DragValue::new(&mut current.repeat_count)
                                            .range(1..=255),
                                    );
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label("Event delay");
                                ui.add(
                                    egui::Slider::new(&mut current.delay_ms, 10..=1270)
                                        .step_by(10.0)
                                        .suffix(" ms"),
                                );
                            });

                            ui.add_space(6.0);
                            ui.label(egui::RichText::new("Events Sequence:").strong());

                            egui::ScrollArea::vertical()
                                .id_salt("macro_events")
                                .max_height(160.0)
                                .show(ui, |ui| {
                                    egui::Grid::new("macro_events_grid").striped(true).show(
                                        ui,
                                        |ui| {
                                            ui.label(egui::RichText::new("Action").strong());
                                            ui.label(egui::RichText::new("Key").strong());
                                            ui.end_row();

                                            let mut to_remove = None;
                                            for (ev_idx, ev) in
                                                current.events.iter_mut().enumerate()
                                            {
                                                ui.label(if ev.is_release {
                                                    "Release"
                                                } else {
                                                    "Press"
                                                });
                                                ui.label(crate::protocol::buttons::hid_key_name(
                                                    ev.hid_usage,
                                                ));
                                                if ui
                                                    .small_button("×")
                                                    .on_hover_text("Remove keystroke")
                                                    .clicked()
                                                {
                                                    to_remove = Some(ev_idx);
                                                }
                                                ui.end_row();
                                            }

                                            if let Some(rem_idx) = to_remove {
                                                let event = current.events.remove(rem_idx);
                                                let partner = if event.is_release {
                                                    rem_idx.checked_sub(1)
                                                } else {
                                                    Some(rem_idx)
                                                };
                                                if let Some(idx) = partner {
                                                    if current.events.get(idx).is_some_and(
                                                        |other| {
                                                            other.hid_usage == event.hid_usage
                                                                && other.is_release
                                                                    != event.is_release
                                                        },
                                                    ) {
                                                        current.events.remove(idx);
                                                    }
                                                }
                                            }
                                        },
                                    );
                                });

                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                egui::ComboBox::from_id_salt("macro_add_key_combo")
                                    .selected_text(crate::protocol::buttons::hid_key_name(
                                        self.new_key_usage,
                                    ))
                                    .width(96.0)
                                    .show_ui(ui, |ui| {
                                        for &(code, name) in
                                            crate::protocol::buttons::SUPPORTED_HID_KEYS
                                        {
                                            ui.selectable_value(
                                                &mut self.new_key_usage,
                                                code,
                                                name,
                                            );
                                        }
                                    });
                                if ui
                                    .add_enabled(
                                        current.events.len() + 2 <= DeviceMacro::MAX_EVENTS,
                                        egui::Button::new("+ Add Keystroke"),
                                    )
                                    .clicked()
                                {
                                    current.events.push(MacroEvent::press(self.new_key_usage));
                                    current.events.push(MacroEvent::release(self.new_key_usage));
                                }
                                if ui.button("Clear All").clicked() {
                                    current.events.clear();
                                }
                            });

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
                                if ui
                                    .add_enabled(
                                        !current.events.is_empty(),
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

        *is_open = open && !assigned;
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
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(960., 680.));
        for mode in [
            PlaybackMode::Fixed,
            PlaybackMode::UntilKey,
            PlaybackMode::WhileHeld,
        ] {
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
                        dialog.show(ctx, &mut open, &mut items, &mut pending);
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
            assert!(labels.iter().any(|s| s == "Event delay"));
            assert!(pending.is_none());
        }
    }
}
