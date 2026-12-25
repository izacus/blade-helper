use bladehelper_win::battery_power::{
    compute_battery_percent, format_battery_health, format_battery_power_mw, BATTERY_UNKNOWN_RATE,
};
use librazer::battery::{BatteryHealth, CapacityUnit};

#[test]
fn test_format_battery_power_charging_and_discharging() {
    assert_eq!(format_battery_power_mw(28450, true, false), "+28.4 W");
    assert_eq!(format_battery_power_mw(-11260, false, true), "-11.3 W");
    // Some ACPI firmwares report positive rate even while discharging
    assert_eq!(format_battery_power_mw(14500, false, true), "-14.5 W");
    // Unknown / zero / tiny rate returns empty string
    assert_eq!(format_battery_power_mw(0, false, false), "");
    assert_eq!(
        format_battery_power_mw(BATTERY_UNKNOWN_RATE, false, true),
        ""
    );
    assert_eq!(format_battery_power_mw(10, true, false), "");
}

#[test]
fn test_compute_battery_percent() {
    assert_eq!(compute_battery_percent(0, 0), None);
    assert_eq!(compute_battery_percent(u32::MAX, 100), None);
    assert_eq!(compute_battery_percent(50, u32::MAX), None);
    assert_eq!(compute_battery_percent(0, 72000), Some(0));
    assert_eq!(compute_battery_percent(36000, 72000), Some(50));
    assert_eq!(compute_battery_percent(57600, 72000), Some(80));
    // Clamps above 100% if firmware reports remaining > max
    assert_eq!(compute_battery_percent(75000, 72000), Some(100));
}

#[test]
fn test_format_battery_health() {
    assert_eq!(format_battery_health(None), "");
    let fresh = BatteryHealth::from_capacities(72400, 72000, CapacityUnit::MilliwattHours, None);
    assert_eq!(
        format_battery_health(fresh),
        "Battery health: 100.0% (72.4 / 72.0 Wh)"
    );
    let worn = BatteryHealth::from_capacities(68976, 72000, CapacityUnit::MilliwattHours, None);
    assert_eq!(
        format_battery_health(worn),
        "Battery health: 95.8% (69.0 / 72.0 Wh)"
    );
    let rel = BatteryHealth::from_capacities(92, 100, CapacityUnit::Relative, None);
    assert_eq!(format_battery_health(rel), "Battery health: 92.0%");
}
