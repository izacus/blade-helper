use librazer::feature;
use librazer::types::PerfMode;
use rhelper_core::DeviceSnapshot;

/// Visibility flags for every UI section and individual control, derived strictly from
/// the connected device's capabilities so no empty or unsupported section is ever rendered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiCapabilities {
    pub has_plugged_in_section: bool,
    pub has_silent_mode: bool,
    pub has_balanced_mode: bool,
    pub has_performance_mode: bool,
    pub has_custom_mode: bool,
    pub has_battery_section: bool,
    pub has_battery_saver_mode: bool,
    pub has_battery_balanced_mode: bool,
    pub has_fan_section: bool,
    pub has_battery_care_section: bool,
    pub has_keyboard_section: bool,
    pub has_kbd_backlight: bool,
    pub has_fn_key_row: bool,
    pub has_lighting_section: bool,
}

impl UiCapabilities {
    /// Computes UI visibility flags from a [`DeviceSnapshot`].
    pub fn from_snapshot(snap: &DeviceSnapshot) -> Self {
        let has_feature = |f: &str| snap.features.iter().any(|feat| feat == f);
        let has_mode = |m: PerfMode| snap.supported_perf_modes.contains(&m);

        let has_perf = has_feature(feature::PERF);
        let has_silent_mode = has_perf && has_mode(PerfMode::Silent);
        let has_balanced_mode = has_perf && has_mode(PerfMode::Balanced);
        let has_performance_mode = has_perf && has_mode(PerfMode::Performance);
        let has_custom_mode = has_perf && has_mode(PerfMode::Custom);
        let has_plugged_in_section =
            has_silent_mode || has_balanced_mode || has_performance_mode || has_custom_mode;

        let has_battery_saver_mode = has_perf && has_mode(PerfMode::BatterySaver);
        let has_battery_balanced_mode = has_perf && has_mode(PerfMode::BatteryBalanced);
        let has_battery_section = has_battery_saver_mode || has_battery_balanced_mode;

        let has_fan_section = has_feature(feature::FAN);
        let has_battery_care_section = has_feature(feature::BATTERYCARE);

        let has_kbd_backlight = has_feature(feature::KBDBACKLIGHT);
        let has_fn_key_row = has_feature(feature::FNKEYROW);
        let has_keyboard_section = has_kbd_backlight || has_fn_key_row;

        let has_lighting_section = has_feature(feature::LIDLOGO);

        Self {
            has_plugged_in_section,
            has_silent_mode,
            has_balanced_mode,
            has_performance_mode,
            has_custom_mode,
            has_battery_section,
            has_battery_saver_mode,
            has_battery_balanced_mode,
            has_fan_section,
            has_battery_care_section,
            has_keyboard_section,
            has_kbd_backlight,
            has_fn_key_row,
            has_lighting_section,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use librazer::descriptor::{Descriptor, SUPPORTED};
    use rhelper_core::DaemonConfig;

    fn snapshot_from_descriptor(desc: &Descriptor) -> DeviceSnapshot {
        DeviceSnapshot {
            device_name: desc.name.to_string(),
            model: desc.model_number_prefix.to_string(),
            pid: desc.pid,
            firmware: None,
            features: desc.features.iter().map(|s| s.to_string()).collect(),
            supported_perf_modes: desc.perf_modes.to_vec(),
            exit_perf_mode_ac: desc.exit_perf_mode_ac,
            exit_perf_mode_battery: desc.exit_perf_mode_battery,
            fan_rpm_range: desc.fan_rpm_range,
            perf_mode: None,
            fan_mode: None,
            fan_rpm_target: None,
            fan_rpm_actual: None,
            max_fan_speed: None,
            cpu_boost: None,
            gpu_boost: None,
            keyboard_brightness: None,
            fn_key_mode: None,
            logo_mode: None,
            battery_care: None,
            one_time_charge: None,
            power_source: None,
            config: DaemonConfig::default(),
        }
    }

    #[test]
    fn test_blade14_2025_shows_all_sections_and_modes() {
        let desc = SUPPORTED
            .iter()
            .find(|d| d.model_number_prefix == "RZ09-0530")
            .unwrap();
        let caps = UiCapabilities::from_snapshot(&snapshot_from_descriptor(desc));

        assert!(caps.has_plugged_in_section);
        assert!(caps.has_silent_mode);
        assert!(caps.has_balanced_mode);
        assert!(caps.has_performance_mode);
        assert!(caps.has_custom_mode);
        assert!(caps.has_battery_section);
        assert!(caps.has_battery_saver_mode);
        assert!(caps.has_battery_balanced_mode);
        assert!(caps.has_fan_section);
        assert!(caps.has_battery_care_section);
        assert!(caps.has_keyboard_section);
        assert!(caps.has_kbd_backlight);
        assert!(caps.has_fn_key_row);
        assert!(caps.has_lighting_section);
    }

    #[test]
    fn test_blade14_2023_hides_unsupported_sections_and_modes() {
        let desc = SUPPORTED
            .iter()
            .find(|d| d.model_number_prefix == "RZ09-0482X")
            .unwrap();
        let caps = UiCapabilities::from_snapshot(&snapshot_from_descriptor(desc));

        assert!(caps.has_plugged_in_section);
        assert!(caps.has_silent_mode);
        assert!(caps.has_balanced_mode);
        assert!(!caps.has_performance_mode);
        assert!(caps.has_custom_mode);
        // No battery perf modes, no lid logo, no fn-key-row
        assert!(!caps.has_battery_section);
        assert!(!caps.has_battery_saver_mode);
        assert!(!caps.has_battery_balanced_mode);
        assert!(!caps.has_lighting_section);
        assert!(!caps.has_fn_key_row);
        // Keyboard section still shown because kbd-backlight is supported
        assert!(caps.has_keyboard_section);
        assert!(caps.has_kbd_backlight);
        assert!(caps.has_fan_section);
        assert!(caps.has_battery_care_section);
    }

    #[test]
    fn test_empty_capabilities_hides_all_sections() {
        let mut snap = snapshot_from_descriptor(&SUPPORTED[0]);
        snap.features.clear();
        snap.supported_perf_modes.clear();

        let caps = UiCapabilities::from_snapshot(&snap);
        assert!(!caps.has_plugged_in_section);
        assert!(!caps.has_battery_section);
        assert!(!caps.has_fan_section);
        assert!(!caps.has_battery_care_section);
        assert!(!caps.has_keyboard_section);
        assert!(!caps.has_lighting_section);
    }

    #[test]
    fn test_perf_modes_without_perf_feature_hides_perf_sections() {
        let mut snap = snapshot_from_descriptor(&SUPPORTED[0]);
        snap.features.retain(|f| f != feature::PERF);

        let caps = UiCapabilities::from_snapshot(&snap);
        assert!(!caps.has_plugged_in_section);
        assert!(!caps.has_battery_section);
        assert!(!caps.has_silent_mode);
        assert!(!caps.has_balanced_mode);
    }

    #[test]
    fn test_no_empty_sections_for_any_supported_descriptor() {
        for desc in SUPPORTED {
            let caps = UiCapabilities::from_snapshot(&snapshot_from_descriptor(desc));
            if caps.has_plugged_in_section {
                assert!(
                    caps.has_silent_mode
                        || caps.has_balanced_mode
                        || caps.has_performance_mode
                        || caps.has_custom_mode
                );
            }
            if caps.has_battery_section {
                assert!(caps.has_battery_saver_mode || caps.has_battery_balanced_mode);
            }
            if caps.has_keyboard_section {
                assert!(caps.has_kbd_backlight || caps.has_fn_key_row);
            }
        }
    }
}
