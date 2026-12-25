use crate::error::RazerError;
use serde::{Deserialize, Serialize};

/// Generates TryFrom<u8> implementation for enums with explicit discriminants.
macro_rules! impl_try_from_u8 {
    ($enum_type:ident { $($value:expr => $variant:ident),+ $(,)? }) => {
        impl TryFrom<u8> for $enum_type {
            type Error = RazerError;

            fn try_from(value: u8) -> Result<Self, Self::Error> {
                match value {
                    $($value => Ok(Self::$variant),)+
                    _ => Err(RazerError::InvalidValue {
                        value,
                        type_name: stringify!($enum_type),
                    }),
                }
            }
        }
    };
}

#[derive(Clone, Copy)]
pub enum Cluster {
    Cpu = 0x01,
    Gpu = 0x02,
}

#[derive(Clone, Copy)]
pub enum FanZone {
    Zone1 = 0x01,
    Zone2 = 0x02,
}

impl FanZone {
    /// Both fan zones for operations that affect all fans
    pub const ALL: [FanZone; 2] = [FanZone::Zone1, FanZone::Zone2];
}

/// Thermal zones for performance mode operations
#[derive(Clone, Copy)]
pub enum ThermalZone {
    Zone1 = 0x01,
    Zone2 = 0x02,
}

impl ThermalZone {
    /// Both thermal zones for operations that affect the entire thermal system
    pub const ALL: [ThermalZone; 2] = [ThermalZone::Zone1, ThermalZone::Zone2];
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum PerfMode {
    Balanced = 0,
    Performance = 2,
    BatterySaver = 3,
    Custom = 4,
    Silent = 5,
    BatteryBalanced = 6,
}

impl PerfMode {
    /// Returns true if manual fan speed control is allowed in this performance mode.
    pub const fn allows_manual_fan(self) -> bool {
        matches!(self, Self::Balanced | Self::BatteryBalanced)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum MaxFanSpeedMode {
    Enable = 2,
    Disable = 0,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum FanMode {
    Auto = 0,
    Manual = 1,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum CpuBoost {
    Low = 0,
    Medium = 1,
    High = 2,
    Boost = 3,
    Overclock = 4,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum GpuBoost {
    Low = 0,
    Medium = 1,
    High = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum LogoMode {
    Off,
    Breathing,
    Static,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum LightsAlwaysOn {
    Enable = 0x03,
    Disable = 0x00,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum BatteryCare {
    Disable = 0x50,
    Enable = 0xd0,
}

/// Configurable battery charge limit (Battery Health Optimizer).
///
/// Protocol encoding for command `0x0712`/`0x0792`:
/// - Bit 7 (`0x80`): enabled (`1`) or disabled (`0`)
/// - Bits 0-6 (`0x7f`): charge limit percentage (50–80 in 5% increments)
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BatteryChargeLimit {
    pub enabled: bool,
    pub limit: u8,
}

impl BatteryChargeLimit {
    pub const MIN_LIMIT: u8 = 50;
    pub const MAX_LIMIT: u8 = 80;
    pub const DEFAULT_LIMIT: u8 = 80;

    /// Creates a new enabled battery charge limit (must be 50–80 in steps of 5).
    pub fn enabled(limit: u8) -> Result<Self, RazerError> {
        if !(Self::MIN_LIMIT..=Self::MAX_LIMIT).contains(&limit) || limit % 5 != 0 {
            return Err(RazerError::PreconditionFailed(format!(
                "Battery charge limit must be between {} and {} in steps of 5, got {}",
                Self::MIN_LIMIT,
                Self::MAX_LIMIT,
                limit
            )));
        }
        Ok(Self {
            enabled: true,
            limit,
        })
    }

    /// Creates a disabled battery charge limit (charges to 100%).
    pub const fn disabled() -> Self {
        Self {
            enabled: false,
            limit: Self::DEFAULT_LIMIT,
        }
    }

    /// Encodes into the single protocol byte for `0x0712`.
    pub const fn to_byte(self) -> u8 {
        if self.enabled {
            0x80 | (self.limit & 0x7f)
        } else {
            self.limit & 0x7f
        }
    }
}

impl TryFrom<u8> for BatteryChargeLimit {
    type Error = RazerError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        let enabled = (value & 0x80) != 0;
        let limit = value & 0x7f;
        if !(1..=100).contains(&limit) {
            return Err(RazerError::InvalidValue {
                value,
                type_name: "BatteryChargeLimit",
            });
        }
        Ok(Self { enabled, limit })
    }
}

/// One-time full charge override (temporarily charges to 100% while battery care is active).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum OneTimeCharge {
    Disable = 0x00,
    Enable = 0x04,
}

/// Primary behavior of the top function/multimedia key row (`0x0206`/`0x0286`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum FnKeyMode {
    /// F1–F12 are primary; hold Fn for media/brightness controls
    Function = 0x00,
    /// Media/brightness controls are primary; hold Fn for F1–F12
    Multimedia = 0x01,
}

/// Detected power source / charger type reported by `0x078c`.
///
/// Byte 0 is a bitmask of connected power inputs:
/// - `0x00`: Battery (no external power)
/// - `0x02` (bit 1): USB-C PD charger (right port)
/// - `0x04` (bit 2): USB-C PD charger (left port)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PowerSource {
    /// Running on battery (`0x00`)
    Battery,
    /// Connected to USB-C PD charger (right port `0x02` or left port `0x04`)
    UsbC,
    /// Other or unmapped charger code (e.g. barrel AC adapter)
    Other(u8),
}

impl From<u8> for PowerSource {
    fn from(value: u8) -> Self {
        match value {
            0x00 => Self::Battery,
            0x02 | 0x04 | 0x06 => Self::UsbC,
            other => Self::Other(other),
        }
    }
}

impl std::fmt::Display for PowerSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Battery => write!(f, "Battery"),
            Self::UsbC => write!(f, "USB-C"),
            Self::Other(code) => write!(f, "Other (0x{:02x})", code),
        }
    }
}

/// Firmware / EC version reported by `0x0087`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareVersion {
    pub major: u8,
    pub minor: u8,
    pub patch: u8,
    pub build: u8,
}

impl TryFrom<&[u8]> for FirmwareVersion {
    type Error = RazerError;

    fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
        if bytes.len() < 4 {
            return Err(RazerError::InvalidDataSize {
                expected: 4,
                actual: bytes.len(),
            });
        }
        Ok(Self {
            major: bytes[0],
            minor: bytes[1],
            patch: bytes[2],
            build: bytes[3],
        })
    }
}

impl std::fmt::Display for FirmwareVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}.{}.{}.{}",
            self.major, self.minor, self.patch, self.build
        )
    }
}

/// Hardware fan RPM bounds reported by the EC via `0x0d83`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FanRpmLimits {
    pub min_rpm: u16,
    pub max_rpm: u16,
}

impl TryFrom<&[u8]> for FanRpmLimits {
    type Error = RazerError;

    fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
        if bytes.len() < 12 {
            return Err(RazerError::InvalidDataSize {
                expected: 12,
                actual: bytes.len(),
            });
        }
        // Bytes 6..12 hold fan RPM thresholds in units of 100 RPM
        // (e.g., [0x17, 0x17, 0x2a, 0x39, 0x39, 0x39] -> 2300..=5700 RPM).
        let non_zero = bytes[6..12].iter().copied().filter(|&b| b > 0);
        let min_val = non_zero.clone().min().ok_or(RazerError::InvalidValue {
            value: 0,
            type_name: "FanRpmLimits",
        })?;
        let max_val = non_zero.max().ok_or(RazerError::InvalidValue {
            value: 0,
            type_name: "FanRpmLimits",
        })?;
        Ok(Self {
            min_rpm: min_val as u16 * 100,
            max_rpm: max_val as u16 * 100,
        })
    }
}

impl std::fmt::Display for FanRpmLimits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}-{} RPM", self.min_rpm, self.max_rpm)
    }
}

/// 24-bit RGB color value for keyboard lighting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

impl std::str::FromStr for Rgb {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let hex = s.strip_prefix('#').unwrap_or(s);
        if hex.len() != 6 {
            return Err(format!(
                "Invalid hex color '{}': expected 6 hex digits (e.g. ff0000 or #ff0000)",
                s
            ));
        }
        let r = u8::from_str_radix(&hex[0..2], 16)
            .map_err(|_| format!("Invalid red component in '{}'", s))?;
        let g = u8::from_str_radix(&hex[2..4], 16)
            .map_err(|_| format!("Invalid green component in '{}'", s))?;
        let b = u8::from_str_radix(&hex[4..6], 16)
            .map_err(|_| format!("Invalid blue component in '{}'", s))?;
        Ok(Self { r, g, b })
    }
}

impl std::fmt::Display for Rgb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

impl_try_from_u8!(GpuBoost { 0 => Low, 1 => Medium, 2 => High });
impl_try_from_u8!(PerfMode { 0 => Balanced, 2 => Performance, 3 => BatterySaver, 4 => Custom, 5 => Silent, 6 => BatteryBalanced });
impl_try_from_u8!(FanMode { 0 => Auto, 1 => Manual });
impl_try_from_u8!(CpuBoost { 0 => Low, 1 => Medium, 2 => High, 3 => Boost, 4 => Overclock });
impl_try_from_u8!(LightsAlwaysOn { 0 => Disable, 3 => Enable });
impl_try_from_u8!(MaxFanSpeedMode { 0x00 => Disable, 0x02 => Enable });
impl_try_from_u8!(OneTimeCharge { 0x00 => Disable, 0x04 => Enable });
impl_try_from_u8!(FnKeyMode { 0x00 => Function, 0x01 => Multimedia });

impl TryFrom<u8> for BatteryCare {
    type Error = RazerError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        let limit = BatteryChargeLimit::try_from(value)?;
        if limit.enabled {
            Ok(Self::Enable)
        } else {
            Ok(Self::Disable)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_perf_mode_try_from() {
        assert_eq!(PerfMode::try_from(0).unwrap(), PerfMode::Balanced);
        assert_eq!(PerfMode::try_from(2).unwrap(), PerfMode::Performance);
        assert_eq!(PerfMode::try_from(3).unwrap(), PerfMode::BatterySaver);
        assert_eq!(PerfMode::try_from(4).unwrap(), PerfMode::Custom);
        assert_eq!(PerfMode::try_from(5).unwrap(), PerfMode::Silent);
        assert_eq!(PerfMode::try_from(6).unwrap(), PerfMode::BatteryBalanced);
        assert!(PerfMode::try_from(99).is_err());

        assert!(PerfMode::Balanced.allows_manual_fan());
        assert!(PerfMode::BatteryBalanced.allows_manual_fan());
        assert!(!PerfMode::BatterySaver.allows_manual_fan());
        assert!(!PerfMode::Performance.allows_manual_fan());
        assert!(!PerfMode::Silent.allows_manual_fan());
        assert!(!PerfMode::Custom.allows_manual_fan());
    }

    #[test]
    fn test_fan_mode_try_from() {
        assert_eq!(FanMode::try_from(0).unwrap(), FanMode::Auto);
        assert_eq!(FanMode::try_from(1).unwrap(), FanMode::Manual);
        assert!(FanMode::try_from(2).is_err());
    }

    #[test]
    fn test_cpu_boost_try_from() {
        assert_eq!(CpuBoost::try_from(0).unwrap(), CpuBoost::Low);
        assert_eq!(CpuBoost::try_from(1).unwrap(), CpuBoost::Medium);
        assert_eq!(CpuBoost::try_from(2).unwrap(), CpuBoost::High);
        assert_eq!(CpuBoost::try_from(3).unwrap(), CpuBoost::Boost);
        assert_eq!(CpuBoost::try_from(4).unwrap(), CpuBoost::Overclock);
        assert!(CpuBoost::try_from(5).is_err());
    }

    #[test]
    fn test_gpu_boost_try_from() {
        assert_eq!(GpuBoost::try_from(0).unwrap(), GpuBoost::Low);
        assert_eq!(GpuBoost::try_from(1).unwrap(), GpuBoost::Medium);
        assert_eq!(GpuBoost::try_from(2).unwrap(), GpuBoost::High);
        assert!(GpuBoost::try_from(3).is_err());
    }

    #[test]
    fn test_lights_always_on_try_from() {
        assert_eq!(
            LightsAlwaysOn::try_from(0).unwrap(),
            LightsAlwaysOn::Disable
        );
        assert_eq!(LightsAlwaysOn::try_from(3).unwrap(), LightsAlwaysOn::Enable);
        assert!(LightsAlwaysOn::try_from(1).is_err());
    }

    #[test]
    fn test_battery_care_try_from() {
        assert_eq!(BatteryCare::try_from(0x50).unwrap(), BatteryCare::Disable);
        assert_eq!(BatteryCare::try_from(0xd0).unwrap(), BatteryCare::Enable);
        assert_eq!(BatteryCare::try_from(0xcb).unwrap(), BatteryCare::Enable);
        assert_eq!(BatteryCare::try_from(0xb2).unwrap(), BatteryCare::Enable);
        assert!(BatteryCare::try_from(0x00).is_err());
    }

    #[test]
    fn test_battery_charge_limit_roundtrip() {
        assert_eq!(
            BatteryChargeLimit::try_from(0x50).unwrap(),
            BatteryChargeLimit {
                enabled: false,
                limit: 80
            }
        );
        for pct in [50u8, 55, 60, 65, 70, 75, 80] {
            let bcl = BatteryChargeLimit::enabled(pct).unwrap();
            let byte = bcl.to_byte();
            assert_eq!(byte, 0x80 | pct);
            assert_eq!(BatteryChargeLimit::try_from(byte).unwrap(), bcl);
        }
        assert!(BatteryChargeLimit::enabled(45).is_err());
        assert!(BatteryChargeLimit::enabled(85).is_err());
        assert!(BatteryChargeLimit::enabled(73).is_err());
        // Other models may report limits outside 50-80 (e.g. 90%)
        assert_eq!(
            BatteryChargeLimit::try_from(0x80 | 90).unwrap(),
            BatteryChargeLimit {
                enabled: true,
                limit: 90
            }
        );
        assert!(BatteryChargeLimit::try_from(0x00).is_err());
        assert!(BatteryChargeLimit::try_from(0x7f).is_err());
    }

    #[test]
    fn test_rgb_parse() {
        assert_eq!("ff0080".parse::<Rgb>().unwrap(), Rgb::new(0xff, 0x00, 0x80));
        assert_eq!(
            "#404040".parse::<Rgb>().unwrap(),
            Rgb::new(0x40, 0x40, 0x40)
        );
        assert_eq!(Rgb::new(0xff, 0x0a, 0x00).to_string(), "#ff0a00");
        assert!("fff".parse::<Rgb>().is_err());
        assert!("zzzzzz".parse::<Rgb>().is_err());
    }

    #[test]
    fn test_max_fan_speed_mode_try_from() {
        assert_eq!(
            MaxFanSpeedMode::try_from(0x00).unwrap(),
            MaxFanSpeedMode::Disable
        );
        assert_eq!(
            MaxFanSpeedMode::try_from(0x02).unwrap(),
            MaxFanSpeedMode::Enable
        );
        assert!(MaxFanSpeedMode::try_from(0x01).is_err());
    }

    #[test]
    fn test_one_time_charge_try_from() {
        assert_eq!(
            OneTimeCharge::try_from(0x00).unwrap(),
            OneTimeCharge::Disable
        );
        assert_eq!(
            OneTimeCharge::try_from(0x04).unwrap(),
            OneTimeCharge::Enable
        );
        assert!(OneTimeCharge::try_from(0x02).is_err());
    }

    #[test]
    fn test_fn_key_mode_try_from() {
        assert_eq!(FnKeyMode::try_from(0x00).unwrap(), FnKeyMode::Function);
        assert_eq!(FnKeyMode::try_from(0x01).unwrap(), FnKeyMode::Multimedia);
        assert!(FnKeyMode::try_from(0x02).is_err());
    }

    #[test]
    fn test_power_source_from() {
        assert_eq!(PowerSource::from(0x00), PowerSource::Battery);
        assert_eq!(PowerSource::from(0x02), PowerSource::UsbC);
        assert_eq!(PowerSource::from(0x04), PowerSource::UsbC);
        assert_eq!(PowerSource::from(0x06), PowerSource::UsbC);
        assert_eq!(PowerSource::from(0x01), PowerSource::Other(0x01));
        assert_eq!(PowerSource::Battery.to_string(), "Battery");
        assert_eq!(PowerSource::UsbC.to_string(), "USB-C");
        assert_eq!(PowerSource::Other(0x01).to_string(), "Other (0x01)");
    }

    #[test]
    fn test_firmware_version_try_from() {
        let ver = FirmwareVersion::try_from(&[1u8, 4, 0, 0][..]).unwrap();
        assert_eq!(ver.to_string(), "1.4.0.0");
        assert!(FirmwareVersion::try_from(&[1u8, 4][..]).is_err());
    }

    #[test]
    fn test_fan_rpm_limits_try_from() {
        let raw = [0u8, 0, 0, 0, 0, 0, 0x17, 0x17, 0x2a, 0x39, 0x39, 0x39];
        let limits = FanRpmLimits::try_from(&raw[..]).unwrap();
        assert_eq!(
            limits,
            FanRpmLimits {
                min_rpm: 2300,
                max_rpm: 5700
            }
        );
        assert_eq!(limits.to_string(), "2300-5700 RPM");
        assert!(FanRpmLimits::try_from(&[0u8; 12][..]).is_err());
        assert!(FanRpmLimits::try_from(&[0u8; 6][..]).is_err());
    }
}
