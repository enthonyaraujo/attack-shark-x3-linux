//! Profile configuration and management.

use crate::protocol::{
    buttons::ButtonConfig, constants::PollingRate, power::PowerConfig, sensor::SensorConfig,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub sensor: SensorConfig,
    pub power: PowerConfig,
    pub polling_rate: PollingRate,
    pub buttons: ButtonConfig,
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
        }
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
