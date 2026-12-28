use bladehelper_core::{CachedHardwareProfile, HardwareCache};
use librazer::types::{KeyboardEffectKind, MatrixProtocol};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_cache_path(name: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir()
        .join(format!("bladehelper_hw_cache_test_{}_{}", name, nanos))
        .join("hardware_cache.toml")
}

#[test]
fn hardware_cache_roundtrip_save_and_load() {
    let path = temp_cache_path("roundtrip");
    let mut cache = HardwareCache::default();
    cache.upsert(
        "RZ09-0530".to_string(),
        CachedHardwareProfile {
            pid: 0x02c5,
            firmware: Some("1.4.0.0".to_string()),
            fn_key_row: Some(true),
            kbd_rgb: Some(true),
            matrix_protocol: Some(MatrixProtocol::Standard),
            keyboard_effects: Some(vec![
                KeyboardEffectKind::Static,
                KeyboardEffectKind::Breathing,
                KeyboardEffectKind::Spectrum,
            ]),
        },
    );
    cache.upsert(
        "RZ09-0427".to_string(),
        CachedHardwareProfile {
            pid: 0x028c,
            firmware: Some("1.1.0.0".to_string()),
            fn_key_row: Some(false),
            kbd_rgb: None,
            matrix_protocol: None,
            keyboard_effects: None,
        },
    );

    cache.save_to(&path).expect("save_to should succeed");
    let loaded = HardwareCache::load_from(&path);
    assert_eq!(loaded, cache);

    // Omitted None fields should not be serialized
    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.contains("[models.RZ09-0530]"));
    assert!(raw.contains("fn_key_row = true"));
    assert!(raw.contains("kbd_rgb = true"));
    assert!(!raw.contains("kbd_rgb = false"));

    let _ = fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn hardware_cache_get_valid_checks_pid_and_firmware() {
    let mut cache = HardwareCache::default();
    cache.upsert(
        "RZ09-0530".to_string(),
        CachedHardwareProfile {
            pid: 0x02c5,
            firmware: Some("1.4.0.0".to_string()),
            fn_key_row: Some(true),
            kbd_rgb: Some(false),
            matrix_protocol: None,
            keyboard_effects: None,
        },
    );

    // Exact match -> hit
    let hit = cache
        .get_valid("RZ09-0530", 0x02c5, Some("1.4.0.0"))
        .expect("exact match should hit");
    assert_eq!(hit.fn_key_row, Some(true));
    assert_eq!(hit.kbd_rgb, Some(false));

    // Different firmware -> invalidated
    assert!(cache
        .get_valid("RZ09-0530", 0x02c5, Some("1.5.0.0"))
        .is_none());
    assert!(cache.get_valid("RZ09-0530", 0x02c5, None).is_none());

    // Different PID -> invalidated
    assert!(cache
        .get_valid("RZ09-0530", 0x02c6, Some("1.4.0.0"))
        .is_none());

    // Unknown model -> miss
    assert!(cache
        .get_valid("RZ09-9999", 0x02c5, Some("1.4.0.0"))
        .is_none());
}

#[test]
fn hardware_cache_missing_or_corrupt_file_returns_empty() {
    let path = temp_cache_path("corrupt");
    // Missing file -> empty default
    assert_eq!(HardwareCache::load_from(&path), HardwareCache::default());

    // Corrupt TOML -> empty default
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "not valid toml = [[[").unwrap();
    assert_eq!(HardwareCache::load_from(&path), HardwareCache::default());

    let _ = fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn hardware_cache_default_path_next_to_daemon_toml() {
    let cache_path = HardwareCache::default_path().expect("default_path should resolve");
    let daemon_path =
        bladehelper_core::DaemonConfig::default_path().expect("daemon default_path should resolve");
    assert_eq!(cache_path.parent(), daemon_path.parent());
    assert_eq!(
        cache_path.file_name().and_then(|n| n.to_str()),
        Some("hardware_cache.toml")
    );
}
