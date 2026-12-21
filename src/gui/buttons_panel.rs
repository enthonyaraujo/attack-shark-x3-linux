//! Left column: Buttons mapping configuration panel matching original Windows driver,
//! including custom keyboard keybind capture/picker and macro assignment modals.

use eframe::egui::{self, Color32, Rounding, Stroke, Vec2};
use crate::buttons::{available_actions, menu_label, ButtonAction, ButtonConfig, SHORTCUT_PRESETS};
use crate::gui::theme::*;
use crate::macros::MacroItem;
use crate::protocol::buttons::{
    hid_key_name, SUPPORTED_HID_KEYS,
};

#[derive(Debug, Clone)]
struct KeybindEditorState {
    button_idx: usize,
    modifiers: u8,
    key: u8,
    listening: bool,
}

#[derive(Debug, Clone)]
struct MacroPickerState {
    button_idx: usize,
    selected_macro_idx: usize,
}

pub struct ButtonsPanel {
    pub is_expanded: bool,
    pub open_macro_dialog: bool,
    pub macro_editor_button: Option<usize>,
    /// Scheduled `(macro_index, physical_button)` upload when assigning a macro to a button.
    pub pending_macro_upload: Option<(usize, usize)>,
    keybind_editor: Option<KeybindEditorState>,
    macro_picker: Option<MacroPickerState>,
}

impl Default for ButtonsPanel {
    fn default() -> Self {
        Self {
            is_expanded: true,
            open_macro_dialog: false,
            macro_editor_button: None,
            pending_macro_upload: None,
            keybind_editor: None,
            macro_picker: None,
        }
    }
}

impl ButtonsPanel {
    pub(crate) fn editor_open(&self) -> bool {
        self.open_macro_dialog || self.keybind_editor.is_some() || self.macro_picker.is_some()
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        btn_cfg: &mut ButtonConfig,
        selected_button: &mut Option<usize>,
        pending_apply: &mut bool,
    ) {
        collapsible_section_header(ui, "Button Settings", &mut self.is_expanded);

        if !self.is_expanded {
            return;
        }

        ui.add_space(2.0);

        egui::Frame::none()
            .fill(COLOR_PANEL_BG)
            .inner_margin(8.0)
            .rounding(4.0)
            .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);

                let mut open_keybind_for: Option<(usize, ButtonAction)> = None;
                let mut open_macro_for: Option<usize> = None;

                let mut rows: [(usize, &mut ButtonAction); 5] = [
                    (1, &mut btn_cfg.button1_left),
                    (2, &mut btn_cfg.button2_right),
                    (3, &mut btn_cfg.button3_middle),
                    (4, &mut btn_cfg.button4_forward),
                    (5, &mut btn_cfg.button5_backward),
                ];

                for (idx, action) in rows.iter_mut() {
                    render_button_row(
                        ui,
                        *idx,
                        action,
                        selected_button,
                        pending_apply,
                        &mut open_keybind_for,
                        &mut open_macro_for,
                    );
                }

                if let Some((idx, current)) = open_keybind_for {
                    let (modifiers, key) = match current {
                        ButtonAction::KeyboardShortcut { modifiers, key } => (modifiers, key),
                        _ => (0, 0),
                    };
                    self.keybind_editor = Some(KeybindEditorState {
                        button_idx: idx,
                        modifiers,
                        key,
                        listening: true,
                    });
                    self.macro_picker = None;
                }

                if let Some(idx) = open_macro_for {
                    self.macro_picker = Some(MacroPickerState {
                        button_idx: idx,
                        selected_macro_idx: 0,
                    });
                    self.keybind_editor = None;
                }

                ui.add_space(6.0);

                // Macro Manager Button
                let macro_btn = ui.add_sized(
                    Vec2::new(ui.available_width(), 26.0),
                    egui::Button::new(
                        egui::RichText::new("Macro Manager")
                            .color(COLOR_TEXT_PRIMARY)
                            .size(12.0),
                    )
                    .fill(Color32::from_rgb(0x25, 0x25, 0x25))
                    .stroke(Stroke::new(1.0_f32, COLOR_HEADER_BORDER)),
                );

                if macro_btn.clicked() {
                    self.open_macro_dialog = true;
                }
            });
    }

    pub fn show_modals(
        &mut self,
        ctx: &egui::Context,
        btn_cfg: &mut ButtonConfig,
        macros: &[MacroItem],
        pending_apply: &mut bool,
    ) {
        self.show_keybind_modal(ctx, btn_cfg, pending_apply);
        self.show_macro_picker_modal(ctx, macros);
    }

    fn show_keybind_modal(
        &mut self,
        ctx: &egui::Context,
        btn_cfg: &mut ButtonConfig,
        pending_apply: &mut bool,
    ) {
        let Some(mut editor) = self.keybind_editor.take() else {
            return;
        };

        let mut keep_open = true;
        let mut confirmed = false;

        // Capture a pressed key when listening is active
        if editor.listening {
            let captured = ctx.input(|input| {
                for event in &input.events {
                    if let egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } = event
                    {
                        if let Some(hid_code) = egui_key_to_hid_usage(*key) {
                            let mut mod_bits = 0u8;
                            if modifiers.ctrl {
                                mod_bits |= 0x01;
                            }
                            if modifiers.shift {
                                mod_bits |= 0x02;
                            }
                            if modifiers.alt {
                                mod_bits |= 0x04;
                            }
                            if modifiers.command && !modifiers.ctrl {
                                mod_bits |= 0x08;
                            }
                            return Some((mod_bits, hid_code));
                        }
                    }
                }
                None
            });

            if let Some((mod_bits, hid_code)) = captured {
                editor.modifiers = mod_bits;
                editor.key = hid_code;
                editor.listening = false;
            }
        }

        egui::Window::new(format!("Assign Keybind — Button {}", editor.button_idx))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(360.0, 220.0))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);

                ui.label(
                    egui::RichText::new("Press any key on your keyboard, or choose one below:")
                        .color(COLOR_TEXT_SECONDARY)
                        .size(11.5),
                );

                // Interactive capture box
                let preview = if editor.key != 0 || editor.modifiers != 0 {
                    ButtonAction::KeyboardShortcut {
                        modifiers: editor.modifiers,
                        key: editor.key,
                    }
                    .label()
                } else {
                    "None".to_string()
                };

                let capture_label = if editor.listening {
                    format!("Listening... Press a key (current: {})", preview)
                } else {
                    format!("Bound: {}  (click to capture another key)", preview)
                };

                let capture_btn = ui.add_sized(
                    Vec2::new(ui.available_width(), 32.0),
                    egui::Button::new(
                        egui::RichText::new(capture_label)
                            .color(Color32::WHITE)
                            .strong()
                            .size(12.0),
                    )
                    .fill(if editor.listening {
                        Color32::from_rgb(0x4A, 0x12, 0x12)
                    } else {
                        COLOR_CARD_BG
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if editor.listening {
                            COLOR_ACCENT_RED
                        } else {
                            COLOR_HEADER_BORDER
                        },
                    )),
                );
                if capture_btn.clicked() {
                    editor.listening = !editor.listening;
                }

                // Manual key selector (useful if WM intercepts a key)
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Key:").size(12.0));
                    let selected_name = if editor.key == 0 {
                        "None"
                    } else {
                        hid_key_name(editor.key)
                    };
                    egui::ComboBox::from_id_salt("keybind_manual_key_combo")
                        .selected_text(selected_name)
                        .width(200.0)
                        .show_ui(ui, |ui| {
                            if ui.selectable_value(&mut editor.key, 0, "None").clicked() {
                                editor.listening = false;
                            }
                            for &(code, name) in SUPPORTED_HID_KEYS {
                                if ui.selectable_value(&mut editor.key, code, name).clicked() {
                                    editor.listening = false;
                                }
                            }
                        });
                });

                // Modifier checkboxes matching official shortcut.xml
                ui.horizontal(|ui| {
                    let mut ctrl = editor.modifiers & 0x01 != 0;
                    let mut shift = editor.modifiers & 0x02 != 0;
                    let mut alt = editor.modifiers & 0x04 != 0;
                    let mut win = editor.modifiers & 0x08 != 0;

                    if ui.checkbox(&mut ctrl, "Ctrl").changed() {
                        editor.modifiers = (editor.modifiers & !0x01) | if ctrl { 0x01 } else { 0 };
                    }
                    if ui.checkbox(&mut shift, "Shift").changed() {
                        editor.modifiers = (editor.modifiers & !0x02) | if shift { 0x02 } else { 0 };
                    }
                    if ui.checkbox(&mut alt, "Alt").changed() {
                        editor.modifiers = (editor.modifiers & !0x04) | if alt { 0x04 } else { 0 };
                    }
                    if ui.checkbox(&mut win, "Win").changed() {
                        editor.modifiers = (editor.modifiers & !0x08) | if win { 0x08 } else { 0 };
                    }
                });

                ui.separator();

                ui.horizontal(|ui| {
                    let can_apply = editor.key != 0 || editor.modifiers != 0;
                    let apply_btn = ui.add_enabled(
                        can_apply,
                        egui::Button::new(
                            egui::RichText::new("Apply").color(Color32::WHITE).strong(),
                        )
                        .fill(COLOR_ACCENT_RED)
                        .min_size(Vec2::new(80.0, 26.0)),
                    );
                    if apply_btn.clicked() {
                        confirmed = true;
                        keep_open = false;
                    }

                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("Cancel").color(COLOR_TEXT_PRIMARY))
                                .min_size(Vec2::new(80.0, 26.0)),
                        )
                        .clicked()
                    {
                        keep_open = false;
                    }
                });
            });

        if confirmed {
            if let Some(slot) = btn_cfg.action_mut(editor.button_idx) {
                *slot = ButtonAction::KeyboardShortcut {
                    modifiers: editor.modifiers,
                    key: editor.key,
                };
                *pending_apply = true;
            }
        } else if keep_open {
            self.keybind_editor = Some(editor);
        }
    }

    fn show_macro_picker_modal(&mut self, ctx: &egui::Context, macros: &[MacroItem]) {
        let Some(mut picker) = self.macro_picker.take() else {
            return;
        };

        let mut keep_open = true;
        let mut confirmed = false;

        if !macros.is_empty() && picker.selected_macro_idx >= macros.len() {
            picker.selected_macro_idx = macros.len() - 1;
        }

        egui::Window::new(format!("Assign Macro — Button {}", picker.button_idx))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(340.0, 240.0))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);

                ui.label(
                    egui::RichText::new(format!(
                        "Select a macro to upload and bind to Button {}:",
                        picker.button_idx
                    ))
                    .color(COLOR_TEXT_SECONDARY)
                    .size(11.5),
                );

                if macros.is_empty() {
                    ui.label(
                        egui::RichText::new("No macros configured yet. Create one in Macro Manager.")
                            .color(COLOR_TEXT_SECONDARY),
                    );
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(130.0)
                        .show(ui, |ui| {
                            for (idx, m) in macros.iter().enumerate() {
                                let label = format!("{} ({} events)", m.name, m.events.len());
                                if ui
                                    .selectable_label(picker.selected_macro_idx == idx, label)
                                    .clicked()
                                {
                                    picker.selected_macro_idx = idx;
                                }
                            }
                        });
                }

                ui.separator();

                ui.horizontal(|ui| {
                    let can_assign = macros
                        .get(picker.selected_macro_idx)
                        .is_some_and(|m| !m.events.is_empty() && !m.name.trim().is_empty());
                    let assign_btn = ui.add_enabled(
                        can_assign,
                        egui::Button::new(
                            egui::RichText::new("Assign & Upload")
                                .color(Color32::WHITE)
                                .strong(),
                        )
                        .fill(COLOR_ACCENT_RED)
                        .min_size(Vec2::new(115.0, 26.0)),
                    );
                    if assign_btn.clicked() {
                        confirmed = true;
                        keep_open = false;
                    }

                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("Macro Manager...").color(COLOR_TEXT_PRIMARY),
                            )
                            .min_size(Vec2::new(105.0, 26.0)),
                        )
                        .clicked()
                    {
                        self.macro_editor_button = Some(picker.button_idx);
                        self.open_macro_dialog = true;
                        keep_open = false;
                    }

                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("Cancel").color(COLOR_TEXT_PRIMARY))
                                .min_size(Vec2::new(70.0, 26.0)),
                        )
                        .clicked()
                    {
                        keep_open = false;
                    }
                });
            });

        if confirmed {
            self.pending_macro_upload = Some((picker.selected_macro_idx, picker.button_idx));
        } else if keep_open {
            self.macro_picker = Some(picker);
        }
    }
}

fn render_button_row(
    ui: &mut egui::Ui,
    idx: usize,
    action: &mut ButtonAction,
    selected: &mut Option<usize>,
    pending_apply: &mut bool,
    open_keybind_for: &mut Option<(usize, ButtonAction)>,
    open_macro_for: &mut Option<usize>,
) {
    ui.horizontal(|ui| {
        let is_selected = *selected == Some(idx);

        // Square badge with button index
        let (num_rect, num_resp) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), egui::Sense::click());
        if num_resp.clicked() {
            *selected = Some(idx);
        }
        let painter = ui.painter_at(num_rect);
        painter.rect_filled(
            num_rect,
            Rounding::same(3.0),
            if is_selected { COLOR_ACCENT_RED } else { Color32::from_rgb(0x25, 0x25, 0x25) },
        );
        painter.rect_stroke(
            num_rect,
            Rounding::same(3.0),
            Stroke::new(1.0_f32, if is_selected { COLOR_ACCENT_RED_HOVER } else { COLOR_HEADER_BORDER }),
        );
        painter.text(
            num_rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("{}", idx),
            egui::FontId::proportional(11.5),
            Color32::WHITE,
        );

        // Wide Dropdown Combo Button
        let combo_w = ui.available_width();
        egui::ComboBox::from_id_salt(format!("btn_combo_{}", idx))
            .selected_text(menu_label(*action))
            .height(330.0)
            .width(combo_w - 8.0)
            .show_ui(ui, |ui| {
                let is_keybind = matches!(action, ButtonAction::KeyboardShortcut { .. });
                if ui
                    .selectable_label(is_keybind, "Keyboard Key / Shortcut...")
                    .clicked()
                {
                    *open_keybind_for = Some((idx, *action));
                }

                let is_macro = matches!(action, ButtonAction::Macro { .. });
                if ui.selectable_label(is_macro, "Assign Macro...").clicked() {
                    *open_macro_for = Some(idx);
                }

                for &act in available_actions() {
                    let section = match act {
                        ButtonAction::LeftClick => "Mouse",
                        ButtonAction::DpiCycle => "DPI",
                        ButtonAction::MediaPlayer => "Media",
                        ButtonAction::BrowserHome => "Browser & apps",
                        _ => "",
                    };
                    if !section.is_empty() {
                        ui.separator();
                        ui.strong(section);
                    }
                    *pending_apply |= ui.selectable_value(action, act, act.label()).changed();
                }
                ui.separator();
                ui.strong("Shortcuts");
                for &(_, _, preset) in SHORTCUT_PRESETS {
                    *pending_apply |= ui
                        .selectable_value(action, preset, menu_label(preset))
                        .changed();
                }
            });
    });
}

/// Convert an `egui::Key` press into a USB HID Usage Page `0x07` keycode.
pub fn egui_key_to_hid_usage(key: egui::Key) -> Option<u8> {
    use egui::Key;
    match key {
        Key::A => Some(0x04),
        Key::B => Some(0x05),
        Key::C => Some(0x06),
        Key::D => Some(0x07),
        Key::E => Some(0x08),
        Key::F => Some(0x09),
        Key::G => Some(0x0A),
        Key::H => Some(0x0B),
        Key::I => Some(0x0C),
        Key::J => Some(0x0D),
        Key::K => Some(0x0E),
        Key::L => Some(0x0F),
        Key::M => Some(0x10),
        Key::N => Some(0x11),
        Key::O => Some(0x12),
        Key::P => Some(0x13),
        Key::Q => Some(0x14),
        Key::R => Some(0x15),
        Key::S => Some(0x16),
        Key::T => Some(0x17),
        Key::U => Some(0x18),
        Key::V => Some(0x19),
        Key::W => Some(0x1A),
        Key::X => Some(0x1B),
        Key::Y => Some(0x1C),
        Key::Z => Some(0x1D),
        Key::Num1 => Some(0x1E),
        Key::Num2 => Some(0x1F),
        Key::Num3 => Some(0x20),
        Key::Num4 => Some(0x21),
        Key::Num5 => Some(0x22),
        Key::Num6 => Some(0x23),
        Key::Num7 => Some(0x24),
        Key::Num8 => Some(0x25),
        Key::Num9 => Some(0x26),
        Key::Num0 => Some(0x27),
        Key::Enter => Some(0x28),
        Key::Escape => Some(0x29),
        Key::Backspace => Some(0x2A),
        Key::Tab => Some(0x2B),
        Key::Space => Some(0x2C),
        Key::Minus => Some(0x2D),
        Key::Equals => Some(0x2E),
        Key::OpenBracket => Some(0x2F),
        Key::CloseBracket => Some(0x30),
        Key::Backslash => Some(0x31),
        Key::Semicolon => Some(0x33),
        Key::Quote => Some(0x34),
        Key::Backtick => Some(0x35),
        Key::Comma => Some(0x36),
        Key::Period => Some(0x37),
        Key::Slash => Some(0x38),
        Key::F1 => Some(0x3A),
        Key::F2 => Some(0x3B),
        Key::F3 => Some(0x3C),
        Key::F4 => Some(0x3D),
        Key::F5 => Some(0x3E),
        Key::F6 => Some(0x3F),
        Key::F7 => Some(0x40),
        Key::F8 => Some(0x41),
        Key::F9 => Some(0x42),
        Key::F10 => Some(0x43),
        Key::F11 => Some(0x44),
        Key::F12 => Some(0x45),
        Key::Insert => Some(0x49),
        Key::Home => Some(0x4A),
        Key::PageUp => Some(0x4B),
        Key::Delete => Some(0x4C),
        Key::End => Some(0x4D),
        Key::PageDown => Some(0x4E),
        Key::ArrowRight => Some(0x4F),
        Key::ArrowLeft => Some(0x50),
        Key::ArrowDown => Some(0x51),
        Key::ArrowUp => Some(0x52),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_common_game_keys_to_hid_usages() {
        assert_eq!(egui_key_to_hid_usage(egui::Key::Num9), Some(0x26));
        assert_eq!(egui_key_to_hid_usage(egui::Key::F3), Some(0x3C));
        assert_eq!(egui_key_to_hid_usage(egui::Key::Space), Some(0x2C));
        assert_eq!(egui_key_to_hid_usage(egui::Key::Escape), Some(0x29));
    }
}
