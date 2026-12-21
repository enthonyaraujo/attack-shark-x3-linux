//! Profile configuration and management.

use crate::protocol::buttons::{button_hardware_macro_block, ButtonAction, ButtonConfig};
use crate::protocol::{build_buttons_report, DeviceMacro, PollingRate, PowerConfig, SensorConfig};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};

/// A hardware block is shared by all profiles. Keep the assigned sequence
/// independent of subsequent edits or deletions in the macro library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MacroBinding {
    pub button: usize,
    pub sequence: DeviceMacro,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub sensor: SensorConfig,
    pub power: PowerConfig,
    pub polling_rate: PollingRate,
    pub buttons: ButtonConfig,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub macro_bindings: Vec<MacroBinding>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: "profile_1".into(),
            name: "Profile 1".into(),
            sensor: SensorConfig::default(),
            power: PowerConfig::default(),
            polling_rate: PollingRate::Hz1000,
            buttons: ButtonConfig::default(),
            macro_bindings: Vec::new(),
        }
    }
}

impl Profile {
    pub(crate) fn with_macro(&self, button: usize, sequence: &DeviceMacro) -> Result<Self> {
        let slot = button_hardware_macro_block(button).context("Invalid button")?;
        let mut next = self.clone();
        *next.buttons.action_mut(button).context("Invalid button")? = ButtonAction::Macro { slot };
        next.macro_bindings.retain(|b| b.button != button);
        next.macro_bindings.push(MacroBinding {
            button,
            sequence: sequence.clone(),
        });
        build_buttons_report(&next.buttons)?;
        next.validate_bindings()?;
        Ok(next)
    }

    pub(crate) fn discard_unmapped_macros(&mut self) {
        let actions = self.buttons.actions();
        self.macro_bindings.retain(|binding| {
            matches!(
                binding.button.checked_sub(1).and_then(|i| actions.get(i)),
                Some(ButtonAction::Macro { .. })
            )
        });
    }

    // Older profiles and snapshots read via 0xA0 have mappings without data.
    // Keep those editable locally, but never infer a sequence from a slot.
    pub(crate) fn validate_bindings(&self) -> Result<()> {
        let mut seen = [false; 5];
        for binding in &self.macro_bindings {
            let button = binding.button;
            let slot = button_hardware_macro_block(button).context("Invalid bound button")?;
            ensure!(!seen[button - 1], "Duplicate macro for button {button}");
            seen[button - 1] = true;
            ensure!(
                self.buttons.actions()[button - 1] == ButtonAction::Macro { slot },
                "Macro does not match button {button}"
            );
            ensure!(
                !binding.sequence.name.trim().is_empty(),
                "Empty bound macro name"
            );
            binding
                .sequence
                .build_block()
                .with_context(|| format!("Invalid macro for button {button}"))?;
        }
        Ok(())
    }

    pub(crate) fn check_upload(&self) -> Result<()> {
        self.validate_bindings()?;
        for (i, action) in self.buttons.actions().into_iter().enumerate() {
            let button = i + 1;
            if matches!(action, ButtonAction::Macro { .. }) {
                ensure!(
                    self.macro_bindings.iter().any(|b| b.button == button),
                    "Button {button} has no saved sequence. Use Save to profile in Macro Manager or remap the button."
                );
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileManager {
    pub profiles: Vec<Profile>,
    pub active_index: usize,
    /// A wireless snapshot is never persisted over the selected local profile.
    #[serde(skip)]
    pub mouse: Option<Profile>,
}

impl Default for ProfileManager {
    fn default() -> Self {
        Self {
            profiles: vec![
                Profile {
                    id: "profile_1".into(),
                    name: "Profile 1".into(),
                    ..Default::default()
                },
                Profile {
                    id: "profile_2".into(),
                    name: "Profile 2 (Gaming)".into(),
                    ..Default::default()
                },
            ],
            active_index: 0,
            mouse: None,
        }
    }
}

impl ProfileManager {
    pub fn show_mouse(&mut self, settings: crate::device::MouseSettings) {
        self.mouse = Some(Profile {
            id: "device".into(),
            name: "Mouse settings".into(),
            sensor: settings.sensor,
            power: settings.power,
            polling_rate: settings.polling_rate,
            buttons: settings.buttons,
            macro_bindings: Vec::new(),
        });
    }

    pub fn active_profile(&self) -> &Profile {
        let idx = self.active_index.min(self.profiles.len().saturating_sub(1));
        self.mouse.as_ref().unwrap_or_else(|| &self.profiles[idx])
    }

    pub fn active_profile_mut(&mut self) -> &mut Profile {
        let idx = self.active_index.min(self.profiles.len().saturating_sub(1));
        self.mouse
            .as_mut()
            .unwrap_or_else(|| &mut self.profiles[idx])
    }

    pub fn add_profile(&mut self, name: String) -> usize {
        let id = crate::config::next_id("profile", self.profiles.iter().map(|p| p.id.as_str()));
        let profile = Profile {
            id,
            name,
            ..self.mouse.take().unwrap_or_default()
        };
        self.profiles.push(profile);
        self.active_index = self.profiles.len() - 1;
        self.active_index
    }

    pub fn delete_profile(&mut self, index: usize) -> bool {
        if self.mouse.is_some() || self.profiles.len() <= 1 || index >= self.profiles.len() {
            return false;
        }
        self.profiles.remove(index);
        if index < self.active_index {
            self.active_index -= 1;
        }
        self.active_index = self.active_index.min(self.profiles.len() - 1);
        true
    }

    pub fn rename_profile(&mut self, index: usize, new_name: String) {
        if let Some(p) = self.profiles.get_mut(index) {
            p.name = new_name;
        }
    }

    pub fn reset_active(&mut self) {
        let name = self.active_profile().name.clone();
        let id = self.active_profile().id.clone();
        *self.active_profile_mut() = Profile {
            id,
            name,
            ..Default::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_values_are_transient_until_explicitly_copied() {
        let mut profiles = ProfileManager::default();
        let saved = toml::to_string(&profiles).unwrap();
        profiles.show_mouse(crate::device::MouseSettings {
            firmware: 0x1000,
            polling_rate: PollingRate::Hz250,
            sensor: SensorConfig::default(),
            power: PowerConfig::default(),
            buttons: ButtonConfig::default(),
        });
        profiles.active_profile_mut().sensor.active_stage = 3;
        assert_eq!(profiles.active_profile().polling_rate, PollingRate::Hz250);
        assert_eq!(toml::to_string(&profiles).unwrap(), saved);
        assert!(!profiles.delete_profile(0));
        profiles.add_profile("From mouse".into());
        assert!(profiles.mouse.is_none());
        assert_eq!(profiles.active_profile().sensor.active_stage, 3);
        assert_eq!(profiles.profiles[0].sensor.active_stage, 0);
        assert_eq!(profiles.active_profile().name, "From mouse");
    }
}
