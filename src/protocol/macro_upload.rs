//! Report 0x09: Macro upload packets and 128-byte block formatting.

use crate::protocol::checksum::apply_macro_checksum;
use crate::protocol::constants::*;
use anyhow::{bail, Result};

/// A single key press or release event in a macro
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MacroEvent {
    pub is_release: bool,
    pub hid_usage: u8,
}

impl MacroEvent {
    pub fn press(hid_usage: u8) -> Self {
        Self {
            is_release: false,
            hid_usage,
        }
    }

    pub fn release(hid_usage: u8) -> Self {
        Self {
            is_release: true,
            hid_usage,
        }
    }

    fn to_bytes(self, ticks: u8) -> [u8; 2] {
        let flag = if self.is_release { 0x80 | ticks } else { ticks };
        [flag, self.hid_usage]
    }
}

/// First byte of the macro payload, independent of the target in the page header.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "u8", into = "u8")]
#[repr(u8)]
pub enum PlaybackMode {
    #[default]
    Fixed = 0,
    UntilKey = 1,
    WhileHeld = 2,
}

impl TryFrom<u8> for PlaybackMode {
    type Error = &'static str;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Fixed),
            1 => Ok(Self::UntilKey),
            2 => Ok(Self::WhileHeld),
            _ => Err("Invalid macro playback mode"),
        }
    }
}

impl From<PlaybackMode> for u8 {
    fn from(value: PlaybackMode) -> Self {
        value as u8
    }
}

pub(crate) fn one_repeat() -> u8 {
    1
}

/// A complete hardware macro ready for device upload
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceMacro {
    pub name: String,
    #[serde(alias = "slot", default)]
    pub mode: PlaybackMode,
    #[serde(default = "one_repeat")]
    pub repeat_count: u8,
    pub delay_ms: u32,
    pub events: Vec<MacroEvent>,
}

impl Default for DeviceMacro {
    fn default() -> Self {
        Self {
            name: "Default Macro".into(),
            mode: PlaybackMode::Fixed,
            repeat_count: 1,
            delay_ms: 10,
            events: Vec::new(),
        }
    }
}

impl DeviceMacro {
    /// Maximum number of events that fit in the 128-byte block (bytes 26..126 = 100 bytes / 2 = 50 events)
    pub const MAX_EVENTS: usize = 50;

    /// A cleared sequence is a valid editor draft, never an upload.
    pub(crate) fn validate_draft(&self) -> Result<()> {
        if self.events.len() > Self::MAX_EVENTS {
            bail!(
                "Macro exceeds maximum event capacity ({} > {})",
                self.events.len(),
                Self::MAX_EVENTS
            );
        }
        if self.repeat_count == 0 {
            bail!("Repeat count must be between 1 and 255");
        }
        if !(10..=1270).contains(&self.delay_ms) || !self.delay_ms.is_multiple_of(10) {
            bail!("Event delay must be 10 to 1270 ms in 10 ms steps");
        }
        let mut pressed = [false; 256];
        for (i, event) in self.events.iter().enumerate() {
            if !crate::protocol::buttons::SUPPORTED_HID_KEYS
                .iter()
                .any(|&(key, _)| key == event.hid_usage)
            {
                bail!("Unsupported key at position {}", i + 1);
            }
            let down = &mut pressed[event.hid_usage as usize];
            if *down != event.is_release {
                bail!("Unmatched key event at position {}", i + 1);
            }
            *down = !event.is_release;
        }

        if pressed.contains(&true) {
            bail!("Release all keys before the end of the sequence");
        }
        Ok(())
    }

    /// Build the 128-byte block
    pub fn build_block(&self) -> Result<[u8; MACRO_BLOCK_LEN]> {
        self.validate_draft()?;
        if self.events.is_empty() {
            bail!("Add a keystroke before uploading a macro");
        }
        let ticks = (self.delay_ms / 10) as u8;
        let mut block = [0u8; MACRO_BLOCK_LEN];
        block[0] = self.mode as u8;
        block[4] = if self.mode == PlaybackMode::Fixed {
            self.repeat_count
        } else {
            1
        };
        block[25] = self.events.len() as u8;
        for (i, event) in self.events.iter().enumerate() {
            let offset = 26 + i * 2;
            block[offset..offset + 2].copy_from_slice(&event.to_bytes(ticks));
        }
        apply_macro_checksum(&mut block);
        Ok(block)
    }

    /// Split the 128-byte block into 3 chunks of Report 0x09 using the default block ID (`0x08`).
    /// Chunk 0: 64 bytes (header 4 + payload 60)
    /// Chunk 1: 64 bytes (header 4 + payload 60)
    /// Chunk 2: 12 bytes (header 4 + payload 8)
    pub fn build_chunks(&self) -> Result<([u8; 64], [u8; 64], [u8; 12])> {
        self.build_chunks_for_block(MACRO_BLOCK_ID)
    }

    /// Split the 128-byte block into 3 chunks of Report 0x09 targeting a specific
    /// 1-based button macro slot (`block_id`: Left=1, Right=2, Middle=3, Forward=7, Backward=8).
    pub fn build_chunks_for_block(&self, block_id: u8) -> Result<([u8; 64], [u8; 64], [u8; 12])> {
        if !matches!(block_id, 1..=3 | 7 | 8) {
            bail!("Invalid target button block ID");
        }
        let block = self.build_block()?;

        // Chunk 0: 60 bytes of block (0..60)
        let mut chunk0 = [0u8; 64];
        chunk0[0] = REPORT_MACRO;
        chunk0[1] = 0x40; // 64 bytes
        chunk0[2] = block_id;
        chunk0[3] = 0x00; // chunk index 0
        chunk0[4..64].copy_from_slice(&block[0..60]);

        // Chunk 1: 60 bytes of block (60..120)
        let mut chunk1 = [0u8; 64];
        chunk1[0] = REPORT_MACRO;
        chunk1[1] = 0x40; // 64 bytes
        chunk1[2] = block_id;
        chunk1[3] = 0x01; // chunk index 1
        chunk1[4..64].copy_from_slice(&block[60..120]);

        // Chunk 2: remaining 8 bytes of block (120..128)
        let mut chunk2 = [0u8; 12];
        chunk2[0] = REPORT_MACRO;
        chunk2[1] = 0x0C; // 12 bytes
        chunk2[2] = block_id;
        chunk2[3] = 0x02; // chunk index 2
        chunk2[4..12].copy_from_slice(&block[120..128]);

        Ok((chunk0, chunk1, chunk2))
    }
}
