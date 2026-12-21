//! Configuration report delivery, with injectable I/O and waits for regression tests.

use super::manager::ConnectionType;
use crate::protocol::ApplyBurst;
use anyhow::{Context, Result};
use std::time::Duration;
use tracing::info;

pub(super) fn stalled(error: &anyhow::Error) -> bool {
    let io = match error.downcast_ref::<hidapi::HidError>() {
        Some(hidapi::HidError::IoError { error }) => Some(error),
        _ => error.downcast_ref::<std::io::Error>(),
    };
    if let Some(io) = io {
        return io.kind() == std::io::ErrorKind::BrokenPipe;
    }
    // hidapi's hidraw backend can drop errno and return only this string.
    error
        .root_cause()
        .to_string()
        .ends_with("ioctl (SFEATURE): Broken pipe")
}

// Both FA60 and FA61 can stall their first SET after a feature GET, even after a pause.
// Only retry the fixed lead-in, on the original handle, before any payload.
fn start(
    connection: ConnectionType,
    lead: &[u8],
    send: &mut impl FnMut(&[u8]) -> Result<()>,
    wait: &mut impl FnMut(Duration),
) -> Result<()> {
    if connection.is_connected() && lead == crate::protocol::build_commit_report() {
        for ms in [100, 500] {
            match send(lead) {
                Err(error) if stalled(&error) => {
                    tracing::debug!("Mouse stalled before 0x0C, waiting {ms} ms");
                    wait(Duration::from_millis(ms));
                }
                result => return result,
            }
        }
    }
    send(lead)
}

pub(super) fn send_burst(
    connection: ConnectionType,
    burst: &ApplyBurst,
    mut send: impl FnMut(&[u8]) -> Result<()>,
    mut wait: impl FnMut(Duration),
) -> Result<()> {
    // The receiver's polling rate stayed unchanged with 15 ms burst spacing.
    // Match the 500 ms reference-app pacing validated with evhz on hardware.
    // This waits between configuration reports; it does not slow input events.
    let report_delay = match connection {
        ConnectionType::Wireless24G => Duration::from_millis(500),
        _ => Duration::from_millis(15),
    };

    info!(?connection, delay_ms = report_delay.as_millis(),
        polling_report = ?burst.polling, "Sending configuration burst");

    start(connection, &burst.commit, &mut send, &mut wait)
        .context("Failed sending 0x0C Commit packet")?;
    wait(report_delay);
    for (report, name) in [
        (burst.sensor.as_slice(), "0x04 Sensor"),
        (burst.power.as_slice(), "0x05 Power"),
        (burst.polling.as_slice(), "0x06 Polling Rate"),
        (burst.buttons.as_slice(), "0x08 Buttons"),
    ] {
        send(report).with_context(|| format!("Failed sending {name} packet"))?;
        wait(report_delay);
    }

    info!("Configuration burst successfully sent to Attack Shark X3!");
    Ok(())
}

/// The X3 software binds the button before sending the three pages.
/// Wireless page 2 has a 12-byte logical length in a 64-byte transfer.
pub(super) fn send_macro(
    connection: ConnectionType,
    mapping: Option<&[u8]>,
    pages: [&[u8]; 3],
    mut send: impl FnMut(&[u8]) -> Result<()>,
    mut wait: impl FnMut(Duration),
) -> Result<()> {
    let wireless = connection == ConnectionType::Wireless24G;
    if let Some(mapping) = mapping {
        let delay = Duration::from_millis(if wireless { 500 } else { 15 });
        start(
            connection,
            &crate::protocol::build_commit_report(),
            &mut send,
            &mut wait,
        )
        .context("Starting button assignment")?;
        wait(delay);
        send(mapping).context("Sending button mapping")?;
        wait(delay);
    }
    for (i, page) in pages.iter().enumerate() {
        let mut packet = [0u8; 64];
        packet[..page.len()].copy_from_slice(page);
        if !wireless {
            packet[1] = 64;
        }
        send(&packet).with_context(|| format!("Sending macro page {i}"))?;
        wait(Duration::from_millis(if wireless { 1000 } else { 200 }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{ButtonConfig, PollingRate, PowerConfig, SensorConfig};
    use std::cell::Cell;

    #[test]
    fn macro_pages_follow_mapping_with_transport_specific_padding_and_delays() {
        let item = crate::macros::MacroItem::default().to_device_macro();
        let (a, b, c) = item.build_chunks_for_block(7).unwrap();
        for (connection, last_length, config_ms, page_ms) in [
            (ConnectionType::Wireless24G, 12, 500, 1000),
            (ConnectionType::WiredUsb, 64, 15, 200),
        ] {
            let mut writes = Vec::new();
            let mut waits = Vec::new();
            send_macro(
                connection,
                Some(&[8]),
                [&a, &b, &c],
                |p| {
                    writes.push(p.to_vec());
                    Ok(())
                },
                |ms| waits.push(ms),
            )
            .unwrap();
            assert_eq!(
                waits,
                [config_ms, config_ms, page_ms, page_ms, page_ms].map(Duration::from_millis)
            );
            assert_eq!(writes[4].len(), 64);
            assert_eq!(&writes[4][..4], &[9, last_length, 7, 2]);
            assert_eq!(&writes[4][4..12], &c[4..]);
            assert_eq!(&writes[4][12..], &[0; 52]);
        }
        let mut calls = 0;
        assert!(send_macro(
            ConnectionType::Wireless24G,
            Some(&[8]),
            [&a, &b, &c],
            |_| {
                calls += 1;
                anyhow::ensure!(calls != 3, "interrupted");
                Ok(())
            },
            |_| {}
        )
        .is_err());
        assert_eq!(calls, 3);
    }

    fn burst(rate: PollingRate) -> ApplyBurst {
        ApplyBurst::build(
            &SensorConfig::default(),
            &PowerConfig::default(),
            rate,
            &ButtonConfig::default(),
        )
        .unwrap()
    }

    fn assert_delivery(connection: ConnectionType, interval: Duration) {
        for rate in [
            PollingRate::Hz125,
            PollingRate::Hz250,
            PollingRate::Hz500,
            PollingRate::Hz1000,
        ] {
            let burst = burst(rate);
            let elapsed = Cell::new(Duration::ZERO);
            let mut writes = Vec::new();

            send_burst(
                connection,
                &burst,
                |report| {
                    writes.push((elapsed.get(), report.to_vec()));
                    Ok(())
                },
                |delay| elapsed.set(elapsed.get() + delay),
            )
            .unwrap();

            let reports = [
                burst.commit.as_slice(),
                burst.sensor.as_slice(),
                burst.power.as_slice(),
                burst.polling.as_slice(),
                burst.buttons.as_slice(),
            ];
            assert_eq!(writes.len(), reports.len());
            for (index, ((time, actual), expected)) in writes.iter().zip(reports).enumerate() {
                assert_eq!(actual, expected);
                assert_eq!(
                    *time,
                    interval * index as u32,
                    "{connection:?}: report 0x{:02X} sent too early",
                    expected[0]
                );
            }
            assert_eq!(elapsed.get(), interval * 5);
        }
    }

    #[test]
    fn a_stall_never_replays_payloads_or_custom_headers() {
        for connection in [ConnectionType::Wireless24G, ConnectionType::WiredUsb] {
            check_stall_at_each_report(connection);
        }
    }

    fn check_stall_at_each_report(connection: ConnectionType) {
        let mut burst = burst(PollingRate::Hz500);
        for at in [1, 2, 3, 4, 0] {
            if at == 0 {
                burst.commit[2] = 0;
            }
            let mut calls = 0;
            let result = send_burst(
                connection,
                &burst,
                |_| {
                    calls += 1;
                    if calls == at + 1 {
                        return Err(std::io::Error::from_raw_os_error(32).into());
                    }
                    Ok(())
                },
                |_| {},
            );
            assert!(result.is_err());
            assert_eq!(calls, at + 1);
        }
    }

    #[test]
    fn wireless_configuration_leaves_receiver_time_to_process_each_report() {
        assert_delivery(ConnectionType::Wireless24G, Duration::from_millis(500));
    }

    #[test]
    fn wired_configuration_keeps_existing_delivery_timing() {
        assert_delivery(ConnectionType::WiredUsb, Duration::from_millis(15));
    }

    #[test]
    fn failed_polling_write_stops_before_buttons_and_reports_the_failure() {
        let burst = burst(PollingRate::Hz125);
        let mut writes = Vec::new();
        let mut waits = Vec::new();
        let result = send_burst(
            ConnectionType::Wireless24G,
            &burst,
            |report| {
                writes.push(report[0]);
                anyhow::ensure!(report[0] != 0x06, "device disconnected");
                Ok(())
            },
            |delay| waits.push(delay),
        );

        let error = result.unwrap_err();
        assert_eq!(writes, [0x0C, 0x04, 0x05, 0x06]);
        assert_eq!(waits.len(), 3);
        assert!(error.to_string().contains("0x06 Polling Rate"));
        assert!(format!("{error:#}").contains("device disconnected"));
    }
}
