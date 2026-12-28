use librazer::battery::BatteryHealth;
use librazer::types::{
    BatteryChargeLimit, CpuBoost, FanMode, FnKeyMode, GpuBoost, KeyboardEffect, LightsAlwaysOn,
    LogoMode, MaxFanSpeedMode, OneTimeCharge, PerfMode, PowerSource, Rgb,
};
use serde::Serialize;

#[derive(Clone, Copy, Debug)]
pub enum Setting {
    PerfMode,
    CpuBoost,
    GpuBoost,
    FanMode,
    MaxFanSpeed,
    KeyboardBrightness,
    FnKeyMode,
    LogoMode,
    BatteryCare,
    BatteryHealth,
    OneTimeCharge,
    Charger,
    LightsAlwaysOn,
}

#[derive(Clone, Debug)]
pub enum SettingValue {
    PerfMode {
        mode: PerfMode,
        fan_mode: FanMode,
    },
    CpuBoost(CpuBoost),
    GpuBoost(GpuBoost),
    Fan {
        mode: FanMode,
        rpm: Option<u16>,
        gpu_rpm: Option<u16>,
    },
    MaxFanSpeed(MaxFanSpeedMode),
    KeyboardBrightness(u8),
    KeyboardColor(Rgb),
    KeyboardEffect(KeyboardEffect),
    FnKeyMode(FnKeyMode),
    LogoMode(LogoMode),
    BatteryCare(BatteryChargeLimit),
    BatteryHealth(BatteryHealth),
    OneTimeCharge(OneTimeCharge),
    Charger(PowerSource),
    LightsAlwaysOn(LightsAlwaysOn),
}

#[derive(Clone, Debug, Default)]
pub struct DeviceState {
    pub perf_mode: Option<PerfMode>,
    pub fan_mode: Option<FanMode>,
    pub cpu_boost: Option<CpuBoost>,
    pub gpu_boost: Option<GpuBoost>,
    pub fan_rpm: Option<u16>,
    pub fan_rpm_actual: Option<Vec<u16>>,
    pub max_fan_speed: Option<MaxFanSpeedMode>,
    pub keyboard_brightness: Option<u8>,
    pub fn_key_mode: Option<FnKeyMode>,
    pub logo_mode: Option<LogoMode>,
    pub battery_care: Option<BatteryChargeLimit>,
    pub battery_health: Option<BatteryHealth>,
    pub one_time_charge: Option<OneTimeCharge>,
    pub power_source: Option<PowerSource>,
    pub lights_always_on: Option<LightsAlwaysOn>,
}

#[derive(Clone, Debug, Serialize)]
pub struct JsonDeviceState {
    pub perf_mode: Option<String>,
    pub fan_mode: Option<String>,
    pub cpu_boost: Option<String>,
    pub gpu_boost: Option<String>,
    pub fan_rpm: Option<u16>,
    pub fan_rpm_actual: Option<Vec<u16>>,
    pub max_fan_speed: Option<String>,
    pub keyboard_brightness: Option<u8>,
    pub fn_key_mode: Option<String>,
    pub logo_mode: Option<String>,
    pub battery_care: Option<String>,
    pub battery_charge_limit: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battery_health: Option<BatteryHealth>,
    pub one_time_charge: Option<String>,
    pub power_source: Option<String>,
    pub lights_always_on: Option<String>,
}

impl From<&DeviceState> for JsonDeviceState {
    fn from(state: &DeviceState) -> Self {
        Self {
            perf_mode: state.perf_mode.map(|m| format!("{:?}", m)),
            fan_mode: state.fan_mode.map(|m| format!("{:?}", m)),
            cpu_boost: state.cpu_boost.map(|m| format!("{:?}", m)),
            gpu_boost: state.gpu_boost.map(|m| format!("{:?}", m)),
            fan_rpm: state.fan_rpm,
            fan_rpm_actual: state.fan_rpm_actual.clone(),
            max_fan_speed: state.max_fan_speed.map(|m| format!("{:?}", m)),
            keyboard_brightness: state.keyboard_brightness,
            fn_key_mode: state.fn_key_mode.map(|m| format!("{:?}", m)),
            logo_mode: state.logo_mode.map(|m| format!("{:?}", m)),
            battery_care: state.battery_care.map(|c| {
                if c.enabled {
                    "Enable".to_string()
                } else {
                    "Disable".to_string()
                }
            }),
            battery_charge_limit: state.battery_care.map(|c| c.limit),
            battery_health: state.battery_health,
            one_time_charge: state.one_time_charge.map(|m| format!("{:?}", m)),
            power_source: state.power_source.map(|p| p.to_string()),
            lights_always_on: state.lights_always_on.map(|m| format!("{:?}", m)),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct JsonDeviceInfo {
    pub name: String,
    pub model: String,
    pub pid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub firmware: Option<String>,
    pub fan_rpm_range: (u16, u16),
    pub features: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct JsonProbedDeviceInfo {
    pub device: JsonDeviceInfo,
    pub recognized: bool,
    pub detected_settings: JsonDeviceState,
}

#[derive(Clone, Debug, Serialize)]
pub struct JsonSettingValue {
    pub setting: String,
    pub value: String,
}

impl std::fmt::Display for SettingValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SettingValue::PerfMode { mode, fan_mode } => {
                write!(f, "{:?} (Fan: {:?})", mode, fan_mode)
            }
            SettingValue::CpuBoost(boost) => write!(f, "{:?}", boost),
            SettingValue::GpuBoost(boost) => write!(f, "{:?}", boost),
            SettingValue::Fan { mode, rpm, gpu_rpm } => match (mode, rpm, gpu_rpm) {
                (FanMode::Auto, _, _) => write!(f, "Auto"),
                (FanMode::Manual, Some(cpu), Some(gpu)) if cpu != gpu => {
                    write!(f, "Manual @ {} / {} RPM", cpu, gpu)
                }
                (FanMode::Manual, Some(rpm), _) => write!(f, "Manual @ {} RPM", rpm),
                (FanMode::Manual, None, _) => write!(f, "Manual"),
            },
            SettingValue::MaxFanSpeed(mode) => write!(f, "{:?}", mode),
            SettingValue::KeyboardBrightness(b) => write!(f, "{}", b),
            SettingValue::KeyboardColor(color) => write!(f, "{}", color),
            SettingValue::KeyboardEffect(effect) => write!(f, "{}", effect),
            SettingValue::FnKeyMode(mode) => write!(f, "{:?}", mode),
            SettingValue::LogoMode(mode) => write!(f, "{:?}", mode),
            SettingValue::BatteryCare(care) => {
                if care.enabled {
                    write!(f, "Enable ({}%)", care.limit)
                } else {
                    write!(f, "Disable")
                }
            }
            SettingValue::BatteryHealth(health) => write!(f, "{}", health),
            SettingValue::OneTimeCharge(mode) => write!(f, "{:?}", mode),
            SettingValue::Charger(source) => write!(f, "{}", source),
            SettingValue::LightsAlwaysOn(lights) => write!(f, "{:?}", lights),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_setting_value_display() {
        assert_eq!(
            SettingValue::BatteryCare(BatteryChargeLimit::enabled(75).unwrap()).to_string(),
            "Enable (75%)"
        );
        assert_eq!(
            SettingValue::BatteryCare(BatteryChargeLimit::disabled()).to_string(),
            "Disable"
        );
        assert_eq!(
            SettingValue::OneTimeCharge(OneTimeCharge::Enable).to_string(),
            "Enable"
        );
        assert_eq!(
            SettingValue::KeyboardColor(Rgb::new(0x40, 0x00, 0xff)).to_string(),
            "#4000ff"
        );
        assert_eq!(
            SettingValue::FnKeyMode(FnKeyMode::Multimedia).to_string(),
            "Multimedia"
        );
        assert_eq!(
            SettingValue::Fan {
                mode: FanMode::Manual,
                rpm: Some(3800),
                gpu_rpm: None,
            }
            .to_string(),
            "Manual @ 3800 RPM"
        );
        assert_eq!(
            SettingValue::Fan {
                mode: FanMode::Manual,
                rpm: Some(3500),
                gpu_rpm: Some(3000),
            }
            .to_string(),
            "Manual @ 3500 / 3000 RPM"
        );
        assert_eq!(
            SettingValue::Charger(PowerSource::UsbC(100)).to_string(),
            "USB-C 100W"
        );
        assert_eq!(
            SettingValue::Charger(PowerSource::Ac(200)).to_string(),
            "AC 200W"
        );
        let health = BatteryHealth::from_capacities(
            68976,
            72000,
            librazer::battery::CapacityUnit::MilliwattHours,
            None,
        )
        .unwrap();
        assert_eq!(
            SettingValue::BatteryHealth(health).to_string(),
            "95.8% (69.0 / 72.0 Wh)"
        );
    }

    #[test]
    fn test_json_device_state_from() {
        let health = BatteryHealth::from_capacities(
            68976,
            72000,
            librazer::battery::CapacityUnit::MilliwattHours,
            Some(25),
        );
        let state = DeviceState {
            perf_mode: Some(PerfMode::Performance),
            fan_rpm_actual: Some(vec![3400, 3200]),
            fn_key_mode: Some(FnKeyMode::Function),
            battery_care: Some(BatteryChargeLimit::enabled(65).unwrap()),
            battery_health: health,
            one_time_charge: Some(OneTimeCharge::Enable),
            power_source: Some(PowerSource::UsbC(100)),
            ..Default::default()
        };
        let json = JsonDeviceState::from(&state);
        assert_eq!(json.perf_mode.as_deref(), Some("Performance"));
        assert_eq!(json.fan_rpm_actual, Some(vec![3400, 3200]));
        assert_eq!(json.fn_key_mode.as_deref(), Some("Function"));
        assert_eq!(json.battery_care.as_deref(), Some("Enable"));
        assert_eq!(json.battery_charge_limit, Some(65));
        assert_eq!(json.battery_health, health);
        assert_eq!(json.one_time_charge.as_deref(), Some("Enable"));
        assert_eq!(json.power_source.as_deref(), Some("USB-C 100W"));

        // Single-fan laptop support
        let single_fan = JsonDeviceState::from(&DeviceState {
            fan_rpm_actual: Some(vec![2900]),
            ..Default::default()
        });
        assert_eq!(single_fan.fan_rpm_actual, Some(vec![2900]));
    }

    #[test]
    fn test_json_probed_device_info_serialization() {
        let probed = JsonProbedDeviceInfo {
            device: JsonDeviceInfo {
                name: "Unrecognized Razer Laptop".to_string(),
                model: "RZ09-9999".to_string(),
                pid: "0x02ff".to_string(),
                firmware: Some("1.4.0.0".to_string()),
                fan_rpm_range: (2300, 5700),
                features: vec!["perf".to_string(), "fan".to_string()],
            },
            recognized: false,
            detected_settings: JsonDeviceState::from(&DeviceState {
                perf_mode: Some(PerfMode::Balanced),
                fan_rpm_actual: Some(vec![2800, 2700]),
                ..Default::default()
            }),
        };
        let serialized = serde_json::to_string(&probed).unwrap();
        assert!(serialized.contains("\"recognized\":false"));
        assert!(serialized.contains("\"model\":\"RZ09-9999\""));
        assert!(serialized.contains("\"perf_mode\":\"Balanced\""));
        assert!(serialized.contains("[2800,2700]"));
    }
}
