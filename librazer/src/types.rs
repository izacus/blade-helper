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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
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

/// Discrete charger wattage tiers encoded by Razer Blade ECs in command `0x078c`.
///
/// Both byte 0 (connected charger) and byte 1 (laptop's recommended charger) use this table:
/// - `0x01`–`0x07`: USB-C PD chargers (40 W – 100 W)
/// - `0x08`–`0x0f`, `0x11`–`0x13`: Main / barrel AC adapters (120 W – 400 W)
///
/// Note that byte `0x10` is unmapped and `0x0f` (310 W) precedes `0x11` (280 W) in the
/// EC firmware table; compare [`ChargerTier::watts`] rather than raw codes when ordering by power.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum ChargerTier {
    /// 40 W USB-C PD (`0x01`)
    UsbC40W = 0x01,
    /// 45 W USB-C PD (`0x02`)
    UsbC45W = 0x02,
    /// 60 W USB-C PD (`0x03`)
    UsbC60W = 0x03,
    /// 65 W USB-C PD (`0x04`)
    UsbC65W = 0x04,
    /// 80 W USB-C PD (`0x05`)
    UsbC80W = 0x05,
    /// 90 W USB-C PD (`0x06`)
    UsbC90W = 0x06,
    /// 100 W USB-C PD (`0x07`)
    UsbC100W = 0x07,
    /// 120 W AC adapter (`0x08`)
    Ac120W = 0x08,
    /// 130 W AC adapter (`0x09`)
    Ac130W = 0x09,
    /// 150 W AC adapter (`0x0a`)
    Ac150W = 0x0a,
    /// 180 W AC adapter (`0x0b`)
    Ac180W = 0x0b,
    /// 200 W AC adapter (`0x0c`)
    Ac200W = 0x0c,
    /// 230 W AC adapter (`0x0d`)
    Ac230W = 0x0d,
    /// 250 W AC adapter (`0x0e`)
    Ac250W = 0x0e,
    /// 310 W AC adapter (`0x0f`)
    Ac310W = 0x0f,
    /// 280 W AC adapter (`0x11`)
    Ac280W = 0x11,
    /// 330 W AC adapter (`0x12`)
    Ac330W = 0x12,
    /// 400 W AC adapter (`0x13`)
    Ac400W = 0x13,
}

impl ChargerTier {
    /// All known charger wattage tiers in EC protocol table order.
    pub const ALL: [Self; 18] = [
        Self::UsbC40W,
        Self::UsbC45W,
        Self::UsbC60W,
        Self::UsbC65W,
        Self::UsbC80W,
        Self::UsbC90W,
        Self::UsbC100W,
        Self::Ac120W,
        Self::Ac130W,
        Self::Ac150W,
        Self::Ac180W,
        Self::Ac200W,
        Self::Ac230W,
        Self::Ac250W,
        Self::Ac310W,
        Self::Ac280W,
        Self::Ac330W,
        Self::Ac400W,
    ];

    /// Raw EC byte code for this charger tier in `0x078c`.
    pub const fn code(self) -> u8 {
        self as u8
    }

    /// Nominal wattage (in watts) for this charger tier.
    pub const fn watts(self) -> u16 {
        match self {
            Self::UsbC40W => 40,
            Self::UsbC45W => 45,
            Self::UsbC60W => 60,
            Self::UsbC65W => 65,
            Self::UsbC80W => 80,
            Self::UsbC90W => 90,
            Self::UsbC100W => 100,
            Self::Ac120W => 120,
            Self::Ac130W => 130,
            Self::Ac150W => 150,
            Self::Ac180W => 180,
            Self::Ac200W => 200,
            Self::Ac230W => 230,
            Self::Ac250W => 250,
            Self::Ac310W => 310,
            Self::Ac280W => 280,
            Self::Ac330W => 330,
            Self::Ac400W => 400,
        }
    }

    /// Returns `true` if this tier corresponds to a USB-C PD charger (40 W – 100 W).
    pub const fn is_usbc(self) -> bool {
        matches!(
            self,
            Self::UsbC40W
                | Self::UsbC45W
                | Self::UsbC60W
                | Self::UsbC65W
                | Self::UsbC80W
                | Self::UsbC90W
                | Self::UsbC100W
        )
    }

    /// Returns `true` if this tier corresponds to a main / barrel AC adapter (120 W – 400 W).
    pub const fn is_ac(self) -> bool {
        !self.is_usbc()
    }
}

impl TryFrom<u8> for ChargerTier {
    type Error = RazerError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0x01 => Ok(Self::UsbC40W),
            0x02 => Ok(Self::UsbC45W),
            0x03 => Ok(Self::UsbC60W),
            0x04 => Ok(Self::UsbC65W),
            0x05 => Ok(Self::UsbC80W),
            0x06 => Ok(Self::UsbC90W),
            0x07 => Ok(Self::UsbC100W),
            0x08 => Ok(Self::Ac120W),
            0x09 => Ok(Self::Ac130W),
            0x0a => Ok(Self::Ac150W),
            0x0b => Ok(Self::Ac180W),
            0x0c => Ok(Self::Ac200W),
            0x0d => Ok(Self::Ac230W),
            0x0e => Ok(Self::Ac250W),
            0x0f => Ok(Self::Ac310W),
            0x11 => Ok(Self::Ac280W),
            0x12 => Ok(Self::Ac330W),
            0x13 => Ok(Self::Ac400W),
            _ => Err(RazerError::InvalidValue {
                value,
                type_name: "ChargerTier",
            }),
        }
    }
}

impl std::fmt::Display for ChargerTier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_usbc() {
            write!(f, "USB-C {}W", self.watts())
        } else {
            write!(f, "AC {}W", self.watts())
        }
    }
}

/// Detected power source / charger type reported by `0x078c`.
///
/// Byte 0 encodes the connected charger's discrete wattage tier (see [`ChargerTier`]):
/// - `0x00`: Battery (no external power)
/// - `0x01`–`0x07`: USB-C PD charger (40 W – 100 W)
/// - `0x08`–`0x0f`, `0x11`–`0x13`: Main / barrel AC adapter (120 W – 400 W)
/// - Other values (e.g. `0x10` or future codes): [`PowerSource::Other`]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PowerSource {
    /// Running on battery (`0x00`).
    Battery,
    /// Connected to a USB-C PD charger with the given nominal wattage (40–100 W).
    UsbC(u16),
    /// Connected to a main / barrel AC adapter with the given nominal wattage (120–400 W).
    Ac(u16),
    /// Unmapped or unknown charger code reported by the EC.
    Other(u8),
}

impl PowerSource {
    /// Returns `true` when running on battery (`0x00`).
    pub const fn is_battery(self) -> bool {
        matches!(self, Self::Battery)
    }

    /// Returns `true` when connected to any external charger (USB-C, AC, or unmapped).
    pub const fn is_external(self) -> bool {
        !self.is_battery()
    }

    /// Returns `true` when connected to a USB-C PD charger (`0x01`–`0x07`).
    pub const fn is_usbc(self) -> bool {
        matches!(self, Self::UsbC(_))
    }

    /// Returns `true` when connected to a main / barrel AC adapter (`0x08`–`0x0f`, `0x11`–`0x13`).
    pub const fn is_ac(self) -> bool {
        matches!(self, Self::Ac(_))
    }

    /// Nominal wattage (in watts) for known USB-C and AC tiers, or `None` for battery / unmapped codes.
    pub const fn watts(self) -> Option<u16> {
        match self {
            Self::UsbC(w) | Self::Ac(w) => Some(w),
            Self::Battery | Self::Other(_) => None,
        }
    }

    /// Returns the matching [`ChargerTier`] if this power source corresponds to a known EC wattage tier.
    pub const fn tier(self) -> Option<ChargerTier> {
        match self {
            Self::UsbC(40) => Some(ChargerTier::UsbC40W),
            Self::UsbC(45) => Some(ChargerTier::UsbC45W),
            Self::UsbC(60) => Some(ChargerTier::UsbC60W),
            Self::UsbC(65) => Some(ChargerTier::UsbC65W),
            Self::UsbC(80) => Some(ChargerTier::UsbC80W),
            Self::UsbC(90) => Some(ChargerTier::UsbC90W),
            Self::UsbC(100) => Some(ChargerTier::UsbC100W),
            Self::Ac(120) => Some(ChargerTier::Ac120W),
            Self::Ac(130) => Some(ChargerTier::Ac130W),
            Self::Ac(150) => Some(ChargerTier::Ac150W),
            Self::Ac(180) => Some(ChargerTier::Ac180W),
            Self::Ac(200) => Some(ChargerTier::Ac200W),
            Self::Ac(230) => Some(ChargerTier::Ac230W),
            Self::Ac(250) => Some(ChargerTier::Ac250W),
            Self::Ac(280) => Some(ChargerTier::Ac280W),
            Self::Ac(310) => Some(ChargerTier::Ac310W),
            Self::Ac(330) => Some(ChargerTier::Ac330W),
            Self::Ac(400) => Some(ChargerTier::Ac400W),
            _ => None,
        }
    }
}

impl From<ChargerTier> for PowerSource {
    fn from(tier: ChargerTier) -> Self {
        if tier.is_usbc() {
            Self::UsbC(tier.watts())
        } else {
            Self::Ac(tier.watts())
        }
    }
}

impl From<u8> for PowerSource {
    fn from(value: u8) -> Self {
        if value == 0x00 {
            return Self::Battery;
        }
        match ChargerTier::try_from(value) {
            Ok(tier) => Self::from(tier),
            Err(_) => Self::Other(value),
        }
    }
}

impl std::fmt::Display for PowerSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Battery => write!(f, "Battery"),
            Self::UsbC(watts) => write!(f, "USB-C {}W", watts),
            Self::Ac(watts) => write!(f, "AC {}W", watts),
            Self::Other(code) => write!(f, "Other (0x{:02x})", code),
        }
    }
}

/// Full charger status reported by EC command `0x078c`.
///
/// - Byte 0 (`source` / `raw_code`): connected power source wattage tier (`0x00` = battery).
/// - Byte 1 (`recommended`): laptop's recommended charger wattage tier (if present and non-zero).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChargerInfo {
    /// Connected power source decoded from byte 0.
    pub source: PowerSource,
    /// Raw EC byte 0 reported by `0x078c`.
    pub raw_code: u8,
    /// Recommended charger decoded from byte 1 (when present and non-zero).
    pub recommended: Option<PowerSource>,
}

impl ChargerInfo {
    /// Nominal wattage of the connected charger, if known.
    pub const fn connected_watts(self) -> Option<u16> {
        self.source.watts()
    }

    /// Nominal wattage of the laptop's recommended charger, if reported and known.
    pub const fn recommended_watts(self) -> Option<u16> {
        match self.recommended {
            Some(rec) => rec.watts(),
            None => None,
        }
    }

    /// Returns `true` when connected to an external charger rated strictly below the laptop's
    /// recommended wattage (e.g. a 100 W USB-C charger on a laptop expecting a 200 W AC adapter).
    pub const fn is_underpowered(self) -> bool {
        match (self.connected_watts(), self.recommended_watts()) {
            (Some(connected), Some(recommended)) => connected < recommended,
            _ => false,
        }
    }
}

impl TryFrom<&[u8]> for ChargerInfo {
    type Error = RazerError;

    fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
        let raw_code = bytes
            .first()
            .copied()
            .ok_or(RazerError::InvalidDataSize {
                expected: 1,
                actual: 0,
            })?;
        let recommended = bytes
            .get(1)
            .copied()
            .filter(|&b| b != 0x00)
            .map(PowerSource::from);
        Ok(Self {
            source: PowerSource::from(raw_code),
            raw_code,
            recommended,
        })
    }
}

impl std::fmt::Display for ChargerInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.recommended {
            Some(rec) => write!(f, "{} (recommended: {})", self.source, rec),
            None => write!(f, "{}", self.source),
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
    /// Default Razer green accent color (`#44d62c`).
    pub const RAZER_GREEN: Self = Self::new(0x44, 0xd6, 0x2c);

    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

/// Hardware keyboard lighting effect categories supported by Razer Blade ECs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum KeyboardEffectKind {
    Static,
    Breathing,
    Spectrum,
    Wave,
    Reactive,
    Starlight,
}

impl KeyboardEffectKind {
    /// All standard hardware lighting effect kinds in display order.
    pub const ALL: [Self; 6] = [
        Self::Static,
        Self::Breathing,
        Self::Spectrum,
        Self::Wave,
        Self::Reactive,
        Self::Starlight,
    ];

    /// Returns `true` if this effect takes a user-selected primary RGB color.
    pub const fn uses_color(self) -> bool {
        matches!(
            self,
            Self::Static | Self::Breathing | Self::Reactive | Self::Starlight
        )
    }

    /// Returns `true` if this effect supports a secondary RGB color (`color2`).
    pub const fn uses_secondary_color(self) -> bool {
        matches!(self, Self::Breathing | Self::Starlight)
    }

    /// Returns `true` if this effect supports a hardware speed/duration setting (`1..=3`).
    pub const fn uses_speed(self) -> bool {
        matches!(self, Self::Reactive | Self::Starlight)
    }

    /// Human-readable label for UI dropdowns and CLI output.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Static => "Static",
            Self::Breathing => "Breathing",
            Self::Spectrum => "Spectrum",
            Self::Wave => "Wave",
            Self::Reactive => "Reactive",
            Self::Starlight => "Starlight",
        }
    }
}

impl std::fmt::Display for KeyboardEffectKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.display_name())
    }
}

/// Direction for the hardware rainbow [`KeyboardEffect::Wave`] effect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum WaveDirection {
    Left = 0x01,
    #[default]
    Right = 0x02,
}

fn default_wave_direction() -> WaveDirection {
    WaveDirection::Right
}

fn default_effect_speed() -> u8 {
    2
}

/// Parameterized hardware keyboard lighting effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum KeyboardEffect {
    Static {
        color: Rgb,
    },
    Breathing {
        color: Rgb,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color2: Option<Rgb>,
    },
    Spectrum,
    Wave {
        #[serde(default = "default_wave_direction")]
        direction: WaveDirection,
    },
    Reactive {
        color: Rgb,
        #[serde(default = "default_effect_speed")]
        speed: u8,
    },
    Starlight {
        color: Rgb,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color2: Option<Rgb>,
        #[serde(default = "default_effect_speed")]
        speed: u8,
    },
}

impl KeyboardEffect {
    /// Returns the [`KeyboardEffectKind`] of this effect.
    pub const fn kind(&self) -> KeyboardEffectKind {
        match self {
            Self::Static { .. } => KeyboardEffectKind::Static,
            Self::Breathing { .. } => KeyboardEffectKind::Breathing,
            Self::Spectrum => KeyboardEffectKind::Spectrum,
            Self::Wave { .. } => KeyboardEffectKind::Wave,
            Self::Reactive { .. } => KeyboardEffectKind::Reactive,
            Self::Starlight { .. } => KeyboardEffectKind::Starlight,
        }
    }

    /// Returns the primary RGB color if this effect uses one.
    pub const fn primary_color(&self) -> Option<Rgb> {
        match self {
            Self::Static { color }
            | Self::Breathing { color, .. }
            | Self::Reactive { color, .. }
            | Self::Starlight { color, .. } => Some(*color),
            Self::Spectrum | Self::Wave { .. } => None,
        }
    }

    /// Returns the secondary RGB color if this effect has one configured.
    pub const fn secondary_color(&self) -> Option<Rgb> {
        match self {
            Self::Breathing { color2, .. } | Self::Starlight { color2, .. } => *color2,
            _ => None,
        }
    }

    /// Returns the speed/duration parameter (`1..=3`) if this effect uses one.
    pub const fn speed(&self) -> Option<u8> {
        match self {
            Self::Reactive { speed, .. } | Self::Starlight { speed, .. } => Some(*speed),
            _ => None,
        }
    }

    /// Builds a default [`KeyboardEffect`] for `kind` using `color` when applicable.
    pub const fn from_kind_and_color(kind: KeyboardEffectKind, color: Rgb) -> Self {
        Self::from_kind_and_params(kind, color, None, 2)
    }

    /// Builds a default [`KeyboardEffect`] for `kind` using `color` and optional `color2`.
    pub const fn from_kind_and_colors(
        kind: KeyboardEffectKind,
        color: Rgb,
        color2: Option<Rgb>,
    ) -> Self {
        Self::from_kind_and_params(kind, color, color2, 2)
    }

    /// Builds a [`KeyboardEffect`] for `kind` with `color`, optional `color2`, and clamped `speed` (`1..=3`).
    pub const fn from_kind_and_params(
        kind: KeyboardEffectKind,
        color: Rgb,
        color2: Option<Rgb>,
        speed: u8,
    ) -> Self {
        let clamped_speed = if speed < 1 {
            1
        } else if speed > 3 {
            3
        } else {
            speed
        };
        match kind {
            KeyboardEffectKind::Static => Self::Static { color },
            KeyboardEffectKind::Breathing => Self::Breathing { color, color2 },
            KeyboardEffectKind::Spectrum => Self::Spectrum,
            KeyboardEffectKind::Wave => Self::Wave {
                direction: WaveDirection::Right,
            },
            KeyboardEffectKind::Reactive => Self::Reactive {
                color,
                speed: clamped_speed,
            },
            KeyboardEffectKind::Starlight => Self::Starlight {
                color,
                color2,
                speed: clamped_speed,
            },
        }
    }

    /// Returns a copy of this effect with its primary color updated (no-op for color-free effects).
    pub const fn with_color(self, new_color: Rgb) -> Self {
        match self {
            Self::Static { .. } => Self::Static { color: new_color },
            Self::Breathing { color2, .. } => Self::Breathing {
                color: new_color,
                color2,
            },
            Self::Spectrum => Self::Spectrum,
            Self::Wave { direction } => Self::Wave { direction },
            Self::Reactive { speed, .. } => Self::Reactive {
                color: new_color,
                speed,
            },
            Self::Starlight { color2, speed, .. } => Self::Starlight {
                color: new_color,
                color2,
                speed,
            },
        }
    }
}

impl std::fmt::Display for KeyboardEffect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Static { color } => write!(f, "Static ({})", color),
            Self::Breathing {
                color,
                color2: None,
            } => write!(f, "Breathing ({})", color),
            Self::Breathing {
                color,
                color2: Some(c2),
            } => write!(f, "Breathing ({}, {})", color, c2),
            Self::Spectrum => write!(f, "Spectrum"),
            Self::Wave { direction } => write!(f, "Wave ({:?})", direction),
            Self::Reactive { color, .. } => write!(f, "Reactive ({})", color),
            Self::Starlight {
                color,
                color2: None,
                ..
            } => write!(f, "Starlight ({})", color),
            Self::Starlight {
                color,
                color2: Some(c2),
                ..
            } => write!(f, "Starlight ({}, {})", color, c2),
        }
    }
}

/// Wire protocol used by a Razer laptop EC for hardware keyboard matrix effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MatrixProtocol {
    /// Standard matrix effect command `0x030a`.
    Standard,
    /// Extended matrix effect command `0x0f02` (`led_id = 0x05`).
    Extended,
    /// Custom per-key RGB frame (`0x030b` + `0x030a [0x05, 0x00]`) fallback (Static only).
    CustomFrame,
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
    fn test_charger_tier_and_power_source_table() {
        let expected_usbc: &[(u8, ChargerTier, u16)] = &[
            (0x01, ChargerTier::UsbC40W, 40),
            (0x02, ChargerTier::UsbC45W, 45),
            (0x03, ChargerTier::UsbC60W, 60),
            (0x04, ChargerTier::UsbC65W, 65),
            (0x05, ChargerTier::UsbC80W, 80),
            (0x06, ChargerTier::UsbC90W, 90),
            (0x07, ChargerTier::UsbC100W, 100),
        ];
        for &(code, tier, watts) in expected_usbc {
            assert_eq!(ChargerTier::try_from(code).unwrap(), tier);
            assert_eq!(tier.code(), code);
            assert_eq!(tier.watts(), watts);
            assert!(tier.is_usbc());
            assert!(!tier.is_ac());
            assert_eq!(tier.to_string(), format!("USB-C {}W", watts));

            let ps = PowerSource::from(code);
            assert_eq!(ps, PowerSource::UsbC(watts));
            assert_eq!(PowerSource::from(tier), ps);
            assert_eq!(ps.tier(), Some(tier));
            assert_eq!(ps.watts(), Some(watts));
            assert!(ps.is_usbc());
            assert!(ps.is_external());
            assert!(!ps.is_battery());
            assert!(!ps.is_ac());
            assert_eq!(ps.to_string(), format!("USB-C {}W", watts));
        }

        let expected_ac: &[(u8, ChargerTier, u16)] = &[
            (0x08, ChargerTier::Ac120W, 120),
            (0x09, ChargerTier::Ac130W, 130),
            (0x0a, ChargerTier::Ac150W, 150),
            (0x0b, ChargerTier::Ac180W, 180),
            (0x0c, ChargerTier::Ac200W, 200),
            (0x0d, ChargerTier::Ac230W, 230),
            (0x0e, ChargerTier::Ac250W, 250),
            (0x0f, ChargerTier::Ac310W, 310),
            (0x11, ChargerTier::Ac280W, 280),
            (0x12, ChargerTier::Ac330W, 330),
            (0x13, ChargerTier::Ac400W, 400),
        ];
        for &(code, tier, watts) in expected_ac {
            assert_eq!(ChargerTier::try_from(code).unwrap(), tier);
            assert_eq!(tier.code(), code);
            assert_eq!(tier.watts(), watts);
            assert!(tier.is_ac());
            assert!(!tier.is_usbc());
            assert_eq!(tier.to_string(), format!("AC {}W", watts));

            let ps = PowerSource::from(code);
            assert_eq!(ps, PowerSource::Ac(watts));
            assert_eq!(PowerSource::from(tier), ps);
            assert_eq!(ps.tier(), Some(tier));
            assert_eq!(ps.watts(), Some(watts));
            assert!(ps.is_ac());
            assert!(ps.is_external());
            assert!(!ps.is_battery());
            assert!(!ps.is_usbc());
            assert_eq!(ps.to_string(), format!("AC {}W", watts));
        }

        assert_eq!(ChargerTier::ALL.len(), expected_usbc.len() + expected_ac.len());

        // Battery
        let bat = PowerSource::from(0x00);
        assert_eq!(bat, PowerSource::Battery);
        assert!(bat.is_battery());
        assert!(!bat.is_external());
        assert_eq!(bat.watts(), None);
        assert_eq!(bat.tier(), None);
        assert_eq!(bat.to_string(), "Battery");
        assert!(ChargerTier::try_from(0x00).is_err());

        // Unmapped gap (0x10) and future codes
        for code in [0x10u8, 0x14, 0xff] {
            assert!(ChargerTier::try_from(code).is_err());
            let other = PowerSource::from(code);
            assert_eq!(other, PowerSource::Other(code));
            assert!(other.is_external());
            assert!(!other.is_battery());
            assert_eq!(other.watts(), None);
            assert_eq!(other.tier(), None);
            assert_eq!(other.to_string(), format!("Other (0x{:02x})", code));
        }
    }

    #[test]
    fn test_charger_info_try_from() {
        // 100W USB-C connected on a laptop recommending 200W AC
        let info = ChargerInfo::try_from(&[0x07u8, 0x0c][..]).unwrap();
        assert_eq!(info.source, PowerSource::UsbC(100));
        assert_eq!(info.raw_code, 0x07);
        assert_eq!(info.recommended, Some(PowerSource::Ac(200)));
        assert_eq!(info.connected_watts(), Some(100));
        assert_eq!(info.recommended_watts(), Some(200));
        assert!(info.is_underpowered());
        assert_eq!(info.to_string(), "USB-C 100W (recommended: AC 200W)");

        // 200W AC connected on a laptop recommending 200W AC -> not underpowered
        let full = ChargerInfo::try_from(&[0x0cu8, 0x0c][..]).unwrap();
        assert!(!full.is_underpowered());
        assert_eq!(full.to_string(), "AC 200W (recommended: AC 200W)");

        // On battery with recommended byte present -> not considered underpowered
        let battery = ChargerInfo::try_from(&[0x00u8, 0x0c][..]).unwrap();
        assert_eq!(battery.source, PowerSource::Battery);
        assert_eq!(battery.recommended, Some(PowerSource::Ac(200)));
        assert!(!battery.is_underpowered());

        // Single-byte / zero recommended fallback
        let single = ChargerInfo::try_from(&[0x04u8][..]).unwrap();
        assert_eq!(single.source, PowerSource::UsbC(65));
        assert_eq!(single.recommended, None);
        assert_eq!(single.to_string(), "USB-C 65W");

        let zero_rec = ChargerInfo::try_from(&[0x04u8, 0x00][..]).unwrap();
        assert_eq!(zero_rec.recommended, None);

        // Empty slice rejected
        assert!(ChargerInfo::try_from(&[][..]).is_err());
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

    #[test]
    fn test_keyboard_effect_helpers_and_serde() {
        assert!(KeyboardEffectKind::Static.uses_color());
        assert!(KeyboardEffectKind::Breathing.uses_color());
        assert!(KeyboardEffectKind::Reactive.uses_color());
        assert!(KeyboardEffectKind::Starlight.uses_color());
        assert!(!KeyboardEffectKind::Spectrum.uses_color());
        assert!(!KeyboardEffectKind::Wave.uses_color());
        assert!(KeyboardEffectKind::Breathing.uses_secondary_color());
        assert!(KeyboardEffectKind::Starlight.uses_secondary_color());
        assert!(!KeyboardEffectKind::Static.uses_secondary_color());
        assert!(!KeyboardEffectKind::Reactive.uses_secondary_color());
        assert!(KeyboardEffectKind::Reactive.uses_speed());
        assert!(KeyboardEffectKind::Starlight.uses_speed());
        assert!(!KeyboardEffectKind::Static.uses_speed());
        assert!(!KeyboardEffectKind::Breathing.uses_speed());

        let c1 = Rgb::new(0x11, 0x22, 0x33);
        let c2 = Rgb::new(0xaa, 0xbb, 0xcc);
        for kind in KeyboardEffectKind::ALL {
            let eff = KeyboardEffect::from_kind_and_params(kind, c1, Some(c2), 3);
            assert_eq!(eff.kind(), kind);
            assert_eq!(eff.primary_color().is_some(), kind.uses_color());
            assert_eq!(eff.secondary_color().is_some(), kind.uses_secondary_color());
            assert_eq!(eff.speed(), kind.uses_speed().then_some(3));
            let updated = eff.with_color(c2);
            if kind.uses_color() {
                assert_eq!(updated.primary_color(), Some(c2));
            } else {
                assert_eq!(updated.primary_color(), None);
            }
            assert!(!eff.to_string().is_empty());
        }
    }
}
