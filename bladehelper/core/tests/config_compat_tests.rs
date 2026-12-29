//! Backwards-compatibility & upgrade safety tests for persisted BladeHelper settings.
//!
//! These tests freeze the on-disk TOML schema, enum wire names, default path, and MSI
//! installer upgrade invariants across releases. If any test here fails, a change is about
//! to silently reset, orphan, or break existing users' settings during an upgrade.
//!
//! When adding a new release schema:
//! 1. Never edit existing `v*` golden fixtures — append a new fixture for the new release.
//! 2. Every new field on `DaemonConfig` MUST carry `#[serde(default ...)]`.
//! 3. Never rename or remove an existing serialized field or enum variant without a
//!    `#[serde(alias = "...")]` migration path.

use bladehelper_core::DaemonConfig;
use librazer::types::{KeyboardEffect, LogoMode, PerfMode, Rgb};
use std::path::Path;

/// Frozen config written by pre-lid-logo versions (v0.9.x, original 4 fields only).
const V0_9_MINIMAL_TOML: &str = r#"
auto_switch_power_profile = false
ac_perf_mode = "Performance"
battery_perf_mode = "Silent"
poll_interval_ms = 3000
"#;

/// Frozen config written by BladeHelper v1.0.0 / v1.0.1 with all fields populated.
const V1_0_0_FULL_TOML: &str = r#"
auto_switch_power_profile = true
ac_perf_mode = "Custom"
battery_perf_mode = "BatteryBalanced"
poll_interval_ms = 2000
disable_lid_logo_on_battery = true
saved_lid_logo_mode = "Static"
"#;

/// Frozen config written by BladeHelper v1.0.x where `saved_lid_logo_mode` is omitted (`None`).
const V1_0_0_NO_SAVED_LOGO_TOML: &str = r#"
auto_switch_power_profile = true
ac_perf_mode = "Balanced"
battery_perf_mode = "BatterySaver"
poll_interval_ms = 2000
disable_lid_logo_on_battery = false
"#;

#[test]
fn compat_v0_9_minimal_config_loads_and_defaults_new_fields() {
    let cfg: DaemonConfig =
        toml::from_str(V0_9_MINIMAL_TOML).expect("v0.9.x daemon.toml must remain parseable");

    assert!(!cfg.auto_switch_power_profile);
    assert_eq!(cfg.ac_perf_mode, PerfMode::Performance);
    assert_eq!(cfg.battery_perf_mode, PerfMode::Silent);
    assert_eq!(cfg.poll_interval_ms, 3000);
    // Fields added in later versions must fall back to safe defaults
    assert!(!cfg.disable_lid_logo_on_battery);
    assert_eq!(cfg.saved_lid_logo_mode, None);
    assert!(!cfg.switch_refresh_rate_on_battery);
}

#[test]
fn compat_v1_0_0_full_config_loads_exact_values() {
    let cfg: DaemonConfig =
        toml::from_str(V1_0_0_FULL_TOML).expect("v1.0.0 daemon.toml must remain parseable");

    assert!(cfg.auto_switch_power_profile);
    assert_eq!(cfg.ac_perf_mode, PerfMode::Custom);
    assert_eq!(cfg.battery_perf_mode, PerfMode::BatteryBalanced);
    assert_eq!(cfg.poll_interval_ms, 2000);
    assert!(cfg.disable_lid_logo_on_battery);
    assert_eq!(cfg.saved_lid_logo_mode, Some(LogoMode::Static));
    assert!(!cfg.switch_refresh_rate_on_battery);
    assert_eq!(cfg.ac_keyboard_color, None);
    assert_eq!(cfg.battery_keyboard_color, None);
    assert_eq!(cfg.ac_keyboard_brightness, None);
    assert_eq!(cfg.battery_keyboard_brightness, None);
}

#[test]
fn compat_keyboard_color_and_brightness_fields_optional_and_parseable() {
    let linux_toml = r##"
auto_switch_power_profile = true
ac_perf_mode = "Performance"
battery_perf_mode = "BatterySaver"
ac_keyboard_color = "#44d62c"
battery_keyboard_color = "ff8800"
ac_keyboard_brightness = 255
battery_keyboard_brightness = 40
"##;
    let cfg: DaemonConfig =
        toml::from_str(linux_toml).expect("keyboard color/brightness TOML must parse");
    assert_eq!(cfg.ac_keyboard_color.as_deref(), Some("#44d62c"));
    assert_eq!(cfg.battery_keyboard_color.as_deref(), Some("ff8800"));
    assert_eq!(cfg.ac_keyboard_brightness, Some(255));
    assert_eq!(cfg.battery_keyboard_brightness, Some(40));

    // Default Windows config must omit unset optional keyboard keys when serialized
    let default_toml = toml::to_string_pretty(&DaemonConfig::default()).unwrap();
    assert!(!default_toml.contains("ac_keyboard_color"));
    assert!(!default_toml.contains("battery_keyboard_color"));
    assert!(!default_toml.contains("ac_keyboard_brightness"));
    assert!(!default_toml.contains("battery_keyboard_brightness"));
    assert!(!default_toml.contains("keyboard_effect"));
    assert!(!default_toml.contains("mode_keyboard_effects"));
}

#[test]
fn compat_keyboard_effect_fields_parse_and_roundtrip() {
    let effect_toml = r#"
auto_switch_power_profile = true
ac_perf_mode = "Balanced"
battery_perf_mode = "BatterySaver"

[keyboard_effect]
effect = "breathing"
color = { r = 68, g = 214, b = 44 }

[ac_keyboard_effect]
effect = "spectrum"

[mode_keyboard_effects.Performance]
effect = "static"
color = { r = 255, g = 0, b = 0 }
"#;
    let cfg: DaemonConfig =
        toml::from_str(effect_toml).expect("keyboard_effect TOML must parse cleanly");
    assert_eq!(
        cfg.keyboard_effect,
        Some(KeyboardEffect::Breathing {
            color: Rgb::new(68, 214, 44),
            color2: None,
        })
    );
    assert_eq!(cfg.ac_keyboard_effect, Some(KeyboardEffect::Spectrum));
    assert_eq!(cfg.battery_keyboard_effect, None);
    assert_eq!(
        cfg.mode_keyboard_effects.get(&PerfMode::Performance),
        Some(&KeyboardEffect::Static {
            color: Rgb::new(255, 0, 0)
        })
    );

    let reserialized = toml::to_string_pretty(&cfg).unwrap();
    let reparsed: DaemonConfig = toml::from_str(&reserialized).unwrap();
    assert_eq!(reparsed, cfg);
}

#[test]
fn compat_switch_refresh_rate_on_battery_parses_and_roundtrips() {
    let toml_doc = r#"
auto_switch_power_profile = true
ac_perf_mode = "Balanced"
battery_perf_mode = "BatterySaver"
switch_refresh_rate_on_battery = true
"#;
    let cfg: DaemonConfig =
        toml::from_str(toml_doc).expect("switch_refresh_rate_on_battery TOML must parse cleanly");
    assert!(cfg.switch_refresh_rate_on_battery);

    let reserialized = toml::to_string_pretty(&cfg).unwrap();
    let reparsed: DaemonConfig = toml::from_str(&reserialized).unwrap();
    assert_eq!(reparsed, cfg);
}

#[test]
fn compat_v1_0_0_omitted_optional_fields_load_cleanly() {
    let cfg: DaemonConfig = toml::from_str(V1_0_0_NO_SAVED_LOGO_TOML)
        .expect("v1.0.0 daemon.toml without saved_lid_logo_mode must remain parseable");

    assert_eq!(cfg, DaemonConfig::default());
}

#[test]
fn compat_partial_user_edited_config_preserves_specified_fields() {
    let partial = r#"
ac_perf_mode = "Performance"
disable_lid_logo_on_battery = true
"#;
    let cfg: DaemonConfig =
        toml::from_str(partial).expect("partial daemon.toml must fall back to defaults");

    assert_eq!(cfg.ac_perf_mode, PerfMode::Performance);
    assert!(cfg.disable_lid_logo_on_battery);
    // Unspecified fields keep their defaults
    assert!(cfg.auto_switch_power_profile);
    assert_eq!(cfg.battery_perf_mode, PerfMode::BatterySaver);
    assert_eq!(cfg.poll_interval_ms, 2000);
    assert_eq!(cfg.saved_lid_logo_mode, None);
}

#[test]
fn compat_unknown_future_fields_are_ignored_not_rejected() {
    // Simulates a user downgrading from a newer version or carrying deprecated keys.
    // DaemonConfig must NOT use `#[serde(deny_unknown_fields)]`, otherwise upgrading/downgrading
    // would fail deserialization and silently wipe all user settings back to defaults.
    let future_toml = r#"
auto_switch_power_profile = false
ac_perf_mode = "Performance"
battery_perf_mode = "BatterySaver"
poll_interval_ms = 2500
disable_lid_logo_on_battery = true
saved_lid_logo_mode = "Breathing"
future_v2_feature_flag = true
removed_legacy_option = "deprecated"

[future_v2_section]
nested_value = 42
"#;
    let cfg: DaemonConfig = toml::from_str(future_toml)
        .expect("unknown/future keys must be ignored without losing known settings");

    assert!(!cfg.auto_switch_power_profile);
    assert_eq!(cfg.ac_perf_mode, PerfMode::Performance);
    assert_eq!(cfg.battery_perf_mode, PerfMode::BatterySaver);
    assert_eq!(cfg.poll_interval_ms, 2500);
    assert!(cfg.disable_lid_logo_on_battery);
    assert_eq!(cfg.saved_lid_logo_mode, Some(LogoMode::Breathing));
}

#[test]
fn compat_all_perf_mode_wire_names_are_frozen() {
    let cases = [
        ("Balanced", PerfMode::Balanced),
        ("Performance", PerfMode::Performance),
        ("BatterySaver", PerfMode::BatterySaver),
        ("Custom", PerfMode::Custom),
        ("Silent", PerfMode::Silent),
        ("BatteryBalanced", PerfMode::BatteryBalanced),
    ];

    for (wire_name, expected) in cases {
        let doc = format!("ac_perf_mode = \"{wire_name}\"\nbattery_perf_mode = \"{wire_name}\"\n");
        let parsed: DaemonConfig = toml::from_str(&doc)
            .unwrap_or_else(|e| panic!("PerfMode::{wire_name} failed to deserialize: {e}"));
        assert_eq!(parsed.ac_perf_mode, expected);
        assert_eq!(parsed.battery_perf_mode, expected);

        // Also assert serialization emits the exact same wire name so older/newer versions agree.
        let serialized = toml::to_string_pretty(&parsed).unwrap();
        assert!(
            serialized.contains(&format!("ac_perf_mode = \"{wire_name}\"")),
            "PerfMode::{expected:?} serialized as:\n{serialized}"
        );
    }
}

#[test]
fn compat_all_logo_mode_wire_names_are_frozen() {
    let cases = [
        ("Off", LogoMode::Off),
        ("Breathing", LogoMode::Breathing),
        ("Static", LogoMode::Static),
    ];

    for (wire_name, expected) in cases {
        let doc = format!("saved_lid_logo_mode = \"{wire_name}\"\n");
        let parsed: DaemonConfig = toml::from_str(&doc)
            .unwrap_or_else(|e| panic!("LogoMode::{wire_name} failed to deserialize: {e}"));
        assert_eq!(parsed.saved_lid_logo_mode, Some(expected));

        let serialized = toml::to_string_pretty(&parsed).unwrap();
        assert!(
            serialized.contains(&format!("saved_lid_logo_mode = \"{wire_name}\"")),
            "LogoMode::{expected:?} serialized as:\n{serialized}"
        );
    }
}

#[test]
fn compat_upgrade_load_then_resave_preserves_legacy_settings_on_disk() {
    let dir =
        std::env::temp_dir().join(format!("bladehelper-compat-upgrade-{}", std::process::id()));
    let file = dir.join("daemon.toml");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&file, V0_9_MINIMAL_TOML).unwrap();

    // 1. New version loads old file from disk
    let loaded = DaemonConfig::load_from(&file);
    assert!(!loaded.auto_switch_power_profile);
    assert_eq!(loaded.ac_perf_mode, PerfMode::Performance);
    assert_eq!(loaded.battery_perf_mode, PerfMode::Silent);
    assert_eq!(loaded.poll_interval_ms, 3000);

    // 2. New version writes updated config back to disk
    loaded.save_to(&file).unwrap();

    // 3. Reloading after migration preserves every original user setting
    let reloaded = DaemonConfig::load_from(&file);
    assert_eq!(reloaded, loaded);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn compat_corrupt_or_missing_config_falls_back_to_defaults_safely() {
    let dir =
        std::env::temp_dir().join(format!("bladehelper-compat-corrupt-{}", std::process::id()));
    let missing = dir.join("does-not-exist.toml");
    assert_eq!(DaemonConfig::load_from(&missing), DaemonConfig::default());

    let corrupt = dir.join("corrupt.toml");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&corrupt, "ac_perf_mode = [not valid toml").unwrap();
    assert_eq!(DaemonConfig::load_from(&corrupt), DaemonConfig::default());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn compat_default_config_filename_is_stable() {
    let path = DaemonConfig::default_path().expect("default_path must resolve");
    assert_eq!(
        path.file_name().and_then(|s| s.to_str()),
        Some("daemon.toml"),
        "Renaming daemon.toml would orphan existing users' settings on upgrade"
    );
    #[cfg(windows)]
    assert_eq!(
        path.parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str()),
        Some("bladehelper"),
        "Renaming %ProgramData%\\bladehelper would orphan existing users' settings on upgrade"
    );
}

#[test]
fn compat_msi_installer_preserves_upgrade_code_and_user_data_dir() {
    let wxs_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../win/installer/bladehelper.wxs");
    let wxs = std::fs::read_to_string(&wxs_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", wxs_path.display()));

    // Changing UpgradeCode breaks MSI major upgrades (results in duplicate installs).
    assert!(
        wxs.contains(r#"UpgradeCode="D9F4A7C2-8B1E-4E3A-9C6F-2A5D8E1B4F70""#),
        "MSI UpgradeCode must never change across releases"
    );

    // Same-version and higher-version major upgrades must remain enabled.
    assert!(
        wxs.contains(r#"AllowSameVersionUpgrades="yes""#),
        "MSI MajorUpgrade must keep AllowSameVersionUpgrades=\"yes\""
    );

    // Data directory must stay `%ProgramData%\bladehelper` and must not delete user settings.
    assert!(
        wxs.contains(r#"<Directory Id="BladeHelperDataFolder" Name="bladehelper">"#),
        "MSI data directory name must match DaemonConfig::default_path()"
    );
    assert!(
        !wxs.contains("daemon.toml"),
        "MSI must not own or remove daemon.toml so user settings survive upgrades/reinstalls"
    );

    // Tray app must be closed cleanly on upgrade to avoid locked-file reboot prompts.
    assert!(
        wxs.contains(r#"Target="bladehelper.exe""#),
        "MSI CloseApplication must target bladehelper.exe"
    );
}
