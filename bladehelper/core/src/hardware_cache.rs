use crate::config::{reject_reparse_point, restrict_path_permissions, DaemonConfig};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Runtime-probed hardware capability flags cached for a single laptop model & firmware.
///
/// Each optional capability uses `Option<bool>` so `"probed and unsupported"` (`Some(false)`)
/// is distinct from `"not yet probed"` (`None`). Adding new optional fields in future releases
/// will automatically trigger a one-time probe for only the new fields without invalidating
/// previously cached capabilities.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedHardwareProfile {
    /// USB PID of the probed device.
    pub pid: u16,
    /// EC firmware version at the time of probing (firmware changes invalidate the cache).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmware: Option<String>,
    /// Probed support for `fn-key-row` (`0x0286`). `None` means not yet probed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fn_key_row: Option<bool>,
    /// Probed support for `kbd-rgb` (HID LampArray `UP:0x0059`). `None` means not yet probed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kbd_rgb: Option<bool>,
}

/// Persistent machine-wide cache of runtime-probed hardware capabilities, keyed by model prefix.
///
/// Stored separately from `daemon.toml` (at `hardware_cache.toml`) so user settings and
/// auto-probed hardware metadata remain cleanly decoupled.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareCache {
    #[serde(default)]
    pub models: BTreeMap<String, CachedHardwareProfile>,
}

impl HardwareCache {
    /// Returns the default OS-specific hardware cache file path
    /// (`C:\ProgramData\bladehelper\hardware_cache.toml` on Windows).
    pub fn default_path() -> Option<PathBuf> {
        DaemonConfig::default_dir().map(|dir| dir.join("hardware_cache.toml"))
    }

    /// Loads the hardware cache from `path`, returning an empty cache if missing, unreadable,
    /// invalid TOML, or a reparse point/symlink.
    pub fn load_from(path: &Path) -> Self {
        if let Some(parent) = path.parent() {
            if parent.exists() && reject_reparse_point(parent).is_err() {
                log::warn!(
                    "Refusing to load hardware cache from reparse-point directory {}",
                    parent.display()
                );
                return Self::default();
            }
        }
        if path.exists() && reject_reparse_point(path).is_err() {
            log::warn!(
                "Refusing to load hardware cache from reparse-point file {}",
                path.display()
            );
            return Self::default();
        }
        match fs::read_to_string(path) {
            Ok(contents) => toml::from_str(&contents).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    /// Loads the hardware cache from the default OS path.
    pub fn load() -> Self {
        Self::default_path()
            .map(|p| Self::load_from(&p))
            .unwrap_or_default()
    }

    /// Saves the hardware cache atomically to `path`, rejecting reparse points/symlinks and
    /// restricting permissions to match `daemon.toml`.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            reject_reparse_point(parent)?;
            restrict_path_permissions(parent)?;
        }
        if path.exists() {
            reject_reparse_point(path)?;
        }
        let body = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp_path = path.with_extension("toml.tmp");
        if tmp_path.exists() {
            reject_reparse_point(&tmp_path)?;
        }
        fs::write(&tmp_path, body)?;
        if let Err(e) = restrict_path_permissions(&tmp_path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(e);
        }
        fs::rename(&tmp_path, path)?;
        Ok(())
    }

    /// Saves the hardware cache to the default OS path.
    pub fn save(&self) -> std::io::Result<()> {
        if let Some(path) = Self::default_path() {
            self.save_to(&path)?;
        }
        Ok(())
    }

    /// Returns the cached profile for `model` only if both `pid` and `firmware` match.
    ///
    /// If the EC firmware version changed (e.g. after a firmware update) or the PID differs,
    /// returns `None` so the caller re-probes the device.
    pub fn get_valid(
        &self,
        model: &str,
        pid: u16,
        firmware: Option<&str>,
    ) -> Option<&CachedHardwareProfile> {
        self.models
            .get(model)
            .filter(|entry| entry.pid == pid && entry.firmware.as_deref() == firmware)
    }

    /// Inserts or replaces the cached profile for `model`.
    pub fn upsert(&mut self, model: String, profile: CachedHardwareProfile) {
        self.models.insert(model, profile);
    }
}
