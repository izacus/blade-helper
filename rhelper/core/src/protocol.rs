use crate::config::DaemonConfig;
use librazer::types::{
    BatteryChargeLimit, CpuBoost, FanMode, FnKeyMode, GpuBoost, LogoMode, MaxFanSpeedMode,
    OneTimeCharge, PerfMode, PowerSource, Rgb,
};
use serde::{Deserialize, Serialize};

/// Snapshot of the connected Razer laptop's current state and capabilities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceSnapshot {
    pub device_name: String,
    pub model: String,
    pub pid: u16,
    pub firmware: Option<String>,
    pub features: Vec<String>,
    pub supported_perf_modes: Vec<PerfMode>,
    pub exit_perf_mode_ac: PerfMode,
    pub exit_perf_mode_battery: PerfMode,
    pub fan_rpm_range: (u16, u16),
    pub perf_mode: Option<PerfMode>,
    pub fan_mode: Option<FanMode>,
    pub fan_rpm_target: Option<u16>,
    pub fan_rpm_actual: Option<Vec<u16>>,
    pub max_fan_speed: Option<MaxFanSpeedMode>,
    pub cpu_boost: Option<CpuBoost>,
    pub gpu_boost: Option<GpuBoost>,
    pub keyboard_brightness: Option<u8>,
    pub fn_key_mode: Option<FnKeyMode>,
    pub logo_mode: Option<LogoMode>,
    pub battery_care: Option<BatteryChargeLimit>,
    pub one_time_charge: Option<OneTimeCharge>,
    pub power_source: Option<PowerSource>,
    pub config: DaemonConfig,
}

/// IPC request sent from a UI or CLI client to `rhelper-daemon`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// Health check.
    Ping,
    /// Fetch the latest device snapshot and daemon config.
    GetStatus,
    /// Set performance mode (resets fan to Auto).
    SetPerfMode { mode: PerfMode },
    /// Set CPU boost (requires Custom perf mode).
    SetCpuBoost { boost: CpuBoost },
    /// Set GPU boost (requires Custom perf mode).
    SetGpuBoost { boost: GpuBoost },
    /// Set fan to Auto or Manual RPM (optional separate GPU RPM).
    SetFan {
        mode: FanMode,
        rpm: Option<u16>,
        gpu_rpm: Option<u16>,
    },
    /// Enable or disable max fan speed mode.
    SetMaxFanSpeed { mode: MaxFanSpeedMode },
    /// Set keyboard backlight brightness (0–255).
    SetKeyboardBrightness { brightness: u8 },
    /// Set solid RGB color across the keyboard.
    SetKeyboardColor { color: Rgb },
    /// Set function/multimedia primary key row mode.
    SetFnKeyMode { mode: FnKeyMode },
    /// Set lid logo mode.
    SetLogoMode { mode: LogoMode },
    /// Set battery charge limit (enabled + 50–80%).
    SetBatteryCare { limit: BatteryChargeLimit },
    /// Enable or disable one-time full charge.
    SetOneTimeCharge { mode: OneTimeCharge },
    /// Update daemon configuration (auto power profile switching, etc.).
    UpdateConfig { config: DaemonConfig },
    /// Restore the device descriptor's exit performance mode for the current power source.
    RestoreExitMode,
}

/// IPC response returned by `rhelper-daemon`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Response {
    Pong,
    Status { snapshot: Box<DeviceSnapshot> },
    Error { message: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_request_roundtrip() {
        let requests = vec![
            Request::Ping,
            Request::GetStatus,
            Request::SetPerfMode {
                mode: PerfMode::Performance,
            },
            Request::SetFan {
                mode: FanMode::Manual,
                rpm: Some(3600),
                gpu_rpm: Some(3200),
            },
            Request::SetBatteryCare {
                limit: BatteryChargeLimit::enabled(75).unwrap(),
            },
            Request::SetKeyboardColor {
                color: Rgb::new(0x40, 0x80, 0xff),
            },
            Request::UpdateConfig {
                config: DaemonConfig::default(),
            },
            Request::RestoreExitMode,
        ];

        for req in requests {
            let json = serde_json::to_string(&req).unwrap();
            let decoded: Request = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, req);
        }
    }

    #[test]
    fn test_response_roundtrip() {
        let resp = Response::Error {
            message: "device not found".to_string(),
        };
        let json = serde_json::to_string(&resp).unwrap();
        let decoded: Response = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, resp);
    }
}
