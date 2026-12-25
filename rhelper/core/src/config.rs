#[cfg(not(windows))]
use directories::ProjectDirs;
use librazer::types::{LogoMode, PerfMode};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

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

    /// Creates the default config directory and applies restricted permissions
    /// (`SYSTEM` + `Administrators` only on Windows, `0700` on Unix).
    pub fn ensure_restricted_dir() -> std::io::Result<()> {
        if let Some(path) = Self::default_path() {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
                restrict_path_permissions(parent)?;
            }
        }
        Ok(())
    }

    /// Saves config to `path`, creating parent directories and restricting permissions so
    /// other services and unprivileged users cannot read or modify it.
    pub fn save_to(&self, path: &PathBuf) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            if let Err(e) = restrict_path_permissions(parent) {
                log::warn!(
                    "Could not restrict permissions on config dir {}: {}",
                    parent.display(),
                    e
                );
            }
        }
        let body = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(path, body)?;
        if let Err(e) = restrict_path_permissions(path) {
            log::warn!(
                "Could not restrict permissions on config file {}: {}",
                path.display(),
                e
            );
        }
        Ok(())
    }

    /// Saves config to the default OS path.
    pub fn save(&self) -> std::io::Result<()> {
        if let Some(path) = Self::default_path() {
            self.save_to(&path)?;
        }
        Ok(())
    }
}

/// Protected Windows SDDL: disables ACL inheritance from `%ProgramData%` and grants
/// Full Access exclusively to `SYSTEM` (`SY`) and `Administrators` (`BA`), blocking
/// standard users, `LocalService`, `NetworkService`, and other virtual service accounts.
#[cfg(windows)]
const RESTRICTED_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

/// Restricts filesystem permissions on `path` so unprivileged users and other services
/// cannot read or modify the daemon configuration.
#[cfg(windows)]
pub fn restrict_path_permissions(path: &Path) -> std::io::Result<()> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use windows_sys::Win32::Foundation::{LocalFree, ERROR_SUCCESS};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW,
        SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        GetSecurityDescriptorDacl, ACL, DACL_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    };

    let sddl_wide: Vec<u16> = OsStr::new(RESTRICTED_SDDL)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut path_wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_wide.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            ptr::null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }

        let mut dacl_present: i32 = 0;
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut dacl_defaulted: i32 = 0;
        let ok = GetSecurityDescriptorDacl(sd, &mut dacl_present, &mut dacl, &mut dacl_defaulted);
        if ok == 0 || dacl_present == 0 || dacl.is_null() {
            let err = std::io::Error::last_os_error();
            LocalFree(sd);
            return Err(err);
        }

        let status = SetNamedSecurityInfoW(
            path_wide.as_mut_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            dacl,
            ptr::null_mut(),
        );
        LocalFree(sd);

        if status != ERROR_SUCCESS {
            return Err(std::io::Error::from_raw_os_error(status as i32));
        }
    }
    Ok(())
}

/// Restricts filesystem permissions on Unix (`0700` for directories, `0600` for files).
#[cfg(unix)]
pub fn restrict_path_permissions(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = if path.is_dir() { 0o700 } else { 0o600 };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(any(windows, unix)))]
pub fn restrict_path_permissions(_path: &Path) -> std::io::Result<()> {
    Ok(())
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

    #[cfg(windows)]
    #[test]
    fn test_restricted_sddl_parses_to_valid_dacl() {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use std::ptr;
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        use windows_sys::Win32::Security::{
            GetSecurityDescriptorDacl, ACL, PSECURITY_DESCRIPTOR,
        };

        let sddl_wide: Vec<u16> = OsStr::new(RESTRICTED_SDDL)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
            assert_ne!(
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl_wide.as_ptr(),
                    SDDL_REVISION_1,
                    &mut sd,
                    ptr::null_mut(),
                ),
                0
            );
            let mut present = 0;
            let mut dacl: *mut ACL = ptr::null_mut();
            let mut defaulted = 0;
            assert_ne!(
                GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted),
                0
            );
            assert_ne!(present, 0);
            assert!(!dacl.is_null());
            LocalFree(sd);
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_save_to_restricts_unix_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rhelper-perm-test-{}", std::process::id()));
        let file = dir.join("daemon.toml");
        DaemonConfig::default().save_to(&file).unwrap();
        let dir_mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        let file_mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);
        let _ = fs::remove_dir_all(&dir);
    }
}
