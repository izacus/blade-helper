#[cfg(not(windows))]
use directories::ProjectDirs;
use librazer::types::{KeyboardEffect, LogoMode, PerfMode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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
    /// Automatically switch the internal display to its lowest refresh rate (e.g. 60Hz)
    /// on battery and restore its highest refresh rate (e.g. 120Hz) on AC power when
    /// Windows Dynamic Refresh Rate (DRR / VRR) is unavailable.
    #[serde(default)]
    pub switch_refresh_rate_on_battery: bool,
    /// Optional hex RGB color for keyboard backlight when plugged in (e.g. `"#44d62c"`).
    /// When omitted (`None`), keyboard color is left untouched on AC power.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ac_keyboard_color: Option<String>,
    /// Optional hex RGB color for keyboard backlight when on battery (e.g. `"#ff8800"`).
    /// When omitted (`None`), keyboard color is left untouched on battery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_keyboard_color: Option<String>,
    /// Optional keyboard backlight brightness (`0..=255`) when plugged in.
    /// When omitted (`None`), keyboard brightness is left untouched on AC power.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ac_keyboard_brightness: Option<u8>,
    /// Optional keyboard backlight brightness (`0..=255`) when on battery.
    /// When omitted (`None`), keyboard brightness is left untouched on battery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_keyboard_brightness: Option<u8>,
    /// User-selected hardware keyboard lighting effect (persisted by UI / IPC).
    /// When omitted (`None`), keyboard RGB is left untouched so Windows Dynamic Lighting can control it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyboard_effect: Option<KeyboardEffect>,
    /// Optional keyboard lighting effect override when plugged in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ac_keyboard_effect: Option<KeyboardEffect>,
    /// Optional keyboard lighting effect override when on battery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_keyboard_effect: Option<KeyboardEffect>,
    /// Optional per-performance-mode keyboard lighting effect overrides.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mode_keyboard_effects: BTreeMap<PerfMode, KeyboardEffect>,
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
            switch_refresh_rate_on_battery: false,
            ac_keyboard_color: None,
            battery_keyboard_color: None,
            ac_keyboard_brightness: None,
            battery_keyboard_brightness: None,
            keyboard_effect: None,
            ac_keyboard_effect: None,
            battery_keyboard_effect: None,
            mode_keyboard_effects: BTreeMap::new(),
        }
    }
}

impl DaemonConfig {
    /// Returns the default OS-specific machine-wide config directory.
    ///
    /// On Windows, resolves `FOLDERID_ProgramData` via `SHGetKnownFolderPath` (never trusting
    /// mutable environment variables) so files are stored under `C:\ProgramData\bladehelper`.
    #[cfg(windows)]
    pub(crate) fn default_dir() -> Option<PathBuf> {
        let base = known_program_data_dir().unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        Some(base.join("bladehelper"))
    }

    /// Returns the default OS-specific config directory.
    #[cfg(not(windows))]
    pub(crate) fn default_dir() -> Option<PathBuf> {
        ProjectDirs::from("com", "razer-laptop-tools", "bladehelper")
            .map(|dirs| dirs.config_dir().to_path_buf())
    }

    /// Returns the default OS-specific machine-wide config file path.
    ///
    /// On Windows, resolves `FOLDERID_ProgramData` via `SHGetKnownFolderPath` (never trusting
    /// mutable environment variables) so settings are stored at `C:\ProgramData\bladehelper\daemon.toml`.
    pub fn default_path() -> Option<PathBuf> {
        Self::default_dir().map(|dir| dir.join("daemon.toml"))
    }

    /// Loads config from `path`, returning defaults if the file doesn't exist or is a reparse point.
    pub fn load_from(path: &PathBuf) -> Self {
        if let Some(parent) = path.parent() {
            if parent.exists() && reject_reparse_point(parent).is_err() {
                log::warn!(
                    "Refusing to load config from reparse-point directory {}",
                    parent.display()
                );
                return Self::default();
            }
        }
        if path.exists() && reject_reparse_point(path).is_err() {
            log::warn!(
                "Refusing to load config from reparse-point file {}",
                path.display()
            );
            return Self::default();
        }
        match fs::read_to_string(path) {
            Ok(contents) => match toml::from_str(&contents) {
                Ok(cfg) => cfg,
                Err(e) => {
                    log::warn!(
                        "Failed to parse daemon config {} (falling back to defaults): {}",
                        path.display(),
                        e
                    );
                    Self::default()
                }
            },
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

    /// Saves config to `path`, creating parent directories, rejecting reparse points/symlinks,
    /// and restricting permissions so other services and unprivileged users cannot read or modify it.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        save_toml_restricted(self, path)
    }

    /// Saves config to the default OS path.
    pub fn save(&self) -> std::io::Result<()> {
        if let Some(path) = Self::default_path() {
            self.save_to(&path)?;
        }
        Ok(())
    }
}

/// Atomically serializes `value` as TOML to `path`, rejecting NTFS reparse points/symlinks
/// and applying restricted `SYSTEM` + `Administrators` (Windows) / `0600` (Unix) permissions.
pub(crate) fn save_toml_restricted<T: Serialize>(value: &T, path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        reject_reparse_point(parent)?;
        // Fail closed when elevated: never write into a directory we couldn't lock down
        restrict_path_permissions(parent)?;
    }
    if path.exists() {
        reject_reparse_point(path)?;
    }
    let body = toml::to_string_pretty(value)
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

/// Resolves the canonical Windows `ProgramData` directory via `SHGetKnownFolderPath`.
#[cfg(windows)]
fn known_program_data_dir() -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::ptr;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramData, SHGetKnownFolderPath};

    unsafe {
        let mut raw: *mut u16 = ptr::null_mut();
        let hr = SHGetKnownFolderPath(&FOLDERID_ProgramData, 0, ptr::null_mut(), &mut raw);
        if hr != 0 || raw.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *raw.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(raw, len);
        let path = PathBuf::from(OsString::from_wide(slice));
        CoTaskMemFree(raw.cast());
        Some(path)
    }
}

/// Rejects NTFS symlinks / directory junctions / reparse points to prevent `LocalSystem`
/// arbitrary file or DACL overwrite attacks.
#[cfg(windows)]
pub(crate) fn reject_reparse_point(path: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileAttributesW, FILE_ATTRIBUTE_REPARSE_POINT, INVALID_FILE_ATTRIBUTES,
    };

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
    if attrs == INVALID_FILE_ATTRIBUTES {
        return Err(std::io::Error::last_os_error());
    }
    if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("Refusing to operate on reparse point: {}", path.display()),
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn reject_reparse_point(path: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("Refusing to operate on symlink: {}", path.display()),
        ));
    }
    Ok(())
}

/// Protected Windows SDDL: sets Owner/Group to `SYSTEM`, disables ACL inheritance from
/// `%ProgramData%`, and grants Full Access exclusively to `SYSTEM` (`SY`) and `Administrators`
/// (`BA`), blocking standard users, `LocalService`, `NetworkService`, and other services.
#[cfg(windows)]
pub const RESTRICTED_SDDL: &str = "O:SYG:SYD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

/// Returns `true` if the current Windows process is running elevated (Administrator or `SYSTEM`).
#[cfg(windows)]
fn is_process_elevated() -> bool {
    use std::ptr;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token: HANDLE = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

/// Restricts filesystem permissions on `path` so unprivileged users and other services
/// cannot read or modify the daemon configuration.
///
/// Only applies the `SYSTEM` + `Administrators`-only DACL when the current process is
/// running elevated (e.g., as a `LocalSystem` Windows Service or elevated admin), so a
/// non-elevated foreground process does not lock itself out of its own config directory.
#[cfg(windows)]
pub fn restrict_path_permissions(path: &Path) -> std::io::Result<()> {
    if !is_process_elevated() {
        log::debug!(
            "Skipping SYSTEM/Administrators-only ACL on {} (process is not elevated)",
            path.display()
        );
        return Ok(());
    }
    reject_reparse_point(path)?;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use windows_sys::Win32::Foundation::{LocalFree, ERROR_SUCCESS};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW,
        SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, ACL, DACL_SECURITY_INFORMATION,
        OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        PSID,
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

        let mut owner: PSID = ptr::null_mut();
        let mut owner_defaulted: i32 = 0;
        let _ = GetSecurityDescriptorOwner(sd, &mut owner, &mut owner_defaulted);

        // Apply both Owner=SYSTEM and protected DACL (prevents pre-creator WRITE_DAC bypass).
        // If running as an elevated admin without SeRestorePrivilege, fall back to setting DACL only.
        let mut status = if !owner.is_null() {
            SetNamedSecurityInfoW(
                path_wide.as_mut_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION
                    | DACL_SECURITY_INFORMATION
                    | PROTECTED_DACL_SECURITY_INFORMATION,
                owner,
                ptr::null_mut(),
                dacl,
                ptr::null_mut(),
            )
        } else {
            1
        };
        if status != ERROR_SUCCESS {
            status = SetNamedSecurityInfoW(
                path_wide.as_mut_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                dacl,
                ptr::null_mut(),
            );
        }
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
