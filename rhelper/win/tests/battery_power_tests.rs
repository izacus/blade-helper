use rhelper_win::battery_power::{format_battery_power_mw, BATTERY_UNKNOWN_RATE};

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
