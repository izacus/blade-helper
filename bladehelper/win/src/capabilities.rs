use bladehelper_core::DeviceSnapshot;
use librazer::feature;
use librazer::types::PerfMode;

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
    /// True when the device has no dedicated battery-only modes (e.g., 2019/2023/2024 Blades),
    /// so the On Battery section mirrors the shared AC performance profiles.
    pub battery_uses_shared_modes: bool,
    pub has_fan_section: bool,
    pub has_battery_care_section: bool,
    pub has_keyboard_section: bool,
    pub has_kbd_backlight: bool,
    pub has_kbd_rgb: bool,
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
        let has_dedicated_battery_modes = has_battery_saver_mode || has_battery_balanced_mode;
        let battery_uses_shared_modes = has_plugged_in_section && !has_dedicated_battery_modes;
        let has_battery_section = has_dedicated_battery_modes || battery_uses_shared_modes;

        let has_fan_section = has_feature(feature::FAN);
        let has_battery_care_section = has_feature(feature::BATTERYCARE);

        let has_kbd_backlight = has_feature(feature::KBDBACKLIGHT);
        let has_kbd_rgb = has_feature(feature::KBDRGB);
        let has_fn_key_row = has_feature(feature::FNKEYROW);
        let has_keyboard_section = has_kbd_backlight || has_fn_key_row || has_kbd_rgb;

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
            battery_uses_shared_modes,
            has_fan_section,
            has_battery_care_section,
            has_keyboard_section,
            has_kbd_backlight,
            has_kbd_rgb,
            has_fn_key_row,
            has_lighting_section,
        }
    }
}
