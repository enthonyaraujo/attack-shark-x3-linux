use super::*;
use crate::device::manager::tests::{connected_mouse, MockHandleState};
use crate::protocol::{PollingRate, PRODUCT_ID_24G};
use std::rc::Rc;

fn app_with_mouse(pid: u16) -> (AttackSharkApp, Rc<MockHandleState>) {
    let (device, handle) = connected_mouse(pid);
    let mut app = AttackSharkApp::from_parts(AppConfig::default(), device, None, channel().1);
    // Keep the mock connection from spawning a physical HID worker.
    app.receiver_sync
        .observe(app.device.readback_target(), false);
    app.receiver_sync.use_local();
    (app, handle)
}

#[test]
fn failed_read_then_polling_edit_never_sends_a_default_profile() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    app.receiver_sync.failed = true;
    app.perf_panel.expanded_polling = true;
    click(&mut app, &egui::Context::default(), "500Hz");
    assert_eq!(
        app.config.profiles.active_profile().polling_rate,
        PollingRate::Hz500
    );
    let ids = handle
        .writes
        .borrow()
        .iter()
        .map(|b| b[0])
        .collect::<Vec<_>>();
    assert!(ids.is_empty(), "Unexpected HID writes: {ids:02X?}");
    assert!(app.receiver_sync.failed, "Read mouse must remain available");
}

fn key_pressed(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn renaming_a_profile_is_local_and_preserves_the_dpi_draft() {
    let (mut app, handle) = app_with_mouse(crate::protocol::PRODUCT_ID_WIRED);
    let ctx = egui::Context::default();
    edit_second_dpi(&mut app, &ctx);
    let draft = app.dpi_panel.text_buffers.clone();
    click(&mut app, &ctx, "Rename");
    assert!(app.profiles_panel.editing_name.is_some());
    frame(&mut app, &ctx, vec![key_pressed(egui::Key::Escape)]);
    assert!(app.profiles_panel.editing_name.is_none());
    assert!(!app.save_pending);
    click(&mut app, &ctx, "Rename");
    app.profiles_panel.editing_name = Some("Office".into());
    frame(&mut app, &ctx, vec![key_pressed(egui::Key::Enter)]);
    assert_eq!(app.config.profiles.active_profile().name, "Office");
    assert_eq!(app.dpi_panel.text_buffers, draft);
    assert!(app.save_pending);
    assert!(app.confirmation.is_none());
    assert!(handle.writes.borrow().is_empty());
}

fn show_mouse(app: &mut AttackSharkApp) {
    use crate::protocol::{buttons::ButtonAction, LiftOffDistance, PowerConfig};
    app.finish_read(Ok(crate::device::MouseSettings {
        firmware: 0x1000,
        sensor: crate::protocol::SensorConfig {
            lod: LiftOffDistance::OneMm,
            dpi_stages: vec![800, 1000, 2400, 3200, 5000, 26000],
            ..Default::default()
        },
        power: PowerConfig {
            sleep_minutes: 0.5,
            deep_sleep_minutes: 10,
            key_debounce_ms: 8,
        },
        polling_rate: PollingRate::Hz1000,
        buttons: crate::protocol::ButtonConfig {
            button5_backward: ButtonAction::Macro { slot: 8 },
            ..Default::default()
        },
    }));
}

// Run actual egui widgets with no native window, real HID or config file.
fn frame(
    app: &mut AttackSharkApp,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(1127., 760.),
            )),
            events,
            ..Default::default()
        },
        |ctx| app.show_settings(ctx),
    )
}

fn click(app: &mut AttackSharkApp, ctx: &egui::Context, label: &str) {
    frame(app, ctx, vec![]);
    frame(app, ctx, vec![]);
    let output = frame(app, ctx, vec![]);
    let pos = output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(t) if t.galley.text() == label => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing {label}"));
    click_at(app, ctx, pos);
}

fn click_at(app: &mut AttackSharkApp, ctx: &egui::Context, pos: Pos2) {
    for pressed in [true, false] {
        frame(
            app,
            ctx,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}

fn edit_second_dpi(app: &mut AttackSharkApp, ctx: &egui::Context) {
    // Click the second DPI slider without clicking its Apply button.
    frame(app, ctx, vec![]);
    let output = frame(app, ctx, vec![]);
    let second = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(t) if t.galley.text() == "50" => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .nth(1)
        .unwrap();
    let pos = second - Vec2::new(0., 60.);
    click_at(app, ctx, pos);
}

#[test]
fn verified_snapshots_show_the_correct_connection_without_writing() {
    for (pid, label) in [
        (PRODUCT_ID_24G, "Mouse settings · 2.4 GHz"),
        (crate::protocol::PRODUCT_ID_WIRED, "Mouse settings · USB"),
    ] {
        let (mut app, handle) = app_with_mouse(pid);
        let saved = toml::to_string(&app.config).unwrap();
        show_mouse(&mut app);
        let ctx = egui::Context::default();
        frame(&mut app, &ctx, vec![]);
        let output = frame(&mut app, &ctx, vec![]);
        assert!(output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == label)));
        assert_eq!(toml::to_string(&app.config).unwrap(), saved);
        assert!(handle.writes.borrow().is_empty());
    }
}

#[test]
fn live_polling_preserves_unapplied_dpi_and_other_mouse_values() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    show_mouse(&mut app);
    app.perf_panel.expanded_polling = true;
    let ctx = egui::Context::default();
    let before = app.config.profiles.active_profile();
    let expected = ApplyBurst::build(
        &before.sensor,
        &before.power,
        PollingRate::Hz500,
        &before.buttons,
    )
    .unwrap();
    edit_second_dpi(&mut app, &ctx);
    assert_ne!(app.dpi_panel.text_buffers[1], "1000");
    assert!(handle.writes.borrow().is_empty());
    click(&mut app, &ctx, "500Hz");
    let writes = handle.writes.borrow();
    assert_eq!(writes.len(), 5);
    assert_eq!(writes[1], expected.sensor);
    assert_eq!(writes[2], expected.power);
    assert_eq!(writes[3], expected.polling);
    assert_eq!(writes[4], expected.buttons);
    drop(writes);
    let draft = app.dpi_panel.text_buffers.clone();
    let confirmed = snapshot(&app);
    assert!(app.verification.is_some());
    app.receiver_sync.queue_result(Ok(confirmed));
    frame(&mut app, &ctx, vec![]);
    assert!(app.verification.is_none());
    assert!(app.status_message.as_ref().unwrap().0.contains("verified"));
    assert_eq!(app.dpi_panel.text_buffers, draft);
    click(&mut app, &ctx, "Apply DPI");
    let writes = handle.writes.borrow();
    assert_eq!(writes.len(), 10);
    assert_ne!(writes[6], expected.sensor);
    assert_eq!(writes[8], expected.polling);
}

#[test]
fn local_profiles_require_one_confirmation_per_full_write() {
    for pid in [PRODUCT_ID_24G, crate::protocol::PRODUCT_ID_WIRED] {
        let (mut app, handle) = app_with_mouse(pid);
        app.config.auto_connect = false;
        app.perf_panel.expanded_polling = true;
        let ctx = egui::Context::default();
        click(&mut app, &ctx, "Profile 2 (Gaming)");
        assert_eq!(app.config.profiles.active_index, 1);
        click(&mut app, &ctx, "500Hz");
        assert_eq!(
            app.config.profiles.active_profile().polling_rate,
            PollingRate::Hz500
        );
        assert!(app.save_pending);
        edit_second_dpi(&mut app, &ctx);
        click(&mut app, &ctx, "Apply profile…");
        assert!(app.confirmation.is_none());
        click(&mut app, &ctx, "Save DPI");
        click(&mut app, &ctx, "Apply profile…");
        assert!(app.confirmation.is_some());
        click(&mut app, &ctx, "Cancel");
        assert!(app.confirmation.is_none());
        assert!(handle.writes.borrow().is_empty());
        click(&mut app, &ctx, "Apply profile…");
        frame(&mut app, &ctx, vec![key_pressed(egui::Key::Escape)]);
        assert!(app.confirmation.is_none());
        assert!(handle.writes.borrow().is_empty());
        click(&mut app, &ctx, "Apply profile…");
        click(&mut app, &ctx, "Replace settings");
        assert!(app.confirmation.is_none());
        assert_eq!(handle.writes.borrow().len(), 5);
        assert_eq!(
            handle.writes.borrow()[3],
            crate::protocol::build_polling_report(PollingRate::Hz500)
        );
        click(&mut app, &ctx, "250Hz");
        assert_eq!(handle.writes.borrow().len(), 5);
    }
}

#[test]
fn profile_preview_identifies_disabled_stages_and_preset_shortcuts() {
    let (mut app, handle) = app_with_mouse(crate::protocol::PRODUCT_ID_WIRED);
    let ctx = egui::Context::default();
    let profile = &mut app.config.profiles.profiles[0];
    profile.sensor.enabled_mask = Some(0x3d);
    profile.buttons.button4_forward = crate::buttons::ButtonAction::KeyboardShortcut {
        modifiers: 1,
        key: 6,
    };
    click(&mut app, &ctx, "Apply profile…");
    frame(&mut app, &ctx, vec![]);
    let output = frame(&mut app, &ctx, vec![]);
    for summary in ["800 (active) / 1600 (off)", "4  Copy (Ctrl+C)"] {
        assert!(
            output.shapes.iter().any(|clipped| matches!(
                &clipped.shape,
                egui::Shape::Text(t) if t.galley.text().contains(summary)
            )),
            "Missing {summary}"
        );
    }
    click(&mut app, &ctx, "Cancel");
    assert!(handle.writes.borrow().is_empty());
}

#[test]
fn local_macro_requires_confirmation_before_replacing_button_table() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    app.receiver_sync.failed = true;
    let ctx = egui::Context::default();
    let original = app.config.profiles.active_profile().buttons.clone();
    app.request_macro(0, 5);
    assert!(handle.writes.borrow().is_empty());
    click(&mut app, &ctx, "Cancel");
    assert_eq!(app.config.profiles.active_profile().buttons, original);
    assert!(app.receiver_sync.failed);
    app.request_macro(0, 5);
    click(&mut app, &ctx, "Replace buttons & upload");
    app.confirm_write(true);
    let writes = handle.writes.borrow();
    assert_eq!(
        writes.iter().map(|b| b[0]).collect::<Vec<_>>(),
        [12, 8, 9, 9, 9]
    );
    assert_eq!(&writes[1][24..27], &[0x12, 0, 8]);
    drop(writes);
    let mut actual = snapshot(&app);
    actual.polling_rate = PollingRate::Hz250;
    app.finish_read(Ok(actual));
    assert_eq!(
        app.status_message.as_ref().unwrap().0,
        "Button mapping verified. Macro sequence unverified."
    );
    assert!(app.config.profiles.mouse.is_none());
    assert_eq!(handle.writes.borrow().len(), 5);
}

#[test]
fn cancelling_reset_keeps_the_live_snapshot() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    show_mouse(&mut app);
    let ctx = egui::Context::default();
    click(&mut app, &ctx, "Reset");
    assert!(matches!(app.confirmation, Some(WriteRequest::ResetMouse)));
    click(&mut app, &ctx, "Cancel");
    assert!(app.confirmation.is_none());
    assert_eq!(
        app.config.profiles.active_profile().sensor.dpi_stages[1],
        1000
    );
    assert!(handle.writes.borrow().is_empty());
    click(&mut app, &ctx, "Reset");
    click(&mut app, &ctx, "Reset mouse");
    assert_eq!(
        app.config.profiles.active_profile().sensor.dpi_stages[1],
        1600
    );
    assert_eq!(handle.writes.borrow().len(), 5);
}

#[test]
fn sleep_cancels_pending_writes_and_blocks_live_changes() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    show_mouse(&mut app);
    app.perf_panel.expanded_polling = true;
    let ctx = egui::Context::default();
    click(&mut app, &ctx, "Reset");
    assert!(app.confirmation.is_some());
    app.device.battery_status = crate::protocol::BatteryStatus::parse(&[3, 16, 64, 0, 8]);
    frame(&mut app, &ctx, vec![]);
    assert!(app.confirmation.is_none());
    click(&mut app, &ctx, "500Hz");
    assert_eq!(
        app.config.profiles.active_profile().polling_rate,
        PollingRate::Hz1000
    );
    assert!(handle.writes.borrow().is_empty());
}

#[test]
fn copying_and_resetting_a_local_profile_never_writes_to_the_mouse() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    show_mouse(&mut app);
    let ctx = egui::Context::default();
    click(&mut app, &ctx, "Copy");
    assert!(app.config.profiles.mouse.is_none());
    assert_eq!(
        app.config.profiles.active_profile().sensor.dpi_stages[1],
        1000
    );
    click(&mut app, &ctx, "Reset");
    assert_eq!(
        app.config.profiles.active_profile().sensor.dpi_stages[1],
        1600
    );
    click(&mut app, &ctx, "Delete");
    assert_eq!(app.config.profiles.profiles.len(), 2);
    assert!(app.confirmation.is_none());
    assert!(handle.writes.borrow().is_empty());
}

#[test]
fn failed_live_write_cannot_be_replayed_by_the_next_edit() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    show_mouse(&mut app);
    app.config
        .profiles
        .active_profile_mut()
        .buttons
        .button1_left = crate::protocol::buttons::ButtonAction::ButtonOff;
    app.apply_current_configuration();
    assert!(app.config.profiles.mouse.is_none());
    app.perf_panel.expanded_polling = true;
    click(&mut app, &egui::Context::default(), "500Hz");
    assert!(handle.writes.borrow().is_empty());
}

#[test]
fn selecting_a_saved_profile_leaves_live_mode_without_applying() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    show_mouse(&mut app);
    let ctx = egui::Context::default();
    click(&mut app, &ctx, "Profile 1");
    assert!(app.config.profiles.mouse.is_none());
    assert!(app.save_pending);
    assert!(handle.writes.borrow().is_empty());
    click(&mut app, &ctx, "Apply profile…");
    assert!(app.confirmation.is_some());
    app.device = DeviceManager::default();
    frame(&mut app, &ctx, vec![]);
    assert!(app.confirmation.is_none());
    click(&mut app, &ctx, "Apply profile…");
    assert!(app.confirmation.is_none());
    assert!(handle.writes.borrow().is_empty());
}

fn snapshot(app: &AttackSharkApp) -> crate::device::MouseSettings {
    let profile = app.config.profiles.active_profile();
    crate::device::MouseSettings {
        firmware: 0x1000,
        polling_rate: profile.polling_rate,
        sensor: profile.sensor.clone(),
        power: profile.power.clone(),
        buttons: profile.buttons.clone(),
    }
}

#[test]
fn verification_uses_actual_values_without_resending_or_replacing_local_data() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    show_mouse(&mut app);
    app.apply_current_configuration();
    let mut actual = snapshot(&app);
    actual.polling_rate = PollingRate::Hz250;
    app.finish_read(Ok(actual));
    assert!(app.status_message.as_ref().unwrap().0.contains("differ"));
    assert_eq!(snapshot(&app).polling_rate, PollingRate::Hz250);
    assert_eq!(
        app.config.profiles.profiles[0].polling_rate,
        PollingRate::Hz1000
    );
    assert_eq!(handle.writes.borrow().len(), 5);
}

#[test]
fn failed_verification_prevents_future_automatic_writes() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    show_mouse(&mut app);
    app.apply_current_configuration();
    app.apply_current_configuration();
    assert_eq!(handle.writes.borrow().len(), 5);
    app.receiver_sync
        .queue_result(Err(anyhow::anyhow!("timeout")));
    frame(&mut app, &egui::Context::default(), vec![]);
    assert!(app.receiver_sync.failed);
    assert!(!app.reading_mouse());
    assert!(app
        .status_message
        .as_ref()
        .unwrap()
        .0
        .contains("unverified"));
    assert!(app.config.profiles.mouse.is_none());
    app.apply_current_configuration();
    assert_eq!(handle.writes.borrow().len(), 5);
}

#[test]
fn verify_both_transports_only_when_reads_are_enabled() {
    for (pid, enabled) in [
        (PRODUCT_ID_24G, false),
        (crate::protocol::PRODUCT_ID_WIRED, false),
        (crate::protocol::PRODUCT_ID_WIRED, true),
        (PRODUCT_ID_24G, true),
    ] {
        let (mut app, handle) = app_with_mouse(pid);
        app.config.auto_connect = enabled;
        app.send_request(WriteRequest::Profile);
        assert_eq!(app.verification.is_some(), enabled);
        if app.verification.is_some() {
            app.finish_read(Ok(snapshot(&app)));
            assert!(app.config.profiles.mouse.is_none());
        }
        assert_eq!(handle.writes.borrow().len(), 5);
    }
}

#[test]
fn disconnect_cancels_verification_and_does_not_claim_sleep() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    show_mouse(&mut app);
    app.apply_current_configuration();
    assert!(app.verification.is_some());
    app.receiver_sync.queue_result(Ok(snapshot(&app)));
    app.device = DeviceManager::default();
    let result = frame(&mut app, &egui::Context::default(), vec![]);
    assert!(app.verification.is_none());
    assert!(app.config.profiles.mouse.is_none());
    assert!(result
        .shapes
        .iter()
        .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Disconnected")));
    assert_eq!(handle.writes.borrow().len(), 5);
}

#[test]
fn a_read_failure_alone_does_not_indicate_sleep() {
    let (mut app, _) = app_with_mouse(PRODUCT_ID_24G);
    app.receiver_sync.failed = true;
    let ctx = egui::Context::default();
    for (awake, message) in [(1, "Could not read"), (0, "Mouse asleep")] {
        app.device.battery_status = crate::protocol::BatteryStatus::parse(&[3, 16, 64, awake, 8]);
        let result = frame(&mut app, &ctx, vec![]);
        assert!(result.shapes.iter().any(
            |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().starts_with(message))
        ));
        assert_eq!(
            result.shapes.iter().any(
                |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Device Sleep!")
            ),
            awake == 0
        );
    }
}

#[test]
fn macro_mapping_mismatch_does_not_retry_upload() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    show_mouse(&mut app);
    let original = snapshot(&app);
    app.request_macro(0, 4);
    app.receiver_sync.queue_result(Ok(original.clone()));
    frame(&mut app, &egui::Context::default(), vec![]);
    assert_eq!(snapshot(&app), original);
    assert!(app
        .status_message
        .as_ref()
        .unwrap()
        .0
        .contains("mapping differs"));
    assert_eq!(handle.writes.borrow().len(), 5);
}

#[test]
fn verify_encoded_values_after_rounding() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    show_mouse(&mut app);
    app.config
        .profiles
        .active_profile_mut()
        .power
        .key_debounce_ms = 9;
    app.apply_current_configuration();
    let mut actual = snapshot(&app);
    actual.power.key_debounce_ms = 8;
    app.receiver_sync.queue_result(Ok(actual.clone()));
    frame(&mut app, &egui::Context::default(), vec![]);
    assert_eq!(
        app.status_message.as_ref().unwrap().0,
        "Mouse settings verified."
    );
    assert_eq!(snapshot(&app), actual);
    assert_eq!(handle.writes.borrow().len(), 5);
}

#[test]
fn protected_configuration_disables_edits_and_mouse_writes() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "invalid").unwrap();
    app.config = AppConfig::load_from(&path);
    let output = frame(&mut app, &egui::Context::default(), vec![]);
    assert!(output.shapes.iter().any(
        |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Local settings protected")
    ));
    app.send_request(WriteRequest::Profile);
    assert!(!app.save_pending);
    assert!(handle.writes.borrow().is_empty());
}

#[test]
fn macro_library_edits_schedule_a_local_save_without_an_upload() {
    let (mut app, handle) = app_with_mouse(crate::protocol::PRODUCT_ID_WIRED);
    let ctx = egui::Context::default();
    click(&mut app, &ctx, "Macro Manager");
    click(&mut app, &ctx, "+ Add");
    assert!(app.save_pending);
    assert_ne!(app.config.macros[0].id, app.config.macros[1].id);
    assert!(app.config.macros[1].events.is_empty());
    app.save_pending = false;
    click(&mut app, &ctx, "+ Add Keystroke");
    assert!(app.save_pending);
    assert_eq!(app.config.macros[1].events.len(), 2);
    app.save_pending = false;
    click(&mut app, &ctx, "Clear All");
    assert!(app.save_pending);
    assert!(app.config.macros[1].events.is_empty());
    assert!(handle.writes.borrow().is_empty());
}

fn key_macro(key: u8) -> DeviceMacro {
    use crate::macros::MacroEvent;
    DeviceMacro {
        name: format!("Key {key}"),
        events: vec![MacroEvent::press(key), MacroEvent::release(key)],
        ..DeviceMacro::default()
    }
}

#[test]
fn saved_profiles_restore_their_own_sequences_in_the_same_block() {
    for pid in [PRODUCT_ID_24G, crate::protocol::PRODUCT_ID_WIRED] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let (mut app, handle) = app_with_mouse(pid);
        app.config.auto_connect = false;
        let ctx = egui::Context::default();
        for (index, key) in [(0, 4), (1, 5)] {
            app.config.profiles.active_index = index;
            let item = &mut app.config.macros[0];
            item.events = key_macro(key).events;
            item.repeat_count = key;
            item.delay_ms = u32::from(key) * 10;
            click(&mut app, &ctx, "Macro Manager");
            click(&mut app, &ctx, "Save to profile");
            assert!(app.save_pending);
            assert!(handle.writes.borrow().is_empty());
            assert_eq!(app.config.profiles.active_profile().macro_bindings.len(), 1);
        }
        app.config.macros.clear();
        app.config.save_to(&path).unwrap();
        app.config = AppConfig::load_from(&path);
        assert!(app.config.load_error().is_none());
        for (label, key) in [
            ("Profile 1", 4),
            ("Profile 2 (Gaming)", 5),
            ("Profile 1", 4),
        ] {
            click(&mut app, &ctx, label);
            click(&mut app, &ctx, "Apply profile…");
            assert!(handle.writes.borrow().is_empty());
            click(&mut app, &ctx, "Replace settings");
            let writes = handle.writes.take();
            assert_eq!(
                writes.iter().map(|p| p[0]).collect::<Vec<_>>(),
                [12, 4, 5, 6, 8, 9, 9, 9]
            );
            assert_eq!(&writes[4][24..27], &[18, 0, 8]);
            let mut expected = key_macro(key);
            expected.repeat_count = key;
            expected.delay_ms = u32::from(key) * 10;
            let block = [&writes[5][4..], &writes[6][4..], &writes[7][4..12]].concat();
            assert_eq!(block, expected.build_block().unwrap());
            assert_eq!(&writes[7][2..4], &[8, 2]);
            assert_eq!(writes[7][1], if pid == PRODUCT_ID_24G { 12 } else { 64 });
        }
    }
}

#[test]
fn unresolved_local_mappings_block_all_writes_until_explicitly_bound() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    show_mouse(&mut app);
    let ctx = egui::Context::default();
    click(&mut app, &ctx, "Copy");
    app.config.validate().unwrap();
    click(&mut app, &ctx, "Apply profile…");
    click(&mut app, &ctx, "Replace settings");
    assert!(app.confirmation.is_some());
    click(&mut app, &ctx, "Cancel");
    app.send_request(WriteRequest::Profile);
    app.request_macro(0, 4);
    app.confirm_write(true);
    assert!(handle.writes.borrow().is_empty());
    assert!(app.status_message.as_ref().unwrap().0.contains("Button 5"));
    app.request_macro(0, 5);
    app.confirm_write(true);
    assert_eq!(handle.writes.borrow().len(), 5);
    assert!(app.config.profiles.active_profile().check_upload().is_ok());
}

#[test]
fn assigning_from_a_local_profile_restores_other_shared_blocks() {
    let (mut app, handle) = app_with_mouse(crate::protocol::PRODUCT_ID_WIRED);
    app.config.profiles.profiles[0] = Profile::default().with_macro(4, &key_macro(4)).unwrap();
    app.request_macro(0, 5);
    app.confirm_write(true);
    let writes = handle.writes.borrow();
    assert_eq!(writes.len(), 8);
    assert_eq!(&writes[1][21..27], &[18, 0, 7, 18, 0, 8]);
    assert_eq!((writes[2][2], writes[2][31]), (8, 6));
    assert_eq!((writes[5][2], writes[5][31]), (7, 4));
    assert_eq!(app.config.profiles.active_profile().macro_bindings.len(), 2);
}

#[test]
fn interrupted_assignment_never_publishes_partial_local_changes_or_retries() {
    for pid in [PRODUCT_ID_24G, crate::protocol::PRODUCT_ID_WIRED] {
        for failure in 2..=8 {
            let (mut app, handle) = app_with_mouse(pid);
            app.config.profiles.profiles[0] = Profile::default()
                .with_macro(4, &key_macro(4))
                .unwrap()
                .with_macro(5, &key_macro(5))
                .unwrap();
            let original = toml::to_string(&app.config).unwrap();
            handle.fail_on_write.set(Some(failure));
            app.request_macro(0, 5);
            app.confirm_write(true);
            assert_eq!(toml::to_string(&app.config).unwrap(), original);
            assert!(app.verification.is_none() && app.confirmation.is_none());
            assert!(!app.save_pending);
            assert!(app.incomplete_upload);
            app.confirm_write(true);
            assert_eq!(handle.writes.borrow().len(), failure);
        }
    }
}

#[test]
fn interrupted_profile_upload_stops_before_later_macros_and_keeps_the_profile() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    app.config.profiles.profiles[0] = Profile::default()
        .with_macro(4, &key_macro(4))
        .unwrap()
        .with_macro(5, &key_macro(5))
        .unwrap();
    let original = toml::to_string(&app.config).unwrap();
    handle.fail_on_write.set(Some(6));
    app.send_request(WriteRequest::Profile);
    assert_eq!(handle.writes.borrow().len(), 6);
    assert_eq!(handle.writes.borrow()[5][2], 7);
    assert_eq!(toml::to_string(&app.config).unwrap(), original);
    assert!(app.incomplete_upload);
    assert!(app.verification.is_none());
}

#[test]
fn interrupted_live_upload_invalidates_snapshot_and_shows_persistent_warning() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    show_mouse(&mut app);
    handle.fail_on_write.set(Some(3));
    app.request_macro(0, 4);
    assert!(app.config.profiles.mouse.is_none());
    assert!(app.incomplete_upload);
    app.apply_current_configuration();
    let output = frame(&mut app, &egui::Context::default(), vec![]);
    assert!(output.shapes.iter().any(
        |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Macro upload did not finish.")
    ));
    assert_eq!(handle.writes.borrow().len(), 3);
}

#[test]
fn live_edits_do_not_reupload_sequences_or_guess_unknown_blocks() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    show_mouse(&mut app);
    app.request_macro(0, 4);
    app.finish_read(Ok(snapshot(&app)));
    assert_eq!(handle.writes.borrow().len(), 5);
    assert_eq!(app.config.profiles.active_profile().macro_bindings.len(), 1);
    app.config.profiles.active_profile_mut().polling_rate = PollingRate::Hz500;
    app.apply_current_configuration();
    app.finish_read(Ok(snapshot(&app)));
    assert_eq!(handle.writes.borrow().len(), 10);
    assert_eq!(handle.writes.borrow()[9][0], 8);
    let index = app.config.profiles.add_profile("Copy".into());
    let copied = &app.config.profiles.profiles[index];
    assert_eq!(copied.macro_bindings[0].button, 4);
    assert!(copied
        .check_upload()
        .unwrap_err()
        .to_string()
        .contains("Button 5"));
    app.config
        .profiles
        .active_profile_mut()
        .buttons
        .button4_forward = crate::buttons::ButtonAction::Forward;
    app.apply_current_configuration();
    assert!(app
        .config
        .profiles
        .active_profile()
        .macro_bindings
        .is_empty());
    app.config.validate().unwrap();
    assert_eq!(handle.writes.borrow().len(), 10);
}

#[test]
fn failed_local_save_blocks_profile_and_macro_writes_until_resolved() {
    let (mut app, handle) = app_with_mouse(crate::protocol::PRODUCT_ID_WIRED);
    app.save_error = Some("Config file changed outside this window".into());
    app.request_macro(0, 4);
    app.confirm_write(true);
    app.send_request(WriteRequest::Profile);
    assert!(handle.writes.borrow().is_empty());
    assert!(!app.incomplete_upload);
    app.save_error = None;
    app.send_request(WriteRequest::Profile);
    assert_eq!(handle.writes.borrow().len(), 5);
}

#[test]
fn invalid_later_block_prevents_even_the_initial_button_assignment() {
    let (mut app, handle) = app_with_mouse(crate::protocol::PRODUCT_ID_WIRED);
    let mut profile = Profile::default()
        .with_macro(4, &key_macro(4))
        .unwrap()
        .with_macro(5, &key_macro(5))
        .unwrap();
    profile.macro_bindings[1].sequence.events.pop();
    app.config.profiles.profiles[0] = profile;
    app.request_macro(0, 4);
    app.confirm_write(true);
    app.send_request(WriteRequest::Profile);
    assert!(handle.writes.borrow().is_empty());
    assert!(!app.incomplete_upload);
}

#[test]
fn recording_is_local_until_stopped_and_focus_loss_discards_the_buffer() {
    use crate::macros::MacroEvent;
    let (mut app, handle) = app_with_mouse(crate::protocol::PRODUCT_ID_WIRED);
    let ctx = egui::Context::default();
    click(&mut app, &ctx, "Macro Manager");
    click(&mut app, &ctx, "Clear All");
    app.save_pending = false;
    let key = |pressed| egui::Event::Key {
        key: egui::Key::A,
        physical_key: Some(egui::Key::A),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    click(&mut app, &ctx, "Record");
    frame(&mut app, &ctx, vec![key(true), key(false)]);
    assert!(app.config.macros[0].events.is_empty());
    frame(&mut app, &ctx, vec![egui::Event::WindowFocused(false)]);
    assert!(app.config.macros[0].events.is_empty());
    assert!(!app.save_pending);
    click(&mut app, &ctx, "Record");
    frame(&mut app, &ctx, vec![key(true), key(false)]);
    click(&mut app, &ctx, "Stop recording");
    assert!(app.save_pending);
    let events = &app.config.macros[0].events;
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].delay_ms, Some(10));
    assert_eq!(events[1], MacroEvent::release(4));
    click(&mut app, &ctx, "Use default for all");
    assert!(app.config.macros[0]
        .events
        .iter()
        .all(|e| e.delay_ms.is_none()));
    app.config.validate().unwrap();
    assert!(handle.writes.borrow().is_empty());
}

#[test]
fn profile_transfer_from_live_mode_creates_a_copy_without_writing_or_replacing() {
    let (mut app, handle) = app_with_mouse(PRODUCT_ID_24G);
    let ctx = egui::Context::default();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.pro");
    click(&mut app, &ctx, "Export profile");
    app.file_dialog.as_mut().unwrap().filename = path.display().to_string();
    click(&mut app, &ctx, "Save file");
    assert!(app.file_dialog.is_none());
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 32992);
    show_mouse(&mut app);
    assert!(app.config.profiles.mouse.is_some());
    click(&mut app, &ctx, "Import profile");
    app.file_dialog.as_mut().unwrap().filename = path.display().to_string();
    click(&mut app, &ctx, "Import copy");
    assert!(app.file_dialog.is_none());
    assert!(app.config.profiles.mouse.is_none());
    assert!(app.save_pending);
    assert_eq!(app.config.profiles.active_index, 2);
    assert_eq!(app.config.profiles.profiles.len(), 3);
    assert!(handle.writes.borrow().is_empty());
    assert!(app.confirmation.is_none());
}

#[test]
fn transfers_never_discard_pending_dpi_changes() {
    let (mut app, handle) = app_with_mouse(crate::protocol::PRODUCT_ID_WIRED);
    let ctx = egui::Context::default();
    edit_second_dpi(&mut app, &ctx);
    let draft = app.dpi_panel.text_buffers.clone();
    for label in ["Import profile", "Export profile"] {
        click(&mut app, &ctx, label);
        assert!(app.file_dialog.is_none());
        assert_eq!(app.dpi_panel.text_buffers, draft);
    }
    assert!(handle.writes.borrow().is_empty());
}

#[test]
fn macro_file_dialog_preserves_the_library_on_cancel_or_invalid_input() {
    let (mut app, handle) = app_with_mouse(crate::protocol::PRODUCT_ID_WIRED);
    let ctx = egui::Context::default();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("macro.toml");
    click(&mut app, &ctx, "Macro Manager");
    click(&mut app, &ctx, "Export macro");
    app.file_dialog.as_mut().unwrap().filename = path.display().to_string();
    click(&mut app, &ctx, "Save file");
    assert!(path.exists());
    click(&mut app, &ctx, "Import macro");
    app.file_dialog.as_mut().unwrap().filename = path.with_extension("pro").display().to_string();
    click(&mut app, &ctx, "Import copy");
    assert!(app.file_dialog.as_ref().unwrap().error.is_some());
    click(&mut app, &ctx, "Cancel");
    assert_eq!(app.config.macros.len(), 1);
    click(&mut app, &ctx, "Import macro");
    app.file_dialog.as_mut().unwrap().filename = path.display().to_string();
    click(&mut app, &ctx, "Import copy");
    assert_eq!(app.config.macros.len(), 2);
    assert_eq!(app.macro_dialog.selected_macro_idx, 1);
    assert!(app.save_pending);
    assert!(handle.writes.borrow().is_empty());
}

#[test]
fn profile_controls_fit_the_minimum_window_with_the_application_font() {
    let (mut app, handle) = app_with_mouse(crate::protocol::PRODUCT_ID_WIRED);
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let screen = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(960., 680.));
    let mut visible = Vec::new();
    for _ in 0..4 {
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| app.show_settings(ctx),
        );
        visible.clear();
        for clipped in output.shapes {
            if let egui::Shape::Text(text) = clipped.shape {
                let bounds = text.visual_bounding_rect();
                if clipped.clip_rect.intersect(screen).contains_rect(bounds)
                    && text.galley.rows.len() == 1
                {
                    visible.push(text.galley.text().to_owned());
                }
            }
        }
    }
    for label in [
        "Add",
        "Delete",
        "Rename",
        "Reset",
        "Import profile",
        "Export profile",
        "Save DPI",
        "Macro Manager",
    ] {
        assert!(
            visible.iter().any(|s| s == label),
            "{label} is wrapped or clipped"
        );
    }
    assert!(handle.writes.borrow().is_empty());
}

#[test]
fn a_profile_sequence_can_be_edited_without_changing_the_original() {
    let (mut app, handle) = app_with_mouse(crate::protocol::PRODUCT_ID_WIRED);
    let ctx = egui::Context::default();
    let mut saved = app.config.macros[0].to_device_macro();
    saved.events[0].delay_ms = Some(60);
    saved.mode = crate::macros::PlaybackMode::WhileHeld;
    app.config.profiles.profiles[0] = Profile::default().with_macro(5, &saved).unwrap();
    click(&mut app, &ctx, "Macro Manager");
    click(&mut app, &ctx, "Copy from profile");
    let item = &app.config.macros[1];
    assert_eq!(item.name, "Macro 1 (2)");
    assert_eq!(
        item.to_device_macro().build_block().unwrap(),
        saved.build_block().unwrap()
    );
    click(&mut app, &ctx, "Clear All");
    assert!(app.config.macros[1].events.is_empty());
    assert_eq!(
        app.config.profiles.active_profile().macro_bindings[0].sequence,
        saved
    );
    app.config.validate().unwrap();
    assert!(handle.writes.borrow().is_empty());
}
