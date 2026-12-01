//! Battery and wireless sleep status decoding (Input Report `0x03`).
//!
//! Verified against both USBPcap captures and the official `X3.exe` / `hiddriver_1.dll`:
//! `03 10 40 <awake_flag> <level>`
//! - `buf[0] = 0x03`: status input report ID
//! - `buf[1] = 0x10`, `buf[2] = 0x40`: battery/sleep status opcode (`0x4010` LE;
//!   `0x50` is a config ACK and `0xFF` is a NACK/error)
//! - `buf[3]`: `0x00` when the mouse is asleep, non-zero (`0x01`) when awake
//! - `buf[4]`: discrete charge level `1..=10`, representing `10%..=100%` in 10% steps

use crate::protocol::constants::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryStatus {
    /// Discrete charge level reported by firmware (`1..=10`).
    pub level: u8,
    /// Battery percentage in 10% steps (`10..=100`).
    pub percentage: u8,
    /// True when the wireless mouse reports sleep state (`buf[3] == 0x00`).
    pub is_sleeping: bool,
}

impl BatteryStatus {
    /// Parse a 5-byte status input report: `03 10 40 <awake> <level>`.
    ///
    /// Ignores non-battery status frames such as configuration ACKs (`03 10 50 00 <id>`)
    /// and out-of-range levels (`0` or `> 10`), matching the official Windows driver.
    pub fn parse(buf: &[u8]) -> Option<Self> {
        if buf.len() < 5 {
            return None;
        }
        if buf[0] != STATUS_REPORT_ID
            || buf[1] != STATUS_KIND_BATTERY
            || buf[2] != STATUS_SUBKIND_BATTERY
        {
            return None;
        }

        let level = buf[4];
        if !(1..=10).contains(&level) {
            return None;
        }

        Some(Self {
            level,
            percentage: level * 10,
            is_sleeping: buf[3] == 0x00,
        })
    }
}
