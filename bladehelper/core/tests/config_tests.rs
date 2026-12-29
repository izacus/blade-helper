use bladehelper_core::DaemonConfig;
use librazer::types::{KeyboardEffect, LogoMode, PerfMode, Rgb};
use std::collections::BTreeMap;

#[test]
fn test_daemon_config_toml_roundtrip() {
    let cfg = DaemonConfig {
        auto_switch_power_profile: true,
        ac_perf_mode: PerfMode::Performance,
        battery_perf_mode: PerfMode::BatteryBalanced,
        poll_interval_ms: 1500,
        disable_lid_logo_on_battery: true,
        saved_lid_logo_mode: Some(LogoMode::Breathing),
        switch_refresh_rate_on_battery: true,
        ac_keyboard_color: Some("#44d62c".to_string()),
        battery_keyboard_color: Some("#ff8800".to_string()),
        ac_keyboard_brightness: Some(200),
        battery_keyboard_brightness: Some(64),
        keyboard_effect: Some(KeyboardEffect::Static {
            color: Rgb::RAZER_GREEN,
        }),
        ac_keyboard_effect: Some(KeyboardEffect::Spectrum),
        battery_keyboard_effect: None,
        mode_keyboard_effects: BTreeMap::new(),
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
    assert!(!parsed.switch_refresh_rate_on_battery);
}

#[test]
fn test_save_to_and_load_from_disk_roundtrip() {
    let dir = std::env::temp_dir().join(format!("bladehelper-save-test-{}", std::process::id()));
    let file = dir.join("daemon.toml");
    let cfg = DaemonConfig {
        disable_lid_logo_on_battery: true,
        saved_lid_logo_mode: Some(LogoMode::Static),
        ..DaemonConfig::default()
    };

    // Save twice to ensure directory/file permissions don't lock out subsequent writes
    cfg.save_to(&file).unwrap();
    cfg.save_to(&file).unwrap();

    let loaded = DaemonConfig::load_from(&file);
    assert_eq!(loaded, cfg);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(windows)]
#[test]
fn test_default_path_uses_program_data() {
    let path = DaemonConfig::default_path().expect("ProgramData path should resolve");
    assert_eq!(path.file_name().unwrap(), "daemon.toml");
    assert_eq!(path.parent().unwrap().file_name().unwrap(), "bladehelper");
}

#[cfg(windows)]
#[test]
fn test_restricted_sddl_parses_to_valid_dacl() {
    use bladehelper_core::config::RESTRICTED_SDDL;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{GetSecurityDescriptorDacl, ACL, PSECURITY_DESCRIPTOR};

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
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("bladehelper-perm-test-{}", std::process::id()));
    let file = dir.join("daemon.toml");
    DaemonConfig::default().save_to(&file).unwrap();
    let dir_mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
    let file_mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    assert_eq!(dir_mode, 0o700);
    assert_eq!(file_mode, 0o600);
    let _ = fs::remove_dir_all(&dir);
}
