//! Integration tests for Attack Shark X3 HID Protocol.

use attack_shark_x3::protocol::{
    battery::BatteryStatus,
    buttons::{build_buttons_report, ButtonAction, ButtonConfig},
    checksum::{verify_checksum, verify_macro_checksum},
    constants::*,
    macro_upload::{DeviceMacro, MacroEvent},
    polling::{build_commit_report, build_polling_report},
    power::{build_power_report, PowerConfig},
    sensor::{build_sensor_report, dpi_to_raw, raw_to_dpi, SensorConfig},
    ApplyBurst,
};

#[test]
fn test_dpi_conversion() {
    assert_eq!(dpi_to_raw(800).unwrap(), 15);
    assert_eq!(dpi_to_raw(1600).unwrap(), 31);
    assert_eq!(dpi_to_raw(2400).unwrap(), 47);
    assert_eq!(dpi_to_raw(3200).unwrap(), 63);
    assert_eq!(dpi_to_raw(6400).unwrap(), 127);
    assert_eq!(dpi_to_raw(26000).unwrap(), 519); // 0x0207 -> low 0x07, high 0x02

    // Roundtrip tests
    for dpi in (50..=26000).step_by(50) {
        let raw = dpi_to_raw(dpi).unwrap();
        assert_eq!(raw_to_dpi(raw), dpi);
    }
}

#[test]
fn test_sensor_report_building_and_checksum() {
    let config = SensorConfig::default();
    let report = build_sensor_report(&config).unwrap();

    assert_eq!(report.len(), LEN_REPORT_SENSOR);
    assert_eq!(report[0], REPORT_SENSOR);
    assert_eq!(report[1], 56);
    assert_eq!(report[2], 0x01); // Profile index

    // Verify low bytes: 800 (15 = 0x0f), 1600 (31 = 0x1f), 2400 (47 = 0x2f), 3200 (63 = 0x3f), 5000 (99 = 0x63), 26000 (0x07)
    assert_eq!(report[8], 0x0F);
    assert_eq!(report[9], 0x1F);
    assert_eq!(report[10], 0x2F);
    assert_eq!(report[11], 0x3F);
    assert_eq!(report[12], 0x63);
    assert_eq!(report[13], 0x07);

    // Verify high bytes: 26000 is 519 = 0x0207 -> high byte is 0x02
    assert_eq!(report[16], 0x00);
    assert_eq!(report[21], 0x02);

    // Verify active stage is 1-based on the wire (active_stage 0 => 1 on wire)
    assert_eq!(report[24], 1);

    // Verify constant at byte 49
    assert_eq!(report[49], 0x01);

    // Verify checksum
    assert!(verify_checksum(&report, CHECK_OFFSET_SENSOR));
}

#[test]
fn test_power_report_building_and_checksum() {
    let config = PowerConfig {
        sleep_minutes: 5.0,
        deep_sleep_minutes: 30,
        key_debounce_ms: 4,
    };
    let report = build_power_report(&config).unwrap();

    assert_eq!(report.len(), LEN_REPORT_POWER);
    assert_eq!(report[0], REPORT_POWER);
    assert_eq!(report[1], 15);
    assert_eq!(report[2], 0x01);

    // Deep sleep 30 (0x1E) split: (30 & 0xF0) | 0x03 = 0x13; ((30 & 0x0F) << 4) | 0x08 = 0xE8
    assert_eq!(report[4], 0x13);
    assert_eq!(report[5], 0xE8);

    // Sleep 5.0 min * 2 = 10 (0x0A)
    assert_eq!(report[9], 10);

    // Debounce 4 ms / 2 = 2
    assert_eq!(report[10], 2);

    // Verify checksum
    assert!(verify_checksum(&report, CHECK_OFFSET_POWER));
}

#[test]
fn test_polling_rate_reports() {
    let r1000 = build_polling_report(PollingRate::Hz1000);
    assert_eq!(r1000[0], REPORT_POLLING);
    assert_eq!(r1000[1], 9);
    assert_eq!(r1000[3], 0x01);
    assert_eq!(r1000[4], 0xFE);

    let r500 = build_polling_report(PollingRate::Hz500);
    assert_eq!(r500[3], 0x02);
    assert_eq!(r500[4], 0xFD);

    let r250 = build_polling_report(PollingRate::Hz250);
    assert_eq!(r250[3], 0x04);
    assert_eq!(r250[4], 0xFB);

    let r125 = build_polling_report(PollingRate::Hz125);
    assert_eq!(r125[3], 0x08);
    assert_eq!(r125[4], 0xF7);
}

#[test]
fn test_commit_report() {
    let commit = build_commit_report();
    assert_eq!(commit.len(), 10);
    assert_eq!(commit[0], REPORT_COMMIT);
    assert_eq!(commit[1], 10);
    assert_eq!(&commit[2..6], &[0x01, 0xFE, 0x01, 0xFE]);
}

#[test]
fn test_buttons_report_building_and_checksum() {
    let mut config = ButtonConfig::default();
    config.button4_forward = ButtonAction::KeyboardShortcut {
        modifiers: 0x01, // Ctrl
        key: 0x1B,       // 'X'
    };

    let report = build_buttons_report(&config).unwrap();
    assert_eq!(report.len(), LEN_REPORT_BUTTONS);
    assert_eq!(report[0], REPORT_BUTTONS);
    assert_eq!(report[1], 59);

    // Check Button 1 (Left click = 0x02, slot 0 at offset 3)
    assert_eq!(report[3], 0x02);

    // Check Button 4 (slot 6 at offset 3 + 6*3 = 21) -> Shortcut Ctrl+X
    assert_eq!(report[21], 0x11);
    assert_eq!(report[22], 0x01);
    assert_eq!(report[23], 0x1B);

    assert!(verify_checksum(&report, CHECK_OFFSET_BUTTONS));
}

#[test]
fn test_volume_actions_in_button_selector_and_report() {
    use attack_shark_x3::buttons::available_actions;

    // X3.exe maps menu IDs 0x45/0x46 to these Report 0x08 actions at 0x41C728/0x41C73C.
    for (label, code) in [("Volume +", 0x1B), ("Volume -", 0x1C)] {
        let action = available_actions()
            .iter()
            .find(|action| action.label() == label)
            .unwrap_or_else(|| panic!("Missing button action: {label}"));
        let config = ButtonConfig {
            button5_backward: *action,
            ..ButtonConfig::default()
        };
        let report = build_buttons_report(&config).unwrap();
        assert_eq!(&report[24..27], &[code, 0, 0]);
        assert!(verify_checksum(&report, CHECK_OFFSET_BUTTONS));
        assert_eq!(ButtonAction::from_bytes([code, 0, 0]), *action);
    }
}

#[test]
fn test_macro_upload_block_and_chunks() {
    let mut m = DeviceMacro {
        mode: attack_shark_x3::macros::PlaybackMode::WhileHeld,
        ..Default::default()
    };
    // 7 taps of 'C' key (usage 0x06)
    for _ in 0..7 {
        m.events.push(MacroEvent::press(0x06));
        m.events.push(MacroEvent::release(0x06));
    }

    let block = m.build_block().unwrap();
    assert_eq!(block.len(), 128);
    assert_eq!(block[0], 2); // While held
    assert_eq!(block[4], 0x01);
    assert_eq!(block[25], 14); // 14 events

    // First event: press 'C' -> [0x01, 0x06]
    assert_eq!(block[26], 0x01);
    assert_eq!(block[27], 0x06);
    // Second event: release 'C' -> [0x81, 0x06]
    assert_eq!(block[28], 0x81);
    assert_eq!(block[29], 0x06);

    // Checksum verified: 2 (mode) + 0x01 + 0x0E + 7 * (0x01 + 0x06 + 0x81 + 0x06) = 0x03F3
    assert_eq!(block[126], 0x03);
    assert_eq!(block[127], 0xF3);
    assert!(verify_macro_checksum(&block));

    let (c0, c1, c2) = m.build_chunks().unwrap();
    assert_eq!(c0.len(), 64);
    assert_eq!(c1.len(), 64);
    assert_eq!(c2.len(), 12);
    assert_eq!(c0[0], REPORT_MACRO);
    assert_eq!(c0[1], 0x40);
    assert_eq!(c0[3], 0x00); // chunk index 0
    assert_eq!(c1[3], 0x01); // chunk index 1
    assert_eq!(c2[3], 0x02); // chunk index 2
}

#[test]
fn test_battery_status_parsing() {
    // Captured at 60% in issue #4 USBPcap: `03 10 40 01 06`
    let status_60 = BatteryStatus::parse(&[0x03, 0x10, 0x40, 0x01, 0x06]).unwrap();
    assert_eq!(status_60.level, 6);
    assert_eq!(status_60.percentage, 60);
    assert!(!status_60.is_sleeping);

    // 30% awake and 90% awake
    let status_30 = BatteryStatus::parse(&[0x03, 0x10, 0x40, 0x01, 0x03]).unwrap();
    assert_eq!(status_30.percentage, 30);
    assert!(!status_30.is_sleeping);

    let status_90 = BatteryStatus::parse(&[0x03, 0x10, 0x40, 0x01, 0x09]).unwrap();
    assert_eq!(status_90.percentage, 90);

    // 100% max level
    let status_100 = BatteryStatus::parse(&[0x03, 0x10, 0x40, 0x01, 0x0A]).unwrap();
    assert_eq!(status_100.percentage, 100);

    // Device sleep flag (`buf[3] == 0x00`)
    let status_sleep = BatteryStatus::parse(&[0x03, 0x10, 0x40, 0x00, 0x06]).unwrap();
    assert_eq!(status_sleep.percentage, 60);
    assert!(status_sleep.is_sleeping);

    // Non-battery status frames (config ACKs, NACKs, out-of-range levels) must be ignored
    assert_eq!(BatteryStatus::parse(&[0x03, 0x10, 0x50, 0x00, 0x04]), None);
    assert_eq!(BatteryStatus::parse(&[0x03, 0x10, 0x50, 0x00, 0x05]), None);
    assert_eq!(BatteryStatus::parse(&[0x03, 0x10, 0xFF, 0xFF, 0x00]), None);
    assert_eq!(BatteryStatus::parse(&[0x03, 0x10, 0x40, 0x01, 0x00]), None);
    assert_eq!(BatteryStatus::parse(&[0x03, 0x10, 0x40, 0x01, 0x0B]), None);
}

#[test]
fn test_power_report_matches_usbpcap_sleep_bounds() {
    // Verified against Windows USBPcap capture attached to issue #4
    let r_min = build_power_report(&PowerConfig {
        sleep_minutes: 0.5,
        deep_sleep_minutes: 10,
        key_debounce_ms: 8,
    })
    .unwrap();
    assert_eq!(&r_min[..13], &[0x05, 0x0F, 0x01, 0x00, 0x03, 0xA8, 0x00, 0x00, 0xFF, 0x01, 0x04, 0x01, 0xAF]);

    let r_sleep_max = build_power_report(&PowerConfig {
        sleep_minutes: 30.0,
        deep_sleep_minutes: 10,
        key_debounce_ms: 8,
    })
    .unwrap();
    assert_eq!(&r_sleep_max[..13], &[0x05, 0x0F, 0x01, 0x00, 0x03, 0xA8, 0x00, 0x00, 0xFF, 0x3C, 0x04, 0x01, 0xEA]);

    let r_deep_max = build_power_report(&PowerConfig {
        sleep_minutes: 0.5,
        deep_sleep_minutes: 60,
        key_debounce_ms: 8,
    })
    .unwrap();
    assert_eq!(&r_deep_max[..13], &[0x05, 0x0F, 0x01, 0x00, 0x33, 0xC8, 0x00, 0x00, 0xFF, 0x01, 0x04, 0x01, 0xFF]);

    let r_debounce_4 = build_power_report(&PowerConfig {
        sleep_minutes: 0.5,
        deep_sleep_minutes: 10,
        key_debounce_ms: 4,
    })
    .unwrap();
    assert_eq!(&r_debounce_4[..13], &[0x05, 0x0F, 0x01, 0x00, 0x03, 0xA8, 0x00, 0x00, 0xFF, 0x01, 0x02, 0x01, 0xAD]);
}

#[test]
fn test_side_buttons_keybind_and_macro_encoding() {
    use attack_shark_x3::protocol::buttons::button_hardware_macro_block;

    // Issue #5: rebinding side buttons to `9` (0x26) and `F3` (0x3C)
    let mut config = ButtonConfig::default();
    config.button4_forward = ButtonAction::KeyboardShortcut {
        modifiers: 0x00,
        key: 0x26, // '9'
    };
    config.button5_backward = ButtonAction::KeyboardShortcut {
        modifiers: 0x00,
        key: 0x3C, // 'F3'
    };

    assert_eq!(config.button4_forward.label(), "9");
    assert_eq!(config.button5_backward.label(), "F3");

    let report = build_buttons_report(&config).unwrap();
    // Button 4 = slot 6 -> offset 3 + 6*3 = 21
    assert_eq!(&report[21..24], &[0x11, 0x00, 0x26]);
    // Button 5 = slot 7 -> offset 3 + 7*3 = 24
    assert_eq!(&report[24..27], &[0x11, 0x00, 0x3C]);
    assert!(verify_checksum(&report, CHECK_OFFSET_BUTTONS));

    // Macro assignment maps physical button 4 -> hardware block 7, button 5 -> hardware block 8
    let b4_slot = button_hardware_macro_block(4).unwrap();
    assert_eq!(b4_slot, 7);
    assert_eq!(button_hardware_macro_block(5), Some(8));

    config.button4_forward = ButtonAction::Macro { slot: b4_slot };
    let macro_report = build_buttons_report(&config).unwrap();
    assert_eq!(&macro_report[21..24], &[0x12, 0x00, 0x07]);
    assert!(verify_checksum(&macro_report, CHECK_OFFSET_BUTTONS));

    let mut m = DeviceMacro {
        mode: attack_shark_x3::macros::PlaybackMode::WhileHeld,
        ..Default::default()
    };
    m.events.push(MacroEvent::press(0x26));
    m.events.push(MacroEvent::release(0x26));
    let (c0, c1, c2) = m.build_chunks_for_block(b4_slot).unwrap();
    assert_eq!(c0[2], 7);
    assert_eq!(c1[2], 7);
    assert_eq!(c2[2], 7);
}

#[test]
fn test_apply_burst_assembly() {
    let sensor = SensorConfig::default();
    let power = PowerConfig::default();
    let rate = PollingRate::Hz1000;
    let buttons = ButtonConfig::default();

    let burst = ApplyBurst::build(&sensor, &power, rate, &buttons).unwrap();
    assert_eq!(burst.commit[0], REPORT_COMMIT);
    assert_eq!(burst.sensor[0], REPORT_SENSOR);
    assert_eq!(burst.power[0], REPORT_POWER);
    assert_eq!(burst.polling[0], REPORT_POLLING);
    assert_eq!(burst.buttons[0], REPORT_BUTTONS);
}

#[test]
fn macro_playback_is_independent_of_button_and_delay() {
    use attack_shark_x3::macros::{MacroItem, PlaybackMode};
    let mut item = MacroItem {
        repeat_count: 7,
        delay_ms: 50,
        ..Default::default()
    };
    for (mode, code, count) in [
        (PlaybackMode::Fixed, 0, 7),
        (PlaybackMode::UntilKey, 1, 1),
        (PlaybackMode::WhileHeld, 2, 1),
    ] {
        item.mode = mode;
        let m = item.to_device_macro();
        let block = m.build_block().unwrap();
        assert_eq!([block[0], block[4]], [code, count]);
        assert_eq!(&block[25..30], &[2, 5, 6, 0x85, 6]);
        assert!(verify_macro_checksum(&block));
        for button in [7, 8] {
            let (first, _, _) = m.build_chunks_for_block(button).unwrap();
            assert_eq!(&first[..5], &[9, 64, button, 0, code]);
        }
    }
}

#[test]
fn legacy_macro_keeps_hold_mode_and_new_macros_play_once() {
    use attack_shark_x3::macros::{MacroItem, PlaybackMode};
    let old: MacroItem = toml::from_str("id='m'\nname='Old'\nslot=2\ndelay_ms=10\nevents=[]").unwrap();
    assert_eq!(old.mode, PlaybackMode::WhileHeld);
    assert_eq!(old.repeat_count, 1);
    let mut m = MacroItem::default();
    assert_eq!(m.mode, PlaybackMode::Fixed);
    assert_eq!(m.repeat_count, 1);
    m.repeat_count = 255;
    m.delay_ms = 1270;
    let saved: MacroItem = toml::from_str(&toml::to_string(&m).unwrap()).unwrap();
    let block = saved.to_device_macro().build_block().unwrap();
    assert_eq!([block[0], block[4], block[26], block[28]], [0, 255, 127, 255]);
    m.repeat_count = 0;
    assert!(m.to_device_macro().build_block().is_err());
    m.repeat_count = 1;
    for invalid in [0, 11, 1280, u32::MAX] {
        m.delay_ms = invalid;
        assert!(m.to_device_macro().build_block().is_err());
    }
}

#[test]
fn repeating_macros_require_balanced_keys_and_fit_exactly_25_taps() {
    let mut m = DeviceMacro::default();
    let tap = [MacroEvent::press(6), MacroEvent::release(6)];
    m.events = tap.repeat(25);
    assert!(verify_macro_checksum(&m.build_block().unwrap()));
    m.events.extend(tap);
    assert!(m.build_block().is_err());
    for invalid in [vec![tap[0]], vec![tap[1]], vec![tap[0], tap[0], tap[1]]] {
        m.events = invalid;
        assert!(m.build_block().is_err());
    }
}

#[test]
fn invalid_target_cannot_redirect_a_macro_to_a_reserved_button() {
    let item = attack_shark_x3::macros::MacroItem::default().to_device_macro();
    for target in [0, 4, 5, 6, 9, 255] {
        assert!(item.build_chunks_for_block(target).is_err());
    }
    for target in [1, 2, 3, 7, 8] {
        assert!(item.build_chunks_for_block(target).is_ok());
    }
}
