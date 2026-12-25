//! Feature constants for device capability validation.
//!
//! Features are validated at compile time to ensure only valid
//! feature strings are used in device descriptors.

/// Feature name for battery care mode (80% charge limit)
pub const BATTERYCARE: &str = "battery-care";
/// Feature name for lid logo control
pub const LIDLOGO: &str = "lid-logo";
/// Feature name for lights-always-on setting
pub const LIGHTSALWAYSON: &str = "lights-always-on";
/// Feature name for keyboard backlight control
pub const KBDBACKLIGHT: &str = "kbd-backlight";
/// Feature name for per-key keyboard RGB control
pub const KBDRGB: &str = "kbd-rgb";
/// Feature name for function/multimedia primary key row switching
pub const FNKEYROW: &str = "fn-key-row";
/// Feature name for fan control
pub const FAN: &str = "fan";
/// Feature name for performance mode control
pub const PERF: &str = "perf";

/// All valid feature names for compile-time validation
pub const ALL_FEATURES: &[&str] = &[
    BATTERYCARE,
    LIDLOGO,
    LIGHTSALWAYSON,
    KBDBACKLIGHT,
    KBDRGB,
    FNKEYROW,
    FAN,
    PERF,
];

/// Helper macro for const iteration over slices
#[macro_export]
macro_rules! const_for {
    ($var:ident in $iter:expr => $block:block) => {
        let mut iter = $iter;
        while let [$var, tail @ ..] = iter {
            iter = tail;
            $block
        }
    };
}

const fn str_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

const fn contains(array: &[&str], value: &str) -> bool {
    const_for! { it in array => {
        if str_eq(it, value) {
            return true;
        }
    }}
    false
}

/// Returns the Rust constant path (e.g., `"feature::BATTERYCARE"`) for a feature name.
pub fn const_name(feature: &str) -> Option<&'static str> {
    match feature {
        BATTERYCARE => Some("feature::BATTERYCARE"),
        LIDLOGO => Some("feature::LIDLOGO"),
        LIGHTSALWAYSON => Some("feature::LIGHTSALWAYSON"),
        KBDBACKLIGHT => Some("feature::KBDBACKLIGHT"),
        KBDRGB => Some("feature::KBDRGB"),
        FNKEYROW => Some("feature::FNKEYROW"),
        FAN => Some("feature::FAN"),
        PERF => Some("feature::PERF"),
        _ => None,
    }
}

/// Validates that all feature strings are in the supported list.
/// Called at compile time from descriptor.rs.
pub const fn validate_features(features: &[&str]) {
    const_for! { f in features => {
        assert!(contains(ALL_FEATURES, f), "Feature is not in supported list");
    }}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_feature_constants() {
        assert_eq!(BATTERYCARE, "battery-care");
        assert_eq!(LIDLOGO, "lid-logo");
        assert_eq!(LIGHTSALWAYSON, "lights-always-on");
        assert_eq!(KBDBACKLIGHT, "kbd-backlight");
        assert_eq!(KBDRGB, "kbd-rgb");
        assert_eq!(FNKEYROW, "fn-key-row");
        assert_eq!(FAN, "fan");
        assert_eq!(PERF, "perf");
    }

    #[test]
    fn test_all_features_contains_all() {
        assert!(ALL_FEATURES.contains(&"battery-care"));
        assert!(ALL_FEATURES.contains(&"lid-logo"));
        assert!(ALL_FEATURES.contains(&"lights-always-on"));
        assert!(ALL_FEATURES.contains(&"kbd-backlight"));
        assert!(ALL_FEATURES.contains(&"kbd-rgb"));
        assert!(ALL_FEATURES.contains(&"fn-key-row"));
        assert!(ALL_FEATURES.contains(&"fan"));
        assert!(ALL_FEATURES.contains(&"perf"));
        assert_eq!(ALL_FEATURES.len(), 8);
    }

    #[test]
    fn test_validate_features_accepts_valid() {
        // Should not panic
        validate_features(&["battery-care", "fan", "perf"]);
    }

    #[test]
    fn test_const_name_covers_all_features() {
        for f in ALL_FEATURES {
            assert!(
                const_name(f).is_some(),
                "Missing const_name mapping for feature {}",
                f
            );
        }
        assert_eq!(const_name("unknown"), None);
    }
}
