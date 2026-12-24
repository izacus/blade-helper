use crate::feature;

// model_number_prefix shall conform to https://mysupport.razer.com/app/answers/detail/a_id/5481
#[derive(Debug, Clone)]
pub struct Descriptor {
    pub model_number_prefix: &'static str,
    pub name: &'static str,
    pub pid: u16,
    pub features: &'static [&'static str],
    /// Valid manual fan RPM range `(min_rpm, max_rpm)` for this model.
    pub fan_rpm_range: (u16, u16),
}

pub const SUPPORTED: &[Descriptor] = &[
    Descriptor {
        model_number_prefix: "RZ09-0483T",
        name: "Razer Blade 16\" (2023) Black",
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
    },
    Descriptor {
        model_number_prefix: "RZ09-0482X",
        name: "Razer Blade 14\" (2023) Mercury",
        pid: 0x029d,
        features: &[
            feature::BATTERYCARE,
            feature::FAN,
            feature::KBDBACKLIGHT,
            feature::LIGHTSALWAYSON,
            feature::PERF,
        ],
        fan_rpm_range: (2000, 5000),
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
    },
];

const _VALIDATE_FEATURES: () = {
    crate::const_for! { device in SUPPORTED => {
        feature::validate_features(device.features);
    }}
};
