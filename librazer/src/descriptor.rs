use crate::feature;
use crate::types::PerfMode;

// model_number_prefix shall conform to https://mysupport.razer.com/app/answers/detail/a_id/5481
#[derive(Debug, Clone)]
pub struct Descriptor {
    pub model_number_prefix: &'static str,
    pub name: &'static str,
    pub pid: u16,
    pub features: &'static [&'static str],
    /// Valid manual fan RPM range `(min_rpm, max_rpm)` for this model.
    pub fan_rpm_range: (u16, u16),
    /// Supported performance modes for this model (plugged-in and on-battery).
    pub perf_modes: &'static [PerfMode],
    /// Performance mode to restore on AC power when the management app exits.
    pub exit_perf_mode_ac: PerfMode,
    /// Performance mode to restore on battery when the management app exits.
    pub exit_perf_mode_battery: PerfMode,
}

impl Descriptor {
    /// Returns true if this model supports the given performance mode.
    pub fn supports_perf_mode(&self, mode: PerfMode) -> bool {
        self.perf_modes.contains(&mode)
    }

    /// Returns the performance mode to restore on app exit for the given power state.
    pub fn exit_perf_mode(&self, on_battery: bool) -> PerfMode {
        if on_battery {
            self.exit_perf_mode_battery
        } else {
            self.exit_perf_mode_ac
        }
    }
}

pub const SUPPORTED: &[Descriptor] = &[
    Descriptor {
        model_number_prefix: "RZ09-0427",
        name: "Razer Blade 14\" (2022)",
        pid: 0x028c,
        features: &[
            feature::BATTERYCARE,
            feature::FAN,
            feature::KBDBACKLIGHT,
            feature::LIDLOGO,
            feature::LIGHTSALWAYSON,
            feature::PERF,
        ],
        fan_rpm_range: (2000, 5000),
        perf_modes: &[
            PerfMode::Silent,
            PerfMode::Balanced,
            PerfMode::Custom,
            PerfMode::BatterySaver,
        ],
        exit_perf_mode_ac: PerfMode::Balanced,
        exit_perf_mode_battery: PerfMode::Balanced,
    },
    Descriptor {
        model_number_prefix: "RZ09-0421",
        name: "Razer Blade 15\" (2022)",
        pid: 0x028a,
        features: &[
            feature::BATTERYCARE,
            feature::FAN,
            feature::KBDBACKLIGHT,
            feature::LIDLOGO,
            feature::LIGHTSALWAYSON,
            feature::PERF,
        ],
        fan_rpm_range: (2000, 5000),
        perf_modes: &[
            PerfMode::Silent,
            PerfMode::Balanced,
            PerfMode::Custom,
            PerfMode::BatterySaver,
        ],
        exit_perf_mode_ac: PerfMode::Balanced,
        exit_perf_mode_battery: PerfMode::Balanced,
    },
    Descriptor {
        model_number_prefix: "RZ09-0423",
        name: "Razer Blade 17\" (2022)",
        pid: 0x028b,
        features: &[
            feature::BATTERYCARE,
            feature::FAN,
            feature::KBDBACKLIGHT,
            feature::LIDLOGO,
            feature::LIGHTSALWAYSON,
            feature::PERF,
        ],
        fan_rpm_range: (2000, 5000),
        perf_modes: &[
            PerfMode::Silent,
            PerfMode::Balanced,
            PerfMode::Custom,
            PerfMode::BatterySaver,
        ],
        exit_perf_mode_ac: PerfMode::Balanced,
        exit_perf_mode_battery: PerfMode::Balanced,
    },
    Descriptor {
        model_number_prefix: "RZ09-0482",
        name: "Razer Blade 14\" (2023)",
        pid: 0x029d,
        features: &[
            feature::BATTERYCARE,
            feature::FAN,
            feature::KBDBACKLIGHT,
            feature::LIGHTSALWAYSON,
            feature::PERF,
        ],
        fan_rpm_range: (2000, 5000),
        perf_modes: &[PerfMode::Silent, PerfMode::Balanced, PerfMode::Custom],
        exit_perf_mode_ac: PerfMode::Balanced,
        exit_perf_mode_battery: PerfMode::Balanced,
    },
    Descriptor {
        model_number_prefix: "RZ09-0483",
        name: "Razer Blade 16\" (2023)",
        pid: 0x029f,
        features: &[
            feature::BATTERYCARE,
            feature::FAN,
            feature::KBDBACKLIGHT,
            feature::LIDLOGO,
            feature::LIGHTSALWAYSON,
            feature::PERF,
        ],
        fan_rpm_range: (2000, 5000),
        perf_modes: &[PerfMode::Silent, PerfMode::Balanced, PerfMode::Custom],
        exit_perf_mode_ac: PerfMode::Balanced,
        exit_perf_mode_battery: PerfMode::Balanced,
    },
    Descriptor {
        model_number_prefix: "RZ09-0530",
        name: "Razer Blade 14\" (2025)",
        pid: 0x02c5,
        features: &[
            feature::BATTERYCARE,
            feature::FAN,
            feature::FNKEYROW,
            feature::KBDBACKLIGHT,
            feature::KBDRGB,
            feature::LIDLOGO,
            feature::PERF,
        ],
        fan_rpm_range: (1900, 5700),
        perf_modes: &[
            PerfMode::Silent,
            PerfMode::Balanced,
            PerfMode::Performance,
            PerfMode::Custom,
            PerfMode::BatterySaver,
            PerfMode::BatteryBalanced,
        ],
        exit_perf_mode_ac: PerfMode::Performance,
        exit_perf_mode_battery: PerfMode::BatteryBalanced,
    },
    Descriptor {
        model_number_prefix: "RZ09-0528",
        name: "Razer Blade 16\" (2025)",
        pid: 0x02c6,
        features: &[
            feature::BATTERYCARE,
            feature::FAN,
            feature::KBDBACKLIGHT,
            feature::LIDLOGO,
            feature::PERF,
        ],
        fan_rpm_range: (2000, 5700),
        perf_modes: &[
            PerfMode::Silent,
            PerfMode::Balanced,
            PerfMode::Performance,
            PerfMode::Custom,
            PerfMode::BatterySaver,
            PerfMode::BatteryBalanced,
        ],
        exit_perf_mode_ac: PerfMode::Performance,
        exit_perf_mode_battery: PerfMode::BatteryBalanced,
    },
];

const _VALIDATE_FEATURES: () = {
    crate::const_for! { device in SUPPORTED => {
        feature::validate_features(device.features);
    }}
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_descriptor_perf_modes() {
        let blade14_2025 = SUPPORTED
            .iter()
            .find(|d| d.model_number_prefix == "RZ09-0530")
            .unwrap();
        assert!(blade14_2025.supports_perf_mode(PerfMode::Performance));
        assert!(blade14_2025.supports_perf_mode(PerfMode::BatterySaver));
        assert!(blade14_2025.supports_perf_mode(PerfMode::BatteryBalanced));
        assert_eq!(blade14_2025.exit_perf_mode(false), PerfMode::Performance);
        assert_eq!(blade14_2025.exit_perf_mode(true), PerfMode::BatteryBalanced);

        let blade14_2023 = SUPPORTED
            .iter()
            .find(|d| d.model_number_prefix == "RZ09-0482")
            .unwrap();
        assert!(blade14_2023.supports_perf_mode(PerfMode::Balanced));
        assert!(!blade14_2023.supports_perf_mode(PerfMode::Performance));
        assert!(!blade14_2023.supports_perf_mode(PerfMode::BatterySaver));
        assert_eq!(blade14_2023.exit_perf_mode(false), PerfMode::Balanced);
        assert_eq!(blade14_2023.exit_perf_mode(true), PerfMode::Balanced);

        // Every supported descriptor's exit modes must be in its supported perf_modes
        for desc in SUPPORTED {
            assert!(desc.supports_perf_mode(desc.exit_perf_mode_ac));
            assert!(desc.supports_perf_mode(desc.exit_perf_mode_battery));
        }
    }
}
