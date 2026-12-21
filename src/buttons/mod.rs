//! Button configuration domain model.

pub use crate::protocol::buttons::{ButtonAction, ButtonConfig};

/// List of standard available button actions for GUI selector
pub fn available_actions() -> &'static [ButtonAction] {
    &[
        ButtonAction::LeftClick,
        ButtonAction::RightClick,
        ButtonAction::MiddleClick,
        ButtonAction::Forward,
        ButtonAction::Backward,
        ButtonAction::DoubleClick,
        ButtonAction::FireButton,
        ButtonAction::ScrollUp,
        ButtonAction::ScrollDown,
        ButtonAction::DpiCycle,
        ButtonAction::DpiUp,
        ButtonAction::DpiDown,
        ButtonAction::EasyAimDefault,
        ButtonAction::MediaPlayer,
        ButtonAction::PlayPause,
        ButtonAction::Stop,
        ButtonAction::PreviousTrack,
        ButtonAction::NextTrack,
        ButtonAction::Mute,
        ButtonAction::VolumeUp,
        ButtonAction::VolumeDown,
        ButtonAction::BrowserHome,
        ButtonAction::BrowserForward,
        ButtonAction::BrowserBackward,
        ButtonAction::BrowserStop,
        ButtonAction::BrowserRefresh,
        ButtonAction::BrowserSearch,
        ButtonAction::Email,
        ButtonAction::Calculator,
        ButtonAction::MyComputer,
        ButtonAction::ButtonOff,
    ]
}

/// X3.exe uses ordinary shortcuts for these menu entries. A custom binding
/// with the same bytes is indistinguishable on readback.
pub const SHORTCUT_PRESETS: &[(&str, ButtonAction)] = &[
    ("Browser Favorites", shortcut(3, 0x12)),
    ("Cut", shortcut(1, 0x1B)),
    ("Copy", shortcut(1, 0x06)),
    ("Paste", shortcut(1, 0x19)),
    ("Open", shortcut(1, 0x12)),
    ("Save", shortcut(1, 0x16)),
    ("Find", shortcut(1, 0x09)),
    ("Redo", shortcut(1, 0x1C)),
    ("Select All", shortcut(1, 0x04)),
    ("Print", shortcut(1, 0x13)),
    ("Close Window", shortcut(4, 0x3D)),
    ("Swap Windows", shortcut(4, 0x2B)),
    ("Show Desktop", shortcut(8, 0x07)),
    ("Run Command", shortcut(8, 0x15)),
    ("Lock PC", shortcut(8, 0x0F)),
    ("Screen Capture", shortcut(10, 0x16)),
];

const fn shortcut(modifiers: u8, key: u8) -> ButtonAction {
    ButtonAction::KeyboardShortcut { modifiers, key }
}

pub fn menu_label(action: ButtonAction) -> String {
    match SHORTCUT_PRESETS.iter().find(|(_, a)| *a == action) {
        Some((label, _)) => format!("{label} ({})", action.label()),
        None => action.label(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::build_buttons_report;
    use std::collections::HashSet;

    #[test]
    fn windows_menu_commands_are_distinct_and_round_trip() {
        let commands: Vec<_> = available_actions()
            .iter()
            .copied()
            .chain(SHORTCUT_PRESETS.iter().map(|(_, action)| *action))
            .collect();
        // The other two entries open the shortcut editor and the macro picker.
        assert_eq!(commands.len() + 2, 49);
        let mut seen = HashSet::new();
        for action in commands {
            let bytes = action.to_bytes();
            assert!(seen.insert(bytes), "Duplicate command {action:?}");
            assert_eq!(ButtonAction::from_bytes(bytes), action);
            let report = build_buttons_report(&ButtonConfig {
                button5_backward: action,
                ..Default::default()
            })
            .unwrap();
            assert_eq!(report[24..27], bytes);
        }
        assert_eq!(ButtonAction::EasyAimDefault.to_bytes(), [16, 0, 3]);
        assert_eq!(menu_label(shortcut(1, 6)), "Copy (Ctrl+C)");
        assert_eq!(menu_label(shortcut(10, 22)), "Screen Capture (Shift+Win+S)");
    }

    #[test]
    fn old_mappings_keep_their_original_wire_bytes() {
        for action in [
            ButtonAction::EasyAim,
            ButtonAction::Raw(0x19, 0, 0),
            ButtonAction::Raw(0x20, 0x01, 0x02),
        ] {
            let bytes = action.to_bytes();
            assert_eq!(ButtonAction::from_bytes(bytes).to_bytes(), bytes);
            let report = build_buttons_report(&ButtonConfig {
                button4_forward: action,
                ..Default::default()
            })
            .unwrap();
            assert_eq!(report[21..24], bytes);
        }
    }
}
