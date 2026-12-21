//! Single-item exchange. Imported identifiers and active device state never
//! cross the file boundary. Validate before publishing a new local item.

mod windows;

use super::{next_id, unique_name, AppConfig};
use crate::macros::MacroItem;
use crate::profiles::Profile;
use crate::protocol::{buttons::ButtonAction, ApplyBurst};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use tempfile::NamedTempFile;

const MAX_SIZE: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Transfer {
    ImportProfile,
    ExportProfile,
    ImportMacro,
    ExportMacro(usize),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u8,
    item: Item,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Item {
    Profile(Profile),
    Macro(MacroItem),
}

fn check_name(name: &str) -> Result<()> {
    ensure!(
        !name.trim().is_empty() && !name.chars().any(char::is_control),
        "Invalid name"
    );
    Ok(())
}

impl Item {
    fn check(&self) -> Result<()> {
        match self {
            Self::Macro(m) => {
                check_name(&m.name)?;
                m.to_device_macro().validate_draft()?;
            }
            Self::Profile(p) => {
                check_name(&p.name)?;
                ensure!(
                    !p.buttons
                        .actions()
                        .iter()
                        .any(|a| matches!(a, ButtonAction::Raw(..))),
                    "Remap unknown button codes before exchanging this profile."
                );
                ApplyBurst::build(&p.sensor, &p.power, p.polling_rate, &p.buttons)?;
                p.check_upload()?;
                for binding in &p.macro_bindings {
                    check_name(&binding.sequence.name)?;
                }
            }
        }
        Ok(())
    }
}

impl Transfer {
    pub fn importing(self) -> bool {
        matches!(self, Self::ImportProfile | Self::ImportMacro)
    }

    pub fn windows_extension(self) -> &'static str {
        match self {
            Self::ImportProfile | Self::ExportProfile => "pro",
            Self::ImportMacro | Self::ExportMacro(_) => "macro",
        }
    }

    pub fn execute(self, cfg: &mut AppConfig, path: &Path) -> Result<()> {
        ensure!(cfg.load_error().is_none(), "Local settings protected");
        let extension = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let windows = extension.eq_ignore_ascii_case(self.windows_extension());
        ensure!(
            windows || extension.eq_ignore_ascii_case("toml"),
            "Choose a .toml or .{} file.",
            self.windows_extension()
        );
        if self.importing() {
            let metadata = fs::symlink_metadata(path)?;
            ensure!(
                metadata.is_file() && metadata.len() <= MAX_SIZE,
                "Choose a regular file up to 1 MiB."
            );
            let mut data = Vec::new();
            File::open(path)?
                .take(MAX_SIZE + 1)
                .read_to_end(&mut data)?;
            ensure!(data.len() as u64 <= MAX_SIZE, "File exceeds 1 MiB");
            let item = if windows {
                match self {
                    Self::ImportProfile => Item::Profile(windows::decode_profile(&data)?),
                    _ => Item::Macro(windows::decode_macro(&data)?),
                }
            } else {
                let doc: Document = toml::from_str(std::str::from_utf8(&data)?)
                    .map_err(|_| anyhow::anyhow!("Invalid X3 exchange file"))?;
                ensure!(doc.version == 1, "Unsupported exchange version");
                doc.item
            };
            item.check()?;
            match (self, item) {
                (Self::ImportProfile, Item::Profile(mut p)) => {
                    let list = &mut cfg.profiles.profiles;
                    p.id = next_id("profile", list.iter().map(|p| p.id.as_str()));
                    p.name = unique_name(&p.name, list.iter().map(|p| p.name.as_str()));
                    list.push(p);
                    cfg.profiles.active_index = list.len() - 1;
                    cfg.profiles.mouse = None;
                }
                (Self::ImportMacro, Item::Macro(mut m)) => {
                    m.id = next_id("macro", cfg.macros.iter().map(|m| m.id.as_str()));
                    m.name = unique_name(&m.name, cfg.macros.iter().map(|m| m.name.as_str()));
                    cfg.macros.push(m);
                }
                _ => bail!("Wrong file type. Choose the matching import action."),
            }
            return Ok(());
        }

        let item = match self {
            Self::ExportProfile => Item::Profile(cfg.profiles.active_profile().clone()),
            Self::ExportMacro(i) => {
                Item::Macro(cfg.macros.get(i).context("Select a macro")?.clone())
            }
            _ => unreachable!(),
        };
        item.check()?;
        let data = if windows {
            match item {
                Item::Profile(p) => windows::encode_profile(&p)?,
                Item::Macro(m) => windows::encode_macro(&m)?,
            }
        } else {
            toml::to_string_pretty(&Document { version: 1, item })?.into_bytes()
        };
        ensure!(data.len() as u64 <= MAX_SIZE, "Export exceeds 1 MiB");
        let parent = path.parent().context("Choose an export directory")?;
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        check_destination(path, parent, &AppConfig::config_path())?;
        let mut tmp = NamedTempFile::new_in(parent)?;
        tmp.write_all(&data)?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(path)
            .map_err(|e| match e.error.kind() {
                std::io::ErrorKind::AlreadyExists => {
                    anyhow::anyhow!("File exists. Choose a different name.")
                }
                _ => e.error.into(),
            })?;
        Ok(())
    }
}

// Even before the first save, an exchange document must never become config.toml.
fn check_destination(path: &Path, parent: &Path, config: &Path) -> Result<()> {
    if path.file_name() == config.file_name() {
        if let Some(dir) = config.parent() {
            match dir.canonicalize() {
                Ok(dir) => ensure!(
                    parent.canonicalize()? != dir,
                    "Choose a separate exchange file."
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buttons::{available_actions, SHORTCUT_PRESETS};
    use crate::macros::PlaybackMode;
    use std::os::unix::fs::symlink;

    #[test]
    fn exported_profile_matches_fields_reexported_by_x3_on_windows() {
        // Values from the Windows 11 round trip in docs/reverse-engineering.md.
        // Check both DPI tables independently of the Linux decoder.
        let mut p = Profile {
            name: "Fedora X3 06".into(),
            ..Default::default()
        };
        p.sensor.dpi_stages[1] = 1000;
        p.sensor.lod = crate::protocol::LiftOffDistance::OneMm;
        p.power.sleep_minutes = 0.5;
        p.power.deep_sleep_minutes = 10;
        p.power.key_debounce_ms = 8;
        let data = windows::encode_profile(&p).unwrap();
        assert_eq!(data.len(), 32_992);
        let field = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        for (i, value) in [16, 20, 48, 64, 100, 520, 0, 0].into_iter().enumerate() {
            assert_eq!(field(0x8c4 + i * 4), value);
            assert_eq!(field(0x8e4 + i * 4), value);
            assert_eq!(field(0x904 + i * 4), u32::from(i < 6));
        }
        assert_eq!(field(0x8b4), 0);
        assert_eq!(field(0x92c), 10);
        assert_eq!(field(0x930), 1);
        assert_eq!(field(0x934), 0);
        assert_eq!(field(0x938), 3);
        assert_eq!(field(0x958), 4);
        for (slot, action) in [(0, 1), (1, 2), (2, 3), (6, 4), (7, 5)] {
            assert_eq!(data[0x9a1 + slot * 0x4f8], action);
        }
    }

    #[test]
    fn profiles_round_trip_into_new_local_ids_preserving_shared_block_snapshots() {
        let dir = tempfile::tempdir().unwrap();
        for ext in ["pro", "toml"] {
            let mut cfg = AppConfig::default();
            let mut m = cfg.macros[0].to_device_macro();
            m.events[0].delay_ms = Some(20);
            m.mode = PlaybackMode::WhileHeld;
            let mut p = Profile::default().with_macro(4, &m).unwrap();
            p.name = "Ação 🦈".into();
            p.sensor.enabled_mask = Some(0x15);
            p.sensor.colors[2] = [1, 2, 3];
            p.buttons.button5_backward = ButtonAction::KeyboardShortcut {
                modifiers: 5,
                key: 4,
            };
            cfg.profiles.profiles[0] = p.clone();
            let path = dir.path().join(format!("profile.{ext}"));
            Transfer::ExportProfile.execute(&mut cfg, &path).unwrap();
            let saved = fs::read(&path).unwrap();
            if ext == "pro" {
                assert_eq!(saved.len(), 32992);
                assert_eq!(saved[0x904], 1);
                assert_eq!(saved[0x908], 0);
                assert_eq!(saved[0x9a1 + 6 * 0x4f8], 0x11);
                assert_eq!(&saved[0xde0 + 6 * 0x4f8..0xde4 + 6 * 0x4f8], &[6, 1, 20, 0]);
            }
            cfg.profiles.mouse = Some(Profile::default());
            assert!(Transfer::ExportProfile.execute(&mut cfg, &path).is_err());
            assert_eq!(fs::read(&path).unwrap(), saved);
            Transfer::ImportProfile.execute(&mut cfg, &path).unwrap();
            cfg.validate().unwrap();
            assert!(cfg.profiles.mouse.is_none());
            let q = cfg.profiles.active_profile();
            assert_ne!(q.id, p.id);
            assert_eq!(q.name, "Ação 🦈 (2)");
            assert_eq!(q.sensor, p.sensor);
            assert_eq!(q.power, p.power);
            assert_eq!(q.polling_rate, p.polling_rate);
            assert_eq!(q.buttons, p.buttons);
            assert_eq!(
                q.macro_bindings[0].sequence.build_block().unwrap(),
                m.build_block().unwrap()
            );
            assert_eq!(cfg.profiles.profiles[0].name, p.name);
        }
    }

    #[test]
    fn supported_menu_assignments_survive_profile_conversion() {
        for &a in available_actions()
            .iter()
            .chain(SHORTCUT_PRESETS.iter().map(|(_, _, a)| a))
        {
            let mut p = Profile::default();
            p.buttons.button4_forward = a;
            let data = windows::encode_profile(&p).unwrap();
            assert_eq!(windows::decode_profile(&data).unwrap().buttons, p.buttons);
        }
    }

    #[test]
    fn standalone_macro_records_have_a_bounded_count_and_preserve_event_times() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = AppConfig::default();
        let path = dir.path().join("tap.macro");
        let mut data = [0u8; 240];
        data[0] = b'A';
        data[0x30] = 3;
        data[0x34] = 2;
        data[0x38..0x40].copy_from_slice(&[0xf5, 1, 20, 0, 0xf5, 2, 246, 4]);
        fs::write(&path, data).unwrap();
        Transfer::ImportMacro.execute(&mut cfg, &path).unwrap();
        assert_eq!(cfg.macros[1].repeat_count, 3);
        let other = dir.path().join("export.macro");
        Transfer::ExportMacro(1).execute(&mut cfg, &other).unwrap();
        assert_eq!(fs::read(other).unwrap(), data);
        for (index, value) in [(0x34, 47), (0x3b, 255), (0x39, 2), (0x3a, 21), (0x3c, 0)] {
            let mut bad = data;
            bad[index] = value;
            fs::write(&path, bad).unwrap();
            assert!(Transfer::ImportMacro.execute(&mut cfg, &path).is_err());
        }
        assert_eq!(cfg.macros.len(), 2);
    }

    #[test]
    fn invalid_documents_do_not_mutate_config_and_export_never_clobbers() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = AppConfig::default();
        let path = dir.path().join("x.toml");
        cfg.macros[0].mode = PlaybackMode::UntilKey;
        let before = toml::to_string(&cfg).unwrap();
        Transfer::ExportMacro(0).execute(&mut cfg, &path).unwrap();
        let valid = fs::read_to_string(&path).unwrap();
        let link = dir.path().join("link.toml");
        symlink(&path, &link).unwrap();
        assert!(Transfer::ExportMacro(0).execute(&mut cfg, &link).is_err());
        assert!(Transfer::ImportMacro.execute(&mut cfg, &link).is_err());
        assert!(Transfer::ImportProfile.execute(&mut cfg, &path).is_err());
        assert!(Transfer::ExportMacro(0)
            .execute(&mut cfg, &link.with_extension("macro"))
            .is_err());
        for bad in [
            valid.replace("version = 1", "version = 2"),
            "broken".into(),
            " ".repeat(MAX_SIZE as usize + 1),
        ] {
            fs::write(&path, bad).unwrap();
            assert!(Transfer::ImportMacro.execute(&mut cfg, &path).is_err());
        }
        assert_eq!(toml::to_string(&cfg).unwrap(), before);
        fs::write(&path, valid).unwrap();
        Transfer::ImportMacro.execute(&mut cfg, &path).unwrap();
        assert_eq!(cfg.macros.len(), 2);
        assert_ne!(cfg.macros[0].id, cfg.macros[1].id);
        assert_eq!(cfg.macros[1].mode, PlaybackMode::UntilKey);
    }

    #[test]
    fn export_cannot_create_the_live_config_through_a_directory_alias() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        let alias = dir.path().join("alias");
        symlink(&real, &alias).unwrap();
        let config = real.join("config.toml");
        assert!(check_destination(&alias.join("config.toml"), &alias, &config).is_err());
        assert!(check_destination(&alias.join("profile.toml"), &alias, &config).is_ok());
        assert!(!config.exists());
    }

    #[test]
    fn exchange_requires_a_complete_profile_and_respects_windows_capacity() {
        let mut cfg = AppConfig::default();
        let dir = tempfile::tempdir().unwrap();
        let profile = cfg.profiles.active_profile_mut();
        for a in [
            ButtonAction::Macro { slot: 7 },
            ButtonAction::Raw(0xff, 0, 0),
        ] {
            profile.buttons.button4_forward = a;
            assert!(Item::Profile(profile.clone()).check().is_err());
        }
        let path = dir.path().join("full.macro");
        let pair = cfg.macros[0].events.clone();
        cfg.macros[0].events = pair.repeat(24);
        assert!(Transfer::ExportMacro(0).execute(&mut cfg, &path).is_err());
        assert!(!path.exists());
        cfg.macros[0].events = pair.repeat(23);
        Transfer::ExportMacro(0).execute(&mut cfg, &path).unwrap();
        Transfer::ImportMacro.execute(&mut cfg, &path).unwrap();
        assert_eq!(cfg.macros[1].events.len(), 46);
    }

    #[test]
    fn damaged_foreign_profiles_fail_before_selection() {
        let mut cfg = AppConfig::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.pro");
        let good = windows::encode_profile(cfg.profiles.active_profile()).unwrap();
        for at in [
            0,
            0x8a4,
            0x8c5,
            0x934,
            0x938,
            0x958,
            0x9a0,
            0x9a1,
            0x9a1 + 3 * 0x4f8,
        ] {
            let mut data = good.clone();
            data[at] = 255;
            if at == 0 {
                data[..200].fill(255);
            }
            fs::write(&path, data).unwrap();
            assert!(
                Transfer::ImportProfile.execute(&mut cfg, &path).is_err(),
                "{at:x}"
            );
        }
        assert_eq!(cfg.profiles.active_index, 0);
        assert_eq!(cfg.profiles.profiles.len(), 2);
    }
}
