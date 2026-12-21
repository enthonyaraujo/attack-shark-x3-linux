//! Macro management domain model.

pub use crate::protocol::macro_upload::{DeviceMacro, MacroEvent, PlaybackMode};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MacroItem {
    pub id: String,
    pub name: String,
    #[serde(alias = "slot", default)]
    pub mode: PlaybackMode,
    #[serde(default = "crate::protocol::macro_upload::one_repeat")]
    pub repeat_count: u8,
    pub events: Vec<MacroEvent>,
    pub delay_ms: u32,
}

impl Default for MacroItem {
    fn default() -> Self {
        Self {
            id: "macro_1".into(),
            name: "Macro 1".into(),
            mode: PlaybackMode::Fixed,
            repeat_count: 1,
            events: vec![
                MacroEvent::press(0x06), // 'C' key
                MacroEvent::release(0x06),
            ],
            delay_ms: 10,
        }
    }
}

impl MacroItem {
    pub(crate) fn new_in(items: &[Self]) -> Self {
        let id = crate::config::next_id("macro", items.iter().map(|m| m.id.as_str()));
        Self {
            name: format!("Macro {}", &id["macro_".len()..]),
            id,
            ..Self::default()
        }
    }

    pub(crate) fn remove_keystroke(&mut self, index: usize) {
        let event = self.events[index];
        // Chords may have other events between press and release.
        let partner = if event.is_release {
            self.events[..index]
                .iter()
                .rposition(|e| e.hid_usage == event.hid_usage)
        } else {
            self.events[index + 1..]
                .iter()
                .position(|e| e.hid_usage == event.hid_usage)
                .map(|i| index + 1 + i)
        };
        if let Some(other) = partner {
            self.events.remove(index.max(other));
            self.events.remove(index.min(other));
        }
    }

    pub fn to_device_macro(&self) -> DeviceMacro {
        DeviceMacro {
            name: self.name.clone(),
            mode: self.mode,
            repeat_count: self.repeat_count,
            delay_ms: self.delay_ms,
            events: self.events.clone(),
        }
    }
}
