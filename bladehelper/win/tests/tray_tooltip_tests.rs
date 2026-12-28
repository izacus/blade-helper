use bladehelper_win::tray::format_tray_tooltip;
use librazer::types::{PerfMode, PowerSource};

#[test]
fn test_tray_tooltip_formats_profile_and_charger_or_battery() {
    assert_eq!(
        format_tray_tooltip(Some(PerfMode::Performance), Some(PowerSource::UsbC(100))),
        "BladeHelper — Performance (USB-C 100W)"
    );
    assert_eq!(
        format_tray_tooltip(Some(PerfMode::Balanced), Some(PowerSource::Ac(200))),
        "BladeHelper — Balanced (AC 200W)"
    );
    assert_eq!(
        format_tray_tooltip(Some(PerfMode::BatterySaver), Some(PowerSource::Battery)),
        "BladeHelper — Battery Saver (On Battery)"
    );
    assert_eq!(
        format_tray_tooltip(Some(PerfMode::Custom), Some(PowerSource::Other(0x10))),
        "BladeHelper — Custom (Charger (0x10))"
    );
}

#[test]
fn test_tray_tooltip_handles_partial_and_missing_telemetry() {
    assert_eq!(
        format_tray_tooltip(Some(PerfMode::Silent), None),
        "BladeHelper — Silent"
    );
    assert_eq!(
        format_tray_tooltip(None, Some(PowerSource::Battery)),
        "BladeHelper — On Battery"
    );
    assert_eq!(
        format_tray_tooltip(None, None),
        "BladeHelper — Connecting..."
    );
}

#[test]
fn test_tray_tooltip_fits_windows_sztip_limit() {
    let tooltip = format_tray_tooltip(
        Some(PerfMode::BatteryBalanced),
        Some(PowerSource::Other(0xff)),
    );
    assert!(
        tooltip.encode_utf16().count() < 128,
        "Windows NOTIFYICONDATAW.szTip is capped at 128 UTF-16 code units"
    );
}
