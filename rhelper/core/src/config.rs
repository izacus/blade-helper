#[cfg(not(windows))]
use directories::ProjectDirs;
use librazer::types::{LogoMode, PerfMode};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// Persistent daemon configuration for automatic power-profile switching.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DaemonConfig {
    /// Automatically switch performance mode when plugging/unplugging power.
    #[serde(default = "default_true")]
    pub auto_switch_power_profile: bool,
    /// Performance mode to apply when plugged into AC / USB-C power.
    #[serde(default = "default_ac_perf_mode")]
    pub ac_perf_mode: PerfMode,
    /// Performance mode to apply when running on battery.
    #[serde(default = "default_battery_perf_mode")]
    pub battery_perf_mode: PerfMode,
    /// Polling interval in milliseconds for power-source & telemetry updates.
    #[serde(default = "default_poll_interval_ms")]
    pub poll_interval_ms: u64,
    /// Automatically disable the lid logo light on battery and restore it on AC power.
    #[serde(default)]
    pub disable_lid_logo_on_battery: bool,
    /// Saved lid logo mode to restore when returning to AC power.
    #[serde(default)]
    pub saved_lid_logo_mode: Option<LogoMode>,
}

fn default_true() -> bool {
    true
}

fn default_ac_perf_mode() -> PerfMode {
    PerfMode::Balanced
}

fn default_battery_perf_mode() -> PerfMode {
    PerfMode::BatterySaver
}

fn default_poll_interval_ms() -> u64 {
    2000
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            auto_switch_power_profile: true,
            ac_perf_mode: PerfMode::Balanced,
            battery_perf_mode: PerfMode::BatterySaver,
            poll_interval_ms: 2000,
            disable_lid_logo_on_battery: false,
            saved_lid_logo_mode: None,
        }
    }
}

impl DaemonConfig {
    /// Returns the default OS-specific machine-wide config file path.
    ///
    /// On Windows, uses `%ProgramData%\rhelper\daemon.toml` so settings are shared across all
    /// users and accessible to `rhelper-daemon` when running as a Windows Service (`LocalSystem`).
    #[cfg(windows)]
    pub fn default_path() -> Option<PathBuf> {
        let base = std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        Some(base.join("rhelper").join("daemon.toml"))
    }

    /// Returns the default OS-specific config file path.
    #[cfg(not(windows))]
    pub fn default_path() -> Option<PathBuf> {
        ProjectDirs::from("com", "razer-laptop-tools", "rhelper")
            .map(|dirs| dirs.config_dir().join("daemon.toml"))
    }

    /// Loads config from `path`, returning defaults if the file doesn't exist.
    pub fn load_from(path: &PathBuf) -> Self {
        match fs::read_to_string(path) {
            Ok(contents) => toml::from_str(&contents).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    /// Loads config from the default OS path.
    pub fn load() -> Self {
        Self::default_path()
            .map(|p| Self::load_from(&p))
            .unwrap_or_default()
    }

    /// Saves config to `path`, creating parent directories as needed.
    pub fn save_to(&self, path: &PathBuf) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let body = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(path, body)
    }

    /// Saves config to the default OS path.
    pub fn save(&self) -> std::io::Result<()> {
        if let Some(path) = Self::default_path() {
            self.save_to(&path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_daemon_config_toml_roundtrip() {
        let cfg = DaemonConfig {
            auto_switch_power_profile: true,
            ac_perf_mode: PerfMode::Performance,
            battery_perf_mode: PerfMode::BatteryBalanced,
            poll_interval_ms: 1500,
            disable_lid_logo_on_battery: true,
            saved_lid_logo_mode: Some(LogoMode::Breathing),
        };
        let toml_str = toml::to_string_pretty(&cfg).unwrap();
        let parsed: DaemonConfig = toml::from_str(&toml_str).unwrap();
        assert_eq!(parsed, cfg);
    }

    #[test]
    fn test_daemon_config_defaults_from_empty() {
        let parsed: DaemonConfig = toml::from_str("").unwrap();
        assert_eq!(parsed, DaemonConfig::default());
        assert!(parsed.auto_switch_power_profile);
        assert_eq!(parsed.ac_perf_mode, PerfMode::Balanced);
        assert_eq!(parsed.battery_perf_mode, PerfMode::BatterySaver);
        assert!(!parsed.disable_lid_logo_on_battery);
        assert_eq!(parsed.saved_lid_logo_mode, None);
    }

    #[cfg(windows)]
    #[test]
    fn test_default_path_uses_program_data() {
        let path = DaemonConfig::default_path().expect("ProgramData path should resolve");
        assert_eq!(path.file_name().unwrap(), "daemon.toml");
        assert_eq!(path.parent().unwrap().file_name().unwrap(), "rhelper");
    }
}
