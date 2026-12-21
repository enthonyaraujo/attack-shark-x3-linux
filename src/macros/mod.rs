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
            events: vec![],
            ..Self::default()
        }
    }

    pub(crate) fn copy_from_profile(items: &[Self], source: DeviceMacro) -> Self {
        let name = crate::config::unique_name(&source.name, items.iter().map(|m| m.name.as_str()));
        Self {
            id: crate::config::next_id("macro", items.iter().map(|m| m.id.as_str())),
            name,
            mode: source.mode,
            repeat_count: source.repeat_count,
            delay_ms: source.delay_ms,
            events: source.events,
        }
    }

    fn partner(&self, index: usize) -> Option<usize> {
        let event = self.events.get(index)?;
        // Chords may have other events between press and release.
        if event.is_release {
            self.events[..index]
                .iter()
                .rposition(|e| e.hid_usage == event.hid_usage)
        } else {
            self.events[index + 1..]
                .iter()
                .position(|e| e.hid_usage == event.hid_usage)
                .map(|i| index + 1 + i)
        }
    }

    pub(crate) fn remove_keystroke(&mut self, index: usize) {
        if let Some(other) = self.partner(index) {
            self.events.remove(index.max(other));
            self.events.remove(index.min(other));
        }
    }

    // Edits to overlapping keys are transactional. Never persist a half-press
    // or a duplicate press when moving, inserting or replacing events.
    fn edit(&mut self, update: impl FnOnce(&mut Vec<MacroEvent>)) -> anyhow::Result<()> {
        let mut draft = self.to_device_macro();
        update(&mut draft.events);
        draft.validate_draft()?;
        self.events = draft.events;
        Ok(())
    }

    pub(crate) fn replace_key(&mut self, index: usize, usage: u8) -> anyhow::Result<()> {
        let other = self
            .partner(index)
            .ok_or_else(|| anyhow::anyhow!("Select a key"))?;
        self.edit(|events| {
            events[index].hid_usage = usage;
            events[other].hid_usage = usage;
        })
    }

    pub(crate) fn insert(&mut self, index: usize, events: Vec<MacroEvent>) -> anyhow::Result<()> {
        anyhow::ensure!(index <= self.events.len(), "Invalid insertion point");
        self.edit(|items| {
            items.splice(index..index, events);
        })
    }

    pub(crate) fn move_event(&mut self, index: usize, to: usize) -> anyhow::Result<()> {
        anyhow::ensure!(
            index < self.events.len() && to < self.events.len(),
            "Select an event"
        );
        self.edit(|events| {
            let event = events.remove(index);
            events.insert(to, event);
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_preserve_chords_and_reject_an_unbalanced_change_atomically() {
        let mut item = MacroItem::default();
        item.insert(1, vec![MacroEvent::press(4), MacroEvent::release(4)])
            .unwrap();
        item.move_event(2, 3).unwrap();
        let original = item.events.clone();
        assert!(item.move_event(0, 3).is_err());
        assert!(item.replace_key(1, 6).is_err());
        assert_eq!(item.events, original);
        item.replace_key(2, 0xe0).unwrap();
        assert_eq!(item.events[0], MacroEvent::press(0xe0));
        assert_eq!(item.events[2], MacroEvent::release(0xe0));
        item.remove_keystroke(1);
        assert_eq!(
            item.events,
            [MacroEvent::press(0xe0), MacroEvent::release(0xe0)]
        );
    }

    #[test]
    fn mixed_delays_and_mouse_events_round_trip_without_affecting_legacy_keys() {
        let mut item = MacroItem::default();
        for key in 0xf1..=0xf5 {
            item.events
                .extend([MacroEvent::press(key), MacroEvent::release(key)]);
        }
        item.events[2].delay_ms = Some(1270);
        item.events[3].delay_ms = Some(20);
        let encoded = toml::to_string(&item).unwrap();
        let decoded: MacroItem = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded.events, item.events);
        let block = decoded.to_device_macro().build_block().unwrap();
        assert_eq!(&block[26..34], &[1, 6, 129, 6, 127, 241, 131, 241]);
        for delay in [0, 11, 1280, u32::MAX] {
            item.events[0].delay_ms = Some(delay);
            assert!(item.to_device_macro().build_block().is_err());
        }
    }

    #[test]
    fn fixed_mouse_sequence_matches_x3_encoder_and_preserves_requested_delays() {
        let mut item = MacroItem {
            delay_ms: 40,
            events: vec![
                MacroEvent::press(0xe1),
                MacroEvent::release(0xe1),
                MacroEvent::press(0xf5),
                MacroEvent::release(0xf5),
            ],
            ..Default::default()
        };
        for (event, ms) in item.events[1..].iter_mut().zip([70, 100, 50]) {
            event.delay_ms = Some(ms);
        }
        let sequence = item.to_device_macro();
        let (page, _, _) = sequence.build_chunks_for_block(7).unwrap();
        assert_eq!(&page[..9], &[9, 64, 7, 0, 0, 0, 0, 0, 1]);
        assert_eq!(
            &page[29..38],
            &[4, 5, 0xe1, 0x87, 0xe1, 11, 0xf5, 0x85, 0xf5]
        );
        assert_eq!(sequence.events[2].delay_ms, Some(100));
        assert_eq!(sequence.delay_ms, 40);
    }
}
