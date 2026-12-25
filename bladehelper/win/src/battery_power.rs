use librazer::battery::BatteryHealth;

/// Sentinel value returned by Windows ACPI when battery rate is unknown (`0x8000_0000`).
pub const BATTERY_UNKNOWN_RATE: i32 = i32::MIN;

/// Live Windows ACPI battery telemetry (zero USB HID traffic).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatteryTelemetry {
    /// Formatted charging/draining power (e.g. `"+28.4 W"` / `"-11.3 W"`), or `""` if unavailable/idle.
    pub power_text: String,
    /// Current battery charge percentage (`0..=100`), if a battery is present and capacity is valid.
    pub charge_percent: Option<u8>,
    /// Formatted battery health readout (e.g. `"Battery health: 95.8% (69.0 / 72.0 Wh)"`), or `""` if unavailable.
    pub health_text: String,
}

/// Computes battery charge percentage (`0..=100`) from ACPI remaining and max capacity.
pub fn compute_battery_percent(remaining_capacity: u32, max_capacity: u32) -> Option<u8> {
    if max_capacity == 0 || max_capacity == u32::MAX || remaining_capacity == u32::MAX {
        return None;
    }
    let pct = ((remaining_capacity as f64 / max_capacity as f64) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    Some(pct)
}

/// Formats a [`BatteryHealth`] readout as a concise caption string for the battery section.
pub fn format_battery_health(health: Option<BatteryHealth>) -> String {
    match health {
        Some(h) => format!("Battery health: {}", h),
        None => String::new(),
    }
}

/// Formats a signed battery charge/discharge rate (in milliwatts) as a compact wattage string.
///
/// - Charging: `"+24.5 W"`
/// - Discharging: `"-12.3 W"`
/// - Idle, full, or unknown rate (`0` or `BATTERY_UNKNOWN_RATE`): `""`
pub fn format_battery_power_mw(rate_mw: i32, charging: bool, discharging: bool) -> String {
    if rate_mw == 0 || rate_mw == BATTERY_UNKNOWN_RATE {
        return String::new();
    }
    let abs_watts = (rate_mw as i64).abs() as f64 / 1000.0;
    if abs_watts < 0.05 {
        return String::new();
    }
    if discharging && !charging {
        format!("-{:.1} W", abs_watts)
    } else if charging && !discharging {
        format!("+{:.1} W", abs_watts)
    } else if rate_mw < 0 {
        format!("-{:.1} W", abs_watts)
    } else {
        format!("+{:.1} W", abs_watts)
    }
}

#[cfg(windows)]
fn read_cached_battery_health_text() -> String {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    const HEALTH_CACHE_TTL: Duration = Duration::from_secs(60);
    static HEALTH_CACHE: Mutex<Option<(Instant, String)>> = Mutex::new(None);

    if let Ok(guard) = HEALTH_CACHE.lock() {
        if let Some((ts, ref cached)) = *guard {
            if ts.elapsed() < HEALTH_CACHE_TTL {
                return cached.clone();
            }
        }
    }

    let health = format_battery_health(librazer::battery::read_battery_health());
    if !health.is_empty() {
        if let Ok(mut guard) = HEALTH_CACHE.lock() {
            *guard = Some((Instant::now(), health.clone()));
        }
    }
    health
}

/// Reads live battery charge percentage, charging/draining wattage, and battery health from Windows
/// ACPI via `CallNtPowerInformation(SystemBatteryState)` and `librazer::battery::read_battery_health`
/// (zero USB HID traffic).
#[cfg(windows)]
pub fn read_battery_telemetry() -> BatteryTelemetry {
    use std::mem::{size_of, zeroed};
    use std::ptr;
    use windows_sys::Win32::System::Power::{
        CallNtPowerInformation, SystemBatteryState, SYSTEM_BATTERY_STATE,
    };

    unsafe {
        let mut state: SYSTEM_BATTERY_STATE = zeroed();
        let status = CallNtPowerInformation(
            SystemBatteryState,
            ptr::null(),
            0,
            (&mut state as *mut SYSTEM_BATTERY_STATE).cast(),
            size_of::<SYSTEM_BATTERY_STATE>() as u32,
        );
        if status != 0 || state.BatteryPresent == 0 {
            return BatteryTelemetry::default();
        }
        BatteryTelemetry {
            power_text: format_battery_power_mw(
                state.Rate as i32,
                state.Charging != 0,
                state.Discharging != 0,
            ),
            charge_percent: compute_battery_percent(state.RemainingCapacity, state.MaxCapacity),
            health_text: read_cached_battery_health_text(),
        }
    }
}

#[cfg(not(windows))]
pub fn read_battery_telemetry() -> BatteryTelemetry {
    BatteryTelemetry::default()
}
