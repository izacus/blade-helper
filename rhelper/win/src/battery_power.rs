/// Sentinel value returned by Windows ACPI when battery rate is unknown (`0x8000_0000`).
pub const BATTERY_UNKNOWN_RATE: i32 = i32::MIN;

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

/// Reads the live battery charging/draining power in watts from Windows ACPI via
/// `CallNtPowerInformation(SystemBatteryState)` (zero USB HID traffic).
#[cfg(windows)]
pub fn read_battery_power_text() -> String {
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
            return String::new();
        }
        format_battery_power_mw(
            state.Rate as i32,
            state.Charging != 0,
            state.Discharging != 0,
        )
    }
}

#[cfg(not(windows))]
pub fn read_battery_power_text() -> String {
    String::new()
}
