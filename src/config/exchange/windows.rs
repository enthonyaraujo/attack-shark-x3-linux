//! Experimental X3.exe file layouts. Only copy modeled fields, never
//! process-specific data or unrecognized bytes from another installation.
//! See docs/reverse-engineering.md for addresses in the analyzed build.

use crate::buttons::{ButtonAction, SHORTCUT_PRESETS};
use crate::macros::{DeviceMacro, MacroEvent, MacroItem, PlaybackMode};
use crate::profiles::{MacroBinding, Profile};
use crate::protocol::{
    buttons::{
        button_hardware_macro_block, BTN_BACKWARD_SLOT, BTN_FORWARD_SLOT, BTN_LEFT_SLOT,
        BTN_MIDDLE_SLOT, BTN_RIGHT_SLOT,
    },
    LiftOffDistance, PollingRate,
};
use anyhow::{bail, ensure, Context, Result};

const MACRO_SIZE: usize = 0xf0;
const MAX_EVENTS: usize = 46;
const PROFILE_SIZE: usize = 0x80e0;
const BUTTONS: usize = 0x9a0;
const STRIDE: usize = 0x4f8;
const PHYSICAL: [usize; 5] = [
    BTN_LEFT_SLOT,
    BTN_RIGHT_SLOT,
    BTN_MIDDLE_SLOT,
    BTN_FORWARD_SLOT,
    BTN_BACKWARD_SLOT,
];
const FACTORY: [u8; 18] = [1, 2, 3, 6, 0x34, 8, 4, 5, 0x34, 0, 0, 0, 0, 0, 0, 0, 12, 11];
const POLLING: [PollingRate; 4] = [
    PollingRate::Hz125,
    PollingRate::Hz250,
    PollingRate::Hz500,
    PollingRate::Hz1000,
];

// Windows menu identifiers, distinct from the wire protocol. Other
// keyboard combinations use the custom shortcut fields in the button.
const ACTIONS: &[(u8, ButtonAction)] = {
    use ButtonAction::*;
    &[
        (0, ButtonOff),
        (1, LeftClick),
        (2, RightClick),
        (3, MiddleClick),
        (4, Forward),
        (5, Backward),
        (6, DpiCycle),
        (7, DpiUp),
        (8, DpiDown),
        (9, DoubleClick),
        (10, FireButton),
        (11, ScrollUp),
        (12, ScrollDown),
        (0x16, EasyAimDefault),
        (0x40, MediaPlayer),
        (0x41, PlayPause),
        (0x42, Stop),
        (0x43, PreviousTrack),
        (0x44, NextTrack),
        (0x45, VolumeUp),
        (0x46, VolumeDown),
        (0x47, Mute),
        (0x50, BrowserHome),
        (0x52, BrowserForward),
        (0x53, BrowserBackward),
        (0x54, BrowserStop),
        (0x55, BrowserRefresh),
        (0x56, BrowserSearch),
        (0x57, Email),
        (0x58, Calculator),
        (0x59, MyComputer),
    ]
};

fn actions() -> impl Iterator<Item = (u8, ButtonAction)> {
    ACTIONS
        .iter()
        .copied()
        .chain(SHORTCUT_PRESETS.iter().map(|&(id, _, action)| (id, action)))
}

// All offsets below are fixed within an exact-size record. No external
// index or count is used for slicing until after its bounds check.
fn word(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

fn put(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn name(data: &[u8]) -> Result<String> {
    let chars: Vec<_> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&v| u16::from_le_bytes(v))
        .take_while(|&c| c != 0)
        .collect();
    ensure!(chars.len() < data.len() / 2, "Unterminated X3 name");
    Ok(String::from_utf16(&chars)?)
}

fn write_name(data: &mut [u8], name: &str) -> Result<()> {
    ensure!(
        name.encode_utf16().count() < data.len() / 2,
        "Name too long for Windows. Shorten it or use TOML."
    );
    for (dst, value) in data
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(name.encode_utf16())
    {
        dst.copy_from_slice(&value.to_le_bytes());
    }
    Ok(())
}

fn read_events(data: &[u8], count: usize) -> Result<Vec<MacroEvent>> {
    ensure!(count <= MAX_EVENTS, "Windows supports at most 46 events");
    data.as_chunks::<4>()
        .0
        .iter()
        .take(count)
        .map(|record| {
            let mut event = match record[1] {
                1 => MacroEvent::press(record[0]),
                2 => MacroEvent::release(record[0]),
                _ => bail!("Invalid Windows event type"),
            };
            event.delay_ms = Some(u16::from_le_bytes([record[2], record[3]]).into());
            Ok(event)
        })
        .collect()
}

fn write_events(data: &mut [u8], sequence: &DeviceMacro) -> Result<()> {
    ensure!(
        sequence.events.len() <= MAX_EVENTS,
        "Windows supports at most 46 events. Use TOML."
    );
    for (dst, event) in data.as_chunks_mut::<4>().0.iter_mut().zip(&sequence.events) {
        let delay = event.delay_ms.unwrap_or(sequence.delay_ms) as u16;
        dst[0] = event.hid_usage;
        dst[1] = if event.is_release { 2 } else { 1 };
        dst[2..4].copy_from_slice(&delay.to_le_bytes());
    }
    Ok(())
}

pub(super) fn decode_macro(data: &[u8]) -> Result<MacroItem> {
    ensure!(data.len() == MACRO_SIZE, "Expected a 240-byte X3 macro");
    Ok(MacroItem {
        name: name(&data[..0x30])?,
        repeat_count: u8::try_from(word(data, 0x30).max(1))?,
        events: read_events(&data[0x38..], word(data, 0x34) as usize)?,
        ..Default::default()
    })
}

pub(super) fn encode_macro(item: &MacroItem) -> Result<Vec<u8>> {
    ensure!(
        item.mode == PlaybackMode::Fixed,
        "Windows stores playback mode in the profile. Use TOML or export the profile."
    );
    let mut data = vec![0; MACRO_SIZE];
    write_name(&mut data[..0x30], &item.name)?;
    put(&mut data, 0x30, item.repeat_count.into());
    put(&mut data, 0x34, item.events.len() as u32);
    write_events(&mut data[0x38..], &item.to_device_macro())?;
    Ok(data)
}

fn decode_buttons(data: &[u8], p: &mut Profile) -> Result<()> {
    for (slot, &factory) in FACTORY.iter().enumerate() {
        let start = BUTTONS + slot * STRIDE;
        let row = &data[start..start + STRIDE];
        ensure!(row[0] as usize == slot, "Unexpected X3 button layout");
        let Some(index) = PHYSICAL.iter().position(|&i| i == slot) else {
            ensure!(
                row[1] == factory,
                "Unsupported modification to a reserved button"
            );
            continue;
        };
        let button = index + 1;
        let action = match row[1] {
            0x10 => ButtonAction::KeyboardShortcut {
                key: row[3],
                modifiers: row[7],
            },
            0x11 => {
                let count = u16::from_le_bytes([row[0x44], row[0x45]]);
                let mode = PlaybackMode::try_from(u8::try_from(word(row, 0xc))?)
                    .map_err(anyhow::Error::msg)?;
                let sequence = DeviceMacro {
                    name: name(&row[0x10..0x40])?,
                    repeat_count: u8::try_from(word(row, 0x40).max(1))?,
                    mode,
                    events: read_events(&row[0x440..], count.into())?,
                    ..Default::default()
                };
                p.macro_bindings.push(MacroBinding { button, sequence });
                ButtonAction::Macro {
                    slot: button_hardware_macro_block(button).unwrap(),
                }
            }
            id => {
                actions()
                    .find(|&(code, _)| code == id)
                    .context("Unsupported X3 button action")?
                    .1
            }
        };
        *p.buttons.action_mut(button).unwrap() = action;
    }
    Ok(())
}

fn encode_buttons(data: &mut [u8], p: &Profile) -> Result<()> {
    for (slot, &factory) in FACTORY.iter().enumerate() {
        let start = BUTTONS + slot * STRIDE;
        let row = &mut data[start..start + STRIDE];
        row[0] = slot as u8;
        row[1] = factory;
        row[8..10].copy_from_slice(&0x232u16.to_le_bytes());
        put(row, 0x430, u32::MAX);
        put(row, 0x434, u32::MAX);
    }
    for (index, action) in p.buttons.actions().into_iter().enumerate() {
        let start = BUTTONS + PHYSICAL[index] * STRIDE;
        let row = &mut data[start..start + STRIDE];
        if let Some((id, _)) = actions().find(|&(_, a)| a == action) {
            row[1] = id;
        } else {
            match action {
                ButtonAction::KeyboardShortcut { modifiers, key } => {
                    row[1] = 0x10;
                    row[3] = key;
                    row[7] = modifiers;
                }
                ButtonAction::Macro { .. } => {
                    let m = &p
                        .macro_bindings
                        .iter()
                        .find(|b| b.button == index + 1)
                        .context("Missing sequence")?
                        .sequence;
                    row[1] = 0x11;
                    put(row, 0xc, m.mode as u32);
                    write_name(&mut row[0x10..0x40], &m.name)?;
                    put(row, 0x40, m.repeat_count.into());
                    row[0x44] = m.events.len() as u8;
                    write_events(&mut row[0x440..], m)?;
                }
                _ => bail!("Action has no exact Windows equivalent. Use TOML."),
            }
        }
    }
    Ok(())
}

pub(super) fn decode_profile(data: &[u8]) -> Result<Profile> {
    ensure!(
        data.len() == PROFILE_SIZE && word(data, 0x8a4) == 6,
        "Expected a six-stage X3 profile (32992 bytes)"
    );
    ensure!(
        word(data, 0x94c) == 0
            && word(data, 0x928) == 6
            && word(data, 0x95c) & 0xffffff == 0xff0000,
        "Unsupported Windows lighting or power settings"
    );
    let flag = |at| match word(data, at) {
        0 => Ok(false),
        1 => Ok(true),
        _ => bail!("Invalid X3 switch"),
    };
    let mut p = Profile {
        name: name(&data[..0xc8])?,
        polling_rate: *POLLING
            .get(word(data, 0x938) as usize)
            .context("Invalid polling rate")?,
        ..Default::default()
    };
    p.power.deep_sleep_minutes = u8::try_from(word(data, 0x92c))?;
    p.power.sleep_minutes = word(data, 0x930) as f32 / 2.;
    p.power.key_debounce_ms = u8::try_from(word(data, 0x958))?
        .checked_mul(2)
        .context("Invalid debounce")?;
    let sensor = &mut p.sensor;
    sensor.lod = if flag(0x8b4)? {
        LiftOffDistance::TwoMm
    } else {
        LiftOffDistance::OneMm
    };
    sensor.ripple_control = flag(0x940)?;
    sensor.angle_snap = flag(0x944)?;
    sensor.motion_sync = flag(0x948)?;
    sensor.active_stage = word(data, 0x934) as usize;
    let mut mask = 0u8;
    for i in 0..8 {
        let raw = word(data, 0x8c4 + 4 * i);
        ensure!(raw <= 520 && (i < 6 || raw == 0), "Unsupported DPI table");
        if i < 6 {
            sensor.dpi_stages[i] = raw * 50;
        }
        if flag(0x904 + 4 * i)? {
            mask |= 1 << i;
        }
        sensor.colors[i].copy_from_slice(&data[0x960 + 4 * i..0x963 + 4 * i]);
    }
    sensor.enabled_mask = Some(mask);
    decode_buttons(data, &mut p)?;
    Ok(p)
}

pub(super) fn encode_profile(p: &Profile) -> Result<Vec<u8>> {
    let s = &p.sensor;
    ensure!(
        s.dpi_stages.len() == 6 && p.power.key_debounce_ms.is_multiple_of(2),
        "Windows requires six DPI stages and even debounce values. Use TOML."
    );
    let mut data = vec![0; PROFILE_SIZE];
    write_name(&mut data[..0xc8], &p.name)?;
    // X3.exe initializes a blank profile at 0x4155E0.
    for (at, value) in [
        (0x898, 420),
        (0x89c, 3),
        (0x8a4, 6),
        (0x924, 8),
        (0x928, 6),
        (0x950, 3),
        (0x954, 1),
        (0x95c, 0xff0000),
        (0x8b4, s.lod as u32),
        (0x92c, p.power.deep_sleep_minutes.into()),
        (0x930, (p.power.sleep_minutes * 2.) as u32),
        (0x934, s.active_stage as u32),
        (
            0x938,
            POLLING.iter().position(|&r| r == p.polling_rate).unwrap() as u32,
        ),
        (0x940, s.ripple_control.into()),
        (0x944, s.angle_snap.into()),
        (0x948, s.motion_sync.into()),
        (0x958, (p.power.key_debounce_ms / 2).into()),
    ] {
        put(&mut data, at, value);
    }
    for (i, color) in [
        0xff, 0xff00, 0xff0000, 0xff00ff, 0xffff, 0xffffff, 0xffffff, 0x80ff,
    ]
    .into_iter()
    .enumerate()
    {
        put(&mut data, 0x980 + 4 * i, color);
    }
    for (i, &dpi) in s.dpi_stages.iter().enumerate() {
        put(&mut data, 0x8c4 + 4 * i, dpi / 50);
        put(&mut data, 0x8e4 + 4 * i, dpi / 50);
        put(
            &mut data,
            0x904 + 4 * i,
            ((s.enabled_mask.unwrap_or(63) >> i) & 1).into(),
        );
    }
    for (i, color) in s.colors.iter().enumerate() {
        data[0x960 + 4 * i..0x963 + 4 * i].copy_from_slice(color);
    }
    encode_buttons(&mut data, p)?;
    Ok(data)
}
