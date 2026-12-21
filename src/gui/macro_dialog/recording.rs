//! Only consume input delivered to the focused editor. Capture clicks inside
//! the pad, so operating Stop or Cancel never becomes part of the macro.

use crate::gui::buttons_panel::egui_key_to_hid_usage;
use crate::macros::{DeviceMacro, MacroEvent};
use anyhow::{bail, ensure, Result};
use eframe::egui::{Event, InputState, Key, Modifiers, PointerButton, Rect};

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Timing {
    #[default]
    Recorded,
    Default,
    Minimum,
}

pub(super) struct Recording {
    pub events: Vec<MacroEvent>,
    held: Vec<u8>,
    last: f64,
    timing: Timing,
    capacity: usize,
}

impl Recording {
    pub fn start(timing: Timing, existing: usize) -> Self {
        Self {
            events: Vec::new(),
            held: Vec::new(),
            last: 0.,
            timing,
            capacity: DeviceMacro::MAX_EVENTS.saturating_sub(existing),
        }
    }

    fn push(&mut self, usage: u8, pressed: bool, now: f64) -> Result<()> {
        if self.held.contains(&usage) == pressed {
            return Ok(());
        }
        if pressed {
            // Always reserve space for the matching releases.
            ensure!(
                self.events.len() + self.held.len() + 2 <= self.capacity,
                "Recording cancelled. The sequence would exceed 50 events."
            );
            self.held.push(usage);
        } else {
            self.held.retain(|&id| id != usage);
        }
        if self.timing == Timing::Recorded {
            if let Some(last) = self.events.last_mut() {
                let ticks = ((now - self.last) * 100.).round().clamp(1., 127.) as u32;
                last.delay_ms = Some(ticks * 10);
            }
        }
        let mut event = if pressed {
            MacroEvent::press(usage)
        } else {
            MacroEvent::release(usage)
        };
        if self.timing == Timing::Minimum {
            event.delay_ms = Some(10);
        }
        self.events.push(event);
        self.last = now;
        Ok(())
    }

    fn modifiers(&mut self, m: Modifiers, now: f64) -> Result<()> {
        for (usage, active) in [
            (0xe0, m.ctrl),
            (0xe1, m.shift),
            (0xe2, m.alt),
            (0xe3, m.mac_cmd),
        ] {
            self.push(usage, active, now)?;
        }
        Ok(())
    }

    pub fn capture(&mut self, input: &InputState, pad: Rect) -> Result<()> {
        ensure!(input.focused, "Recording cancelled after losing focus.");
        let now = input.time;
        for event in &input.events {
            match event {
                Event::WindowFocused(false)
                | Event::Key {
                    key: Key::Escape,
                    pressed: true,
                    ..
                } => bail!("Recording cancelled."),
                Event::Key {
                    key,
                    physical_key,
                    pressed,
                    repeat: false,
                    modifiers,
                    ..
                } => {
                    let usage = physical_key
                        .and_then(egui_key_to_hid_usage)
                        .or_else(|| egui_key_to_hid_usage(*key))
                        .ok_or_else(|| anyhow::anyhow!("Unsupported key. Recording cancelled."))?;
                    self.modifiers(*modifiers, now)?;
                    self.push(usage, *pressed, now)?;
                }
                // egui-winit consumes the press for these shortcuts. Never
                // inspect clipboard text or serialize it as keystrokes.
                Event::Copy | Event::Cut | Event::Paste(_) => {
                    self.modifiers(Modifiers::CTRL, now)?;
                    let usage = match event {
                        Event::Copy => 6,
                        Event::Cut => 27,
                        _ => 25,
                    };
                    self.push(usage, true, now)?;
                    self.push(usage, false, now)?;
                }
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers,
                } if pad.contains(*pos) || !pressed => {
                    let usage = match button {
                        PointerButton::Primary => 0xf1,
                        PointerButton::Secondary => 0xf2,
                        PointerButton::Middle => 0xf3,
                        PointerButton::Extra1 => 0xf4,
                        PointerButton::Extra2 => 0xf5,
                    };
                    if *pressed || self.held.contains(&usage) {
                        self.modifiers(*modifiers, now)?;
                        self.push(usage, *pressed, now)?;
                    }
                }
                _ => {}
            }
        }
        self.modifiers(input.modifiers, now)
    }

    pub fn finish(self) -> Result<Vec<MacroEvent>> {
        ensure!(
            self.held.is_empty(),
            "Release all keys before stopping. Recording discarded."
        );
        ensure!(!self.events.is_empty(), "No events recorded.");
        Ok(self.events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_quantizes_intervals_ignores_repeats_and_keeps_only_complete_sequences() {
        let mut rec = Recording::start(Timing::Recorded, 46);
        rec.push(4, true, 1.).unwrap();
        rec.push(4, true, 1.1).unwrap();
        rec.push(0xf5, true, 1.124).unwrap();
        rec.push(4, false, 1.125).unwrap();
        rec.push(0xf5, false, 4.).unwrap();
        let events = rec.finish().unwrap();
        assert_eq!(events.len(), 4);
        assert_eq!(events[0].delay_ms, Some(120));
        assert_eq!(events[1].delay_ms, Some(10));
        assert_eq!(events[2].delay_ms, Some(1270));
        assert_eq!(events[3].delay_ms, None);
        let mut rec = Recording::start(Timing::Default, 48);
        rec.push(4, true, 1.).unwrap();
        assert!(rec.push(5, true, 1.).is_err());
        assert!(rec.finish().is_err());
    }
}
