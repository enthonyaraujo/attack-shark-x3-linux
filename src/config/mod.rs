//! Persistent application configuration and state storage.

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

use crate::macros::MacroItem;
use crate::profiles::ProfileManager;
use crate::protocol::ApplyBurst;
pub(crate) mod exchange;

#[derive(Debug, Clone, Default)]
enum Source {
    #[default]
    Missing,
    Loaded(String),
    Protected(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    pub profiles: ProfileManager,
    pub macros: Vec<MacroItem>,
    pub auto_connect: bool,
    pub dark_theme: bool,
    #[serde(skip)]
    source: Source,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            profiles: ProfileManager::default(),
            macros: vec![MacroItem::default()],
            auto_connect: true,
            dark_theme: true,
            source: Source::Missing,
        }
    }
}

pub(crate) fn next_id<'a>(prefix: &str, ids: impl Iterator<Item = &'a str>) -> String {
    let used: HashSet<_> = ids.collect();
    let mut n = used.len() + 1;
    while used.contains(format!("{prefix}_{n}").as_str()) {
        n += 1;
    }
    format!("{prefix}_{n}")
}

pub(crate) fn unique_name<'a>(name: &str, names: impl Iterator<Item = &'a str>) -> String {
    let used: HashSet<_> = names.collect();
    let mut value = name.to_owned();
    let mut i = 2;
    while used.contains(value.as_str()) {
        value = format!("{name} ({i})");
        i += 1;
    }
    value
}

fn read_file(path: &Path) -> Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
        Ok(meta) => ensure!(meta.is_file(), "Expected a regular config file"),
    }
    Ok(Some(fs::read_to_string(path)?))
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        let mut path = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        path.push("attack-shark-x3");
        path.push("config.toml");
        path
    }

    pub fn validate(&self) -> Result<()> {
        let profiles = &self.profiles.profiles;
        ensure!(!profiles.is_empty(), "No saved profiles");
        ensure!(
            self.profiles.active_index < profiles.len(),
            "Invalid active profile"
        );
        let mut ids = HashSet::new();
        for (i, p) in profiles.iter().enumerate() {
            ensure!(
                !p.id.trim().is_empty() && p.id != "device" && ids.insert(&p.id),
                "Missing, reserved or duplicate profile ID at position {}",
                i + 1
            );
            ensure!(
                !p.name.trim().is_empty(),
                "Empty profile name at position {}",
                i + 1
            );
            ApplyBurst::build(&p.sensor, &p.power, p.polling_rate, &p.buttons)
                .and_then(|_| p.validate_bindings())
                .with_context(|| format!("Invalid profile {}", i + 1))?;
        }
        ids.clear();
        for (i, m) in self.macros.iter().enumerate() {
            ensure!(
                !m.id.trim().is_empty() && ids.insert(&m.id),
                "Missing or duplicate macro ID at position {}",
                i + 1
            );
            ensure!(
                !m.name.trim().is_empty(),
                "Empty macro name at position {}",
                i + 1
            );
            m.to_device_macro()
                .validate_draft()
                .with_context(|| format!("Invalid macro {}", i + 1))?;
        }
        Ok(())
    }

    pub fn load() -> Self {
        Self::load_from(&Self::config_path())
    }

    pub(crate) fn load_from(path: &Path) -> Self {
        match Self::try_load(path) {
            Ok(config) => config,
            Err(error) => Self {
                source: Source::Protected(format!("{error:#}")),
                auto_connect: false,
                ..Self::default()
            },
        }
    }

    fn try_load(path: &Path) -> Result<Self> {
        let Some(content) = read_file(path)? else {
            return Ok(Self::default());
        };
        // Parser errors may quote entire lines of personal macro data.
        let mut cfg: Self = toml::from_str(&content).map_err(|e: toml::de::Error| {
            let line = e.span().map(|s| {
                content.as_bytes()[..s.start]
                    .iter()
                    .filter(|&&b| b == b'\n')
                    .count()
                    + 1
            });
            anyhow::anyhow!(
                "Invalid configuration{}",
                line.map(|n| format!(" near line {n}")).unwrap_or_default()
            )
        })?;
        cfg.validate()?;
        cfg.source = Source::Loaded(content);
        Ok(cfg)
    }

    /// A protected file must be repaired or moved before reopening the app.
    pub fn load_error(&self) -> Option<&str> {
        match &self.source {
            Source::Protected(reason) => Some(reason),
            _ => None,
        }
    }

    pub fn save(&mut self) -> Result<()> {
        self.save_to(&Self::config_path())
    }

    pub(crate) fn save_to(&mut self, path: &Path) -> Result<()> {
        let expected = match &self.source {
            Source::Missing => None,
            Source::Loaded(content) => Some(content.as_str()),
            Source::Protected(reason) => bail!("Config file protected. {reason}"),
        };
        self.validate()?;
        let content = toml::to_string_pretty(self)?;
        let parent = path.parent().context("Missing configuration directory")?;
        fs::create_dir_all(parent)?;
        // The directory lock survives an atomic replacement of config.toml.
        let directory = File::open(parent)?;
        directory
            .try_lock()
            .context("Another instance is saving settings")?;
        ensure!(
            read_file(path)?.as_deref() == expected,
            "Config file changed outside this window. Reopen the app before editing."
        );
        if expected == Some(content.as_str()) {
            return Ok(());
        }
        let mut temp = NamedTempFile::new_in(parent)?;
        temp.write_all(content.as_bytes())?;
        temp.as_file().sync_all()?;
        if expected.is_some() {
            temp.persist(path)?;
        } else {
            temp.persist_noclobber(path)?;
        }
        self.source = Source::Loaded(content);
        directory.sync_all()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
