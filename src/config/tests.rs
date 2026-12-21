use super::*;
use crate::buttons::ButtonAction;
use crate::macros::{MacroEvent, PlaybackMode};
use crate::protocol::{build_sensor_report, SensorConfig};

#[test]
fn broken_files_remain_byte_identical_even_after_save_attempts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let valid = toml::to_string(&AppConfig::default()).unwrap();
    for data in [
        b"garbage {{{".to_vec(),
        vec![0xff, 0x00],
        Vec::new(),
        valid.replace("mode = 0", "mode = 3").into_bytes(),
        format!("extra_future_field = true\n{valid}").into_bytes(),
    ] {
        fs::write(&path, &data).unwrap();
        let mut cfg = AppConfig::load_from(&path);
        assert!(cfg.load_error().is_some());
        assert!(!cfg.auto_connect);
        cfg.profiles.active_profile_mut().name = "Edited".into();
        assert!(cfg.save_to(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), data);
    }
}

fn rejects_change(change: impl FnOnce(&mut AppConfig)) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut cfg = AppConfig::default();
    cfg.save_to(&path).unwrap();
    let original = fs::read(&path).unwrap();
    change(&mut cfg);
    assert!(cfg.save_to(&path).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);

    let invalid = toml::to_string(&cfg).unwrap();
    fs::write(&path, &invalid).unwrap();
    let mut reloaded = AppConfig::load_from(&path);
    assert!(reloaded.load_error().is_some());
    assert!(reloaded.save_to(&path).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
}

#[test]
fn validate_all_profiles_before_saving_or_rendering() {
    rejects_change(|c| c.profiles.profiles.clear());
    rejects_change(|c| c.profiles.active_index = 2);
    rejects_change(|c| c.profiles.profiles[1].id = "profile_1".into());
    rejects_change(|c| c.profiles.profiles[0].id.clear());
    rejects_change(|c| c.profiles.profiles[1].sensor.dpi_stages.clear());
    rejects_change(|c| c.profiles.profiles[1].sensor.dpi_stages[0] = 51);
    rejects_change(|c| c.profiles.profiles[1].sensor.colors.clear());
    rejects_change(|c| c.profiles.profiles[1].sensor.active_stage = 6);
    rejects_change(|c| c.profiles.profiles[1].sensor.enabled_mask = Some(0xfe));
    rejects_change(|c| c.profiles.profiles[1].power.key_debounce_ms = 51);
    rejects_change(|c| c.profiles.profiles[1].power.sleep_minutes = 0.4);
    rejects_change(|c| c.profiles.profiles[1].power.sleep_minutes = f32::NAN);
    rejects_change(|c| c.profiles.profiles[1].power.deep_sleep_minutes = 0);
    rejects_change(|c| c.profiles.profiles[1].buttons.button1_left = ButtonAction::ButtonOff);
    rejects_change(|c| {
        c.profiles.profiles[1].buttons.button4_forward = ButtonAction::Macro { slot: 8 }
    });
    rejects_change(|c| {
        c.profiles.profiles[1].buttons.button4_forward = ButtonAction::Raw(18, 0, 7)
    });
}

#[test]
fn invalid_macro_ids_and_sequences_are_protected() {
    rejects_change(|c| c.macros.push(MacroItem::default()));
    rejects_change(|c| c.macros[0].id.clear());
    rejects_change(|c| c.macros[0].delay_ms = 12);
    rejects_change(|c| c.macros[0].repeat_count = 0);
    rejects_change(|c| c.macros[0].events.truncate(1));
    rejects_change(|c| c.macros[0].events = vec![MacroEvent::press(0), MacroEvent::release(0)]);
    rejects_change(|c| c.macros[0].events = c.macros[0].events.repeat(26));
}

#[test]
fn valid_legacy_mode_and_empty_drafts_survive_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let old = toml::to_string(&AppConfig::default())
        .unwrap()
        .replace("mode = 0", "slot = 2")
        .replace("repeat_count = 1\n", "");
    fs::write(&path, old).unwrap();
    let mut cfg = AppConfig::load_from(&path);
    assert!(cfg.load_error().is_none());
    assert_eq!(cfg.macros[0].mode, PlaybackMode::WhileHeld);
    cfg.macros[0].events.clear();
    cfg.save_to(&path).unwrap();
    let draft = AppConfig::load_from(&path);
    assert!(draft.load_error().is_none());
    assert_eq!(draft.macros[0].mode, PlaybackMode::WhileHeld);
    assert!(draft.macros[0].to_device_macro().build_block().is_err());
}

#[test]
fn stale_or_concurrent_instances_cannot_clobber_the_file() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut cfg = AppConfig::load_from(&path);
    let mut stale = cfg.clone();
    cfg.save_to(&path).unwrap();
    assert!(stale.save_to(&path).is_err());
    let mut other = AppConfig::load_from(&path);
    let old = File::open(&path).unwrap();
    let lock = File::open(dir.path()).unwrap();
    lock.try_lock().unwrap();
    cfg.macros[0].repeat_count = 3;
    assert!(cfg.save_to(&path).is_err());
    drop(lock);
    cfg.save_to(&path).unwrap();
    assert_ne!(
        old.metadata().unwrap().ino(),
        fs::metadata(&path).unwrap().ino()
    );
    other.macros[0].repeat_count = 4;
    assert!(other.save_to(&path).is_err());
    assert_eq!(AppConfig::load_from(&path).macros[0].repeat_count, 3);
    fs::write(&path, "broken").unwrap();
    assert!(cfg.save_to(&path).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "broken");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn deleted_ids_cannot_collide_with_survivors() {
    let mut cfg = AppConfig::default();
    let profiles = &mut cfg.profiles;
    profiles.active_index = 1;
    profiles.delete_profile(0);
    assert_eq!(profiles.active_profile().id, "profile_2");
    profiles.add_profile("New".into());
    assert_ne!(profiles.active_profile().id, "profile_2");
    let items = &mut cfg.macros;
    items.push(MacroItem::new_in(items));
    items.remove(0);
    items.push(MacroItem::new_in(items));
    cfg.validate().unwrap();
}

#[test]
fn dpi_encoder_rejects_inconsistent_tables_without_panicking() {
    let mut sensor = SensorConfig::default();
    sensor.dpi_stages.clear();
    assert!(build_sensor_report(&sensor).is_err());
    sensor.dpi_stages = vec![800; 8];
    sensor.enabled_mask = None;
    sensor.active_stage = 7;
    assert_eq!(build_sensor_report(&sensor).unwrap()[5], 255);
    sensor.dpi_stages.push(800);
    assert!(build_sensor_report(&sensor).is_err());
    sensor.active_stage = usize::MAX;
    assert!(build_sensor_report(&sensor).is_err());
}

#[test]
fn removing_a_key_from_a_chord_removes_its_matching_event() {
    for index in [0, 2] {
        let mut item = MacroItem {
            events: vec![
                MacroEvent::press(4),
                MacroEvent::press(5),
                MacroEvent::release(4),
                MacroEvent::release(5),
            ],
            ..Default::default()
        };
        item.remove_keystroke(index);
        assert_eq!(item.events, [MacroEvent::press(5), MacroEvent::release(5)]);
    }
}

#[test]
fn refuse_unmatched_duplicate_or_broken_profile_sequences() {
    use crate::profiles::MacroBinding;
    let binding = MacroBinding {
        button: 5,
        sequence: MacroItem::default().to_device_macro(),
    };
    rejects_change(|c| c.profiles.profiles[0].macro_bindings.push(binding.clone()));
    rejects_change(|c| {
        let profile = &mut c.profiles.profiles[0];
        profile.buttons.button5_backward = ButtonAction::Macro { slot: 8 };
        profile.macro_bindings = vec![binding.clone(), binding.clone()];
    });
    rejects_change(|c| {
        let profile = &mut c.profiles.profiles[0];
        profile.buttons.button5_backward = ButtonAction::Macro { slot: 8 };
        profile.macro_bindings.push(binding.clone());
        profile.macro_bindings[0].sequence.events.clear();
    });
    rejects_change(|c| {
        c.profiles.profiles[0].macro_bindings.push(MacroBinding {
            button: 0,
            ..binding
        });
    });
}
