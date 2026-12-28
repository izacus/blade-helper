use crate::feature;
use crate::types::{KeyboardEffectKind, MatrixProtocol, PerfMode};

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
    /// Optional hardware keyboard matrix protocol (`None` triggers one-time runtime probing).
    pub matrix_protocol: Option<MatrixProtocol>,
    /// Optional supported hardware keyboard lighting effects (`None` triggers one-time runtime probing).
    pub keyboard_effects: Option<&'static [KeyboardEffectKind]>,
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
        model_number_prefix: "RZ09-03017",
        name: "Razer Blade 15\" (2019)",
        pid: 0x0245,
        features: &[
            feature::FAN,
            feature::KBDBACKLIGHT,
            feature::LIGHTSALWAYSON,
            feature::PERF,
        ],
        fan_rpm_range: (2000, 5000),
        perf_modes: &[PerfMode::Silent, PerfMode::Balanced, PerfMode::Custom],
        exit_perf_mode_ac: PerfMode::Balanced,
        exit_perf_mode_battery: PerfMode::Balanced,
        matrix_protocol: None,
        keyboard_effects: None,
    },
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
        matrix_protocol: None,
        keyboard_effects: None,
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
        matrix_protocol: None,
        keyboard_effects: None,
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
        matrix_protocol: None,
        keyboard_effects: None,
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
        matrix_protocol: None,
        keyboard_effects: None,
    },
    Descriptor {
        model_number_prefix: "RZ09-0485",
        name: "Razer Blade 15\" (2023)",
        pid: 0x029e,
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
        matrix_protocol: None,
        keyboard_effects: None,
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
        matrix_protocol: None,
        keyboard_effects: None,
    },
    Descriptor {
        model_number_prefix: "RZ09-0484",
        name: "Razer Blade 18\" (2023)",
        pid: 0x02a0,
        features: &[
            feature::BATTERYCARE,
            feature::FAN,
            feature::KBDBACKLIGHT,
            feature::LIDLOGO,
            feature::LIGHTSALWAYSON,
            feature::PERF,
        ],
        fan_rpm_range: (2200, 5000),
        perf_modes: &[PerfMode::Silent, PerfMode::Balanced, PerfMode::Custom],
        exit_perf_mode_ac: PerfMode::Balanced,
        exit_perf_mode_battery: PerfMode::Balanced,
        matrix_protocol: None,
        keyboard_effects: None,
    },
    Descriptor {
        model_number_prefix: "RZ09-0508",
        name: "Razer Blade 14\" (2024)",
        pid: 0x02b6,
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
        matrix_protocol: None,
        keyboard_effects: None,
    },
    Descriptor {
        model_number_prefix: "RZ09-0510",
        name: "Razer Blade 16\" (2024)",
        pid: 0x02b7,
        features: &[
            feature::BATTERYCARE,
            feature::FAN,
            feature::KBDBACKLIGHT,
            feature::LIDLOGO,
            feature::LIGHTSALWAYSON,
            feature::PERF,
        ],
        fan_rpm_range: (2200, 5000),
        perf_modes: &[PerfMode::Silent, PerfMode::Balanced, PerfMode::Custom],
        exit_perf_mode_ac: PerfMode::Balanced,
        exit_perf_mode_battery: PerfMode::Balanced,
        matrix_protocol: None,
        keyboard_effects: None,
    },
    Descriptor {
        model_number_prefix: "RZ09-0509",
        name: "Razer Blade 18\" (2024)",
        pid: 0x02b8,
        features: &[
            feature::BATTERYCARE,
            feature::FAN,
            feature::KBDBACKLIGHT,
            feature::LIDLOGO,
            feature::LIGHTSALWAYSON,
            feature::PERF,
        ],
        fan_rpm_range: (2200, 5000),
        perf_modes: &[PerfMode::Silent, PerfMode::Balanced, PerfMode::Custom],
        exit_perf_mode_ac: PerfMode::Balanced,
        exit_perf_mode_battery: PerfMode::Balanced,
        matrix_protocol: None,
        keyboard_effects: None,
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
        matrix_protocol: None,
        keyboard_effects: None,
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
        matrix_protocol: None,
        keyboard_effects: None,
    },
    Descriptor {
        model_number_prefix: "RZ09-0529",
        name: "Razer Blade 18\" (2025)",
        pid: 0x02c7,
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
        matrix_protocol: None,
        keyboard_effects: None,
    },
    Descriptor {
        model_number_prefix: "RZ09-0581",
        name: "Razer Blade 16\" (2026)",
        pid: 0x02e0,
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
        matrix_protocol: None,
        keyboard_effects: None,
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

        // Every supported descriptor's exit modes must be in its supported perf_modes,
        // and PIDs & model prefixes must be unique.
        let mut pids = std::collections::HashSet::new();
        let mut prefixes = std::collections::HashSet::new();
        for desc in SUPPORTED {
            assert!(desc.supports_perf_mode(desc.exit_perf_mode_ac));
            assert!(desc.supports_perf_mode(desc.exit_perf_mode_battery));
            assert!(pids.insert(desc.pid), "Duplicate PID: 0x{:04x}", desc.pid);
            assert!(
                prefixes.insert(desc.model_number_prefix),
                "Duplicate model prefix: {}",
                desc.model_number_prefix
            );
        }
    }
}
