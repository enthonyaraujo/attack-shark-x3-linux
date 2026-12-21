//! Experimental Beken mailbox. Only request known reports, never send config payloads.
use super::manager::{ConnectionType, HidBackend, HidHandle};
use crate::protocol::{buttons::*, checksum::verify_checksum, sensor::raw_to_dpi, *};
use anyhow::{bail, ensure, Context, Result};
use std::time::Duration;
use tracing::debug;

const MAILBOX: u8 = 0xa0;
const VERSION: u8 = 0x0b;

const RETRY_DELAY: Duration = Duration::from_millis(100);
const PROCESSING: Duration = Duration::from_millis(500);
const STATUS_POLLS: usize = 10;

// The Linux hidraw backend commonly wraps ioctl failures in a text-only
// HidApiError. Stop on a known disconnect even if the path reappears.
fn terminal_error(error: &anyhow::Error) -> bool {
    use std::io::{Error, ErrorKind};
    let io = match error.downcast_ref::<hidapi::HidError>() {
        Some(hidapi::HidError::IoError { error }) => Some(error),
        _ => error.downcast_ref::<Error>(),
    };
    if let Some(io) = io {
        return matches!(
            io.kind(),
            ErrorKind::PermissionDenied | ErrorKind::NotFound | ErrorKind::NotConnected
        ) || io.raw_os_error() == Some(19); // Linux ENODEV
    }
    let detail = error.root_cause().to_string();
    [
        "No such device",
        "Permission denied",
        "Device not connected",
    ]
    .iter()
    .any(|reason| detail.ends_with(reason))
}

fn request<const N: usize>(
    dev: &dyn HidHandle,
    backend: &dyn HidBackend,
    connection: ConnectionType,
    id: u8,
) -> Result<[u8; N]> {
    // Both transports request the logical size. Only FA60 adds two bytes
    // to the reply and its declared size. Checksum offsets stay the same.
    let logical_len = N - 2;
    let reply_len = match connection {
        ConnectionType::WiredUsb => logical_len,
        ConnectionType::Wireless24G => N,
        _ => bail!("Mouse disconnected before read"),
    };
    let query = [MAILBOX, id, logical_len as u8, 0, 1, 0, 0, 0];
    // A GET can stall the next SET on either transport. Share the stall budget
    // across both exchanges, and only ever resend this read-only request.
    let mut stalls_left = 2;
    let mut retried = false;
    loop {
        while let Err(error) = dev.send_feature_report(&query) {
            if stalls_left == 0 || terminal_error(&error) {
                return Err(error)
                    .with_context(|| format!("Requesting report 0x{id:02X} via 0xA0"));
            }
            stalls_left -= 1;
            debug!("Retrying 0xA0 request for 0x{id:02X} after {error}");
            backend.wait(if stalls_left == 0 { PROCESSING } else { RETRY_DELAY });
        }
        // Only the initial firmware handshake gets extra time to wake up.
        let polls = if retried && id == VERSION {
            2 * STATUS_POLLS
        } else {
            STATUS_POLLS
        };
        match receive(dev, backend, id, polls, reply_len) {
            Err(error) if !retried && !terminal_error(&error) => {
                retried = true;
                backend.wait(RETRY_DELAY);
                debug!("Retrying 0xA0 exchange for 0x{id:02X} after {error:#}");
            }
            result => return result,
        }
    }
}

// Only transport and framing errors are retried. Decoding and validation
// happen outside this loop so an unsupported device cannot pass by retrying.
fn receive<const N: usize>(
    dev: &dyn HidHandle,
    backend: &dyn HidBackend,
    id: u8,
    polls: usize,
    reply_len: usize,
) -> Result<[u8; N]> {
    let mut status = [0; 8];
    let mut invalid = None;
    for attempt in 0..polls {
        backend.wait(if attempt == 0 {
            PROCESSING
        } else {
            RETRY_DELAY
        });
        status = [MAILBOX, 0, 0, 0, 0, 0, 0, 0];
        let n = dev
            .get_feature_report(&mut status)
            .with_context(|| format!("Reading 0xA0 status for 0x{id:02X}"))?;
        if n < 2 || status[..2] != [MAILBOX, 1] {
            continue;
        }
        let mut frame = [0; N];
        frame[0] = id;
        let n = dev
            .get_feature_report(&mut frame[..reply_len])
            .with_context(|| format!("Reading feature 0x{id:02X}"))?;
        if n == reply_len && frame[..3] == [id, reply_len as u8, PROFILE_INDEX] {
            return Ok(frame);
        }
        // A0 01 can precede the matching data. Poll again within the same
        // budget before issuing another request, always with fresh buffers.
        debug!(
            "Discarding 0x{id:02X} response ({n}/{reply_len} bytes, header {:02X?})",
            &frame[..n.min(3)]
        );
        invalid = Some((n, [frame[0], frame[1], frame[2]]));
    }
    if let Some((n, header)) = invalid {
        bail!(
            "Unexpected or short 0x{id:02X} reply ({n}/{reply_len} bytes, header {:02X?})",
            &header[..n.min(3)]
        );
    }
    bail!("0xA0 not ready for 0x{id:02X} after {polls} attempts (last status {status:02X?})")
}

#[derive(Debug, Clone, PartialEq)]
pub struct MouseSettings {
    pub firmware: u16,
    pub polling_rate: PollingRate,
    pub sensor: SensorConfig,
    pub power: PowerConfig,
    pub buttons: ButtonConfig,
}

pub(super) fn probe(
    dev: &dyn HidHandle,
    backend: &dyn HidBackend,
    connection: ConnectionType,
) -> Result<MouseSettings> {
    let version = request::<10>(dev, backend, connection, VERSION)?;
    let firmware = u16::from_be_bytes([version[3], version[4]]);
    ensure!(
        version[3] == 0x10,
        "Unsupported firmware signature 0x{firmware:04X}"
    );
    let poll = request::<{ LEN_REPORT_POLLING + 2 }>(dev, backend, connection, REPORT_POLLING)?;
    ensure!(poll[4] == !poll[3], "Invalid polling complement");
    let polling_rate = PollingRate::from_wire_code(poll[3]).context("Unknown polling code")?;
    ensure!(
        build_polling_report(polling_rate)[3..] == poll[3..LEN_REPORT_POLLING],
        "Unrecognized polling data"
    );
    let dpi = request::<{ LEN_REPORT_SENSOR + 2 }>(dev, backend, connection, REPORT_SENSOR)?;
    let sensor = decode_sensor(&dpi)?;
    let energy = request::<{ LEN_REPORT_POWER + 2 }>(dev, backend, connection, REPORT_POWER)?;
    let power = decode_power(&energy)?;
    let mapping = request::<{ LEN_REPORT_BUTTONS + 2 }>(dev, backend, connection, REPORT_BUTTONS)?;
    let buttons = decode_buttons(&mapping)?;
    debug!("Verified all five {connection:?} reports for firmware 0x{firmware:04X}");
    Ok(MouseSettings {
        firmware,
        polling_rate,
        sensor,
        power,
        buttons,
    })
}

// Reject layouts we cannot write back losslessly. Other mice share the FA60 PID.
fn decode_sensor(d: &[u8; LEN_REPORT_SENSOR + 2]) -> Result<SensorConfig> {
    ensure!(verify_checksum(d, CHECK_OFFSET_SENSOR), "Bad DPI checksum");
    ensure!(
        // Six X3 stages. build_sensor_report also checks that the active
        // stage is enabled, and the byte comparison protects unused slots.
        d[49] == 1 && d[5] & !0x3f == 0 && (1..=6).contains(&d[24]),
        "Unsupported X3 DPI layout"
    );
    let sensor = SensorConfig {
        lod: if d[3] == 0 {
            LiftOffDistance::OneMm
        } else {
            LiftOffDistance::TwoMm
        },
        ripple_control: d[4] != 0,
        enabled_mask: Some(d[5]),
        angle_snap: d[6] != 0,
        motion_sync: d[7] != 0,
        dpi_stages: (0..6)
            .map(|i| raw_to_dpi(u16::from_le_bytes([d[8 + i], d[16 + i]])))
            .collect(),
        active_stage: usize::from(d[24] - 1),
        colors: d[25..49].as_chunks::<3>().0.to_vec(),
    };
    ensure!(
        build_sensor_report(&sensor)?[3..] == d[3..LEN_REPORT_SENSOR],
        "Unrecognized DPI data"
    );
    Ok(sensor)
}

fn decode_power(d: &[u8; LEN_REPORT_POWER + 2]) -> Result<PowerConfig> {
    ensure!(verify_checksum(d, CHECK_OFFSET_POWER), "Bad power checksum");
    let power = PowerConfig {
        deep_sleep_minutes: (d[4] & 0xf0) | (d[5] >> 4),
        sleep_minutes: f32::from(d[9]) / 2.0,
        key_debounce_ms: d[10].checked_mul(2).context("Invalid debounce")?,
    };
    ensure!(
        build_power_report(&power)?[3..] == d[3..LEN_REPORT_POWER],
        "Unrecognized power data"
    );
    Ok(power)
}

fn decode_buttons(d: &[u8; LEN_REPORT_BUTTONS + 2]) -> Result<ButtonConfig> {
    ensure!(
        verify_checksum(d, CHECK_OFFSET_BUTTONS),
        "Bad button checksum"
    );
    let action = |slot: usize| {
        let i = 3 + slot * 3;
        ButtonAction::from_bytes([d[i], d[i + 1], d[i + 2]])
    };
    let buttons = ButtonConfig {
        button1_left: action(BTN_LEFT_SLOT),
        button2_right: action(BTN_RIGHT_SLOT),
        button3_middle: action(BTN_MIDDLE_SLOT),
        button4_forward: action(BTN_FORWARD_SLOT),
        button5_backward: action(BTN_BACKWARD_SLOT),
    };
    ensure!(
        build_buttons_report(&buttons)?[3..] == d[3..LEN_REPORT_BUTTONS],
        "Unrecognized button table"
    );
    Ok(buttons)
}

#[cfg(test)]
pub(super) const CAPTURED_DPI: [u8; 58] = [
    4, 58, 1, 0, 0, 63, 0, 0, 15, 19, 47, 63, 99, 7, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 1, 255, 0, 0, 0,
    255, 0, 0, 0, 255, 255, 255, 0, 0, 255, 255, 255, 0, 255, 255, 64, 0, 255, 255, 255, 1, 14,
    112, 0, 0, 0, 0, 0, 0,
];

#[cfg(test)]
pub(super) const CAPTURED_POWER: [u8; 17] =
    [5, 17, 1, 0, 3, 168, 0, 0, 255, 1, 4, 1, 175, 0, 0, 0, 0];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::checksum::apply_checksum;

    #[test]
    fn stage_masks_require_an_enabled_active_stage_and_no_foreign_slots() {
        let mut dpi = CAPTURED_DPI;
        dpi[25..28].copy_from_slice(&[12, 34, 56]);
        for mask in 0..=255 {
            dpi[5] = mask;
            apply_checksum(&mut dpi, CHECK_OFFSET_SENSOR);
            let decoded = decode_sensor(&dpi);
            assert_eq!(decoded.is_ok(), mask <= 63 && mask & 1 == 1);
            if let Ok(sensor) = decoded {
                assert_eq!(sensor.colors[0], [12, 34, 56]);
                assert_eq!(sensor.enabled_mask, Some(mask));
            }
        }
    }

    #[test]
    fn decodes_fa60_capture_and_rejects_damaged_and_foreign_blocks() {
        let mut dpi = CAPTURED_DPI;
        let sensor = decode_sensor(&dpi).unwrap();
        assert_eq!(sensor.dpi_stages, [800, 1000, 2400, 3200, 5000, 26000]);
        assert_eq!(sensor.active_stage, 0);
        assert_eq!(sensor.lod, LiftOffDistance::OneMm);
        dpi[49] = 2;
        assert!(decode_sensor(&dpi).is_err());
        apply_checksum(&mut dpi, CHECK_OFFSET_SENSOR);
        assert!(decode_sensor(&dpi).is_err());

        let mut power = CAPTURED_POWER;
        assert_eq!(
            decode_power(&power).unwrap(),
            PowerConfig {
                sleep_minutes: 0.5,
                deep_sleep_minutes: 10,
                key_debounce_ms: 8,
            }
        );
        power[10] = 255;
        apply_checksum(&mut power, CHECK_OFFSET_POWER);
        assert!(decode_power(&power).is_err());

        let mut buttons = [0; LEN_REPORT_BUTTONS + 2];
        buttons[..LEN_REPORT_BUTTONS]
            .copy_from_slice(&build_buttons_report(&ButtonConfig::default()).unwrap());
        buttons[1] += 2;
        buttons[12] = 0x42;
        apply_checksum(&mut buttons, CHECK_OFFSET_BUTTONS);
        assert!(decode_buttons(&buttons).is_err());
    }
}
