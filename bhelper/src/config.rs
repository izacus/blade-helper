use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const APP_NAME: &str = "blade-helper";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub device: DeviceConfig,
    #[serde(default)]
    pub settings: SettingsConfig,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DeviceConfig {
    pub cached_pid: Option<u16>,
    pub model: Option<String>,
    pub model_prefix: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SettingsConfig {
    pub default_profile: Option<String>,
}

pub struct ConfigManager {
    config: Config,
    path: PathBuf,
}

impl ConfigManager {
    pub fn load() -> Result<Self> {
        let path = Self::config_path()?;
        let config: Config = confy::load(APP_NAME, None)?;
        Ok(Self { config, path })
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut Config {
        &mut self.config
    }

    pub fn save(&self) -> Result<()> {
        confy::store(APP_NAME, None, &self.config)?;
        Ok(())
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    pub fn config_path() -> Result<PathBuf> {
        let path = confy::get_configuration_file_path(APP_NAME, None)?;
        Ok(path)
    }

    pub fn get_cached_pid(&self) -> Option<u16> {
        self.config.device.cached_pid
    }

    pub fn set_cached_device(&mut self, pid: u16, model: &str, model_prefix: &str) -> Result<()> {
        self.config.device.cached_pid = Some(pid);
        self.config.device.model = Some(model.to_string());
        self.config.device.model_prefix = Some(model_prefix.to_string());
        self.save()
    }

    pub fn clear_cache(&mut self) -> Result<()> {
        self.config.device.cached_pid = None;
        self.config.device.model = None;
        self.config.device.model_prefix = None;
        self.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V0_9_BHELPER_TOML: &str = r#"
[device]
cached_pid = 709
model = "Razer Blade 14 (2025)"
model_prefix = "RZ09-0530"

[settings]
default_profile = "Balanced"
"#;

    #[test]
    fn compat_bhelper_app_name_is_stable() {
        assert_eq!(APP_NAME, "blade-helper");
    }

    #[test]
    fn compat_v0_9_bhelper_config_loads() {
        let path =
            std::env::temp_dir().join(format!("bhelper-compat-v09-{}.toml", std::process::id()));
        std::fs::write(&path, V0_9_BHELPER_TOML).unwrap();
        let cfg: Config =
            confy::load_path(&path).expect("v0.9 bhelper config.toml must parse via confy");
        let _ = std::fs::remove_file(&path);

        assert_eq!(cfg.device.cached_pid, Some(0x02c5));
        assert_eq!(cfg.device.model.as_deref(), Some("Razer Blade 14 (2025)"));
        assert_eq!(cfg.device.model_prefix.as_deref(), Some("RZ09-0530"));
        assert_eq!(cfg.settings.default_profile.as_deref(), Some("Balanced"));
    }

    #[test]
    fn compat_bhelper_partial_and_future_fields_load() {
        let doc = r#"
[device]
cached_pid = 709
future_device_field = "ignored"

[future_section]
enabled = true
"#;
        let path =
            std::env::temp_dir().join(format!("bhelper-compat-future-{}.toml", std::process::id()));
        std::fs::write(&path, doc).unwrap();
        let cfg: Config =
            confy::load_path(&path).expect("partial/future bhelper config must parse via confy");
        let _ = std::fs::remove_file(&path);

        assert_eq!(cfg.device.cached_pid, Some(0x02c5));
        assert_eq!(cfg.device.model, None);
        assert_eq!(cfg.settings.default_profile, None);
    }
}
