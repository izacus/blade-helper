use librazer::types::{LogoMode, PerfMode, PowerSource};
use rhelper_core::DaemonConfig;
use rhelper_daemon::controller::{lid_logo_action_for_transition, target_mode_for_transition};

#[test]
fn test_target_mode_for_transition() {
    let cfg = DaemonConfig {
        auto_switch_power_profile: true,
        ac_perf_mode: PerfMode::Performance,
        battery_perf_mode: PerfMode::BatterySaver,
        poll_interval_ms: 2000,
        disable_lid_logo_on_battery: false,
        saved_lid_logo_mode: None,
    };

    // Initial detection on battery -> BatterySaver
    assert_eq!(
        target_mode_for_transition(None, PowerSource::Battery, &cfg),
        Some(PerfMode::BatterySaver)
    );
    // Staying on battery -> no switch
    assert_eq!(
        target_mode_for_transition(Some(PowerSource::Battery), PowerSource::Battery, &cfg),
        None
    );
    // Battery -> USB-C -> Performance
    assert_eq!(
        target_mode_for_transition(Some(PowerSource::Battery), PowerSource::UsbC, &cfg),
        Some(PerfMode::Performance)
    );
    // USB-C -> Other AC adapter -> still AC, no switch
    assert_eq!(
        target_mode_for_transition(Some(PowerSource::UsbC), PowerSource::Other(0x01), &cfg),
        None
    );
    // AC -> Battery -> BatterySaver
    assert_eq!(
        target_mode_for_transition(Some(PowerSource::UsbC), PowerSource::Battery, &cfg),
        Some(PerfMode::BatterySaver)
    );

    // Disabled auto-switch -> never switches
    let disabled = DaemonConfig {
        auto_switch_power_profile: false,
        ..cfg
    };
    assert_eq!(
        target_mode_for_transition(Some(PowerSource::UsbC), PowerSource::Battery, &disabled),
        None
    );
}

#[test]
fn test_lid_logo_action_for_transition() {
    let mut cfg = DaemonConfig {
        disable_lid_logo_on_battery: true,
        saved_lid_logo_mode: None,
        ..DaemonConfig::default()
    };

    // AC -> Battery while Static: saves Static and sets Off
    let action = lid_logo_action_for_transition(
        Some(PowerSource::UsbC),
        PowerSource::Battery,
        Some(LogoMode::Static),
        &cfg,
    )
    .unwrap();
    assert_eq!(action.set_mode, Some(LogoMode::Off));
    assert_eq!(action.next_saved_mode, Some(LogoMode::Static));
    cfg.saved_lid_logo_mode = action.next_saved_mode;

    // Staying on battery -> no action
    assert_eq!(
        lid_logo_action_for_transition(
            Some(PowerSource::Battery),
            PowerSource::Battery,
            Some(LogoMode::Off),
            &cfg,
        ),
        None
    );

    // Battery -> AC: restores Static and clears saved mode
    let restore = lid_logo_action_for_transition(
        Some(PowerSource::Battery),
        PowerSource::UsbC,
        Some(LogoMode::Off),
        &cfg,
    )
    .unwrap();
    assert_eq!(restore.set_mode, Some(LogoMode::Static));
    assert_eq!(restore.next_saved_mode, None);

    // AC -> Battery when already Off: saves Off, no redundant EC write
    cfg.saved_lid_logo_mode = None;
    let already_off = lid_logo_action_for_transition(
        Some(PowerSource::UsbC),
        PowerSource::Battery,
        Some(LogoMode::Off),
        &cfg,
    )
    .unwrap();
    assert_eq!(already_off.set_mode, None);
    assert_eq!(already_off.next_saved_mode, Some(LogoMode::Off));

    // Feature disabled -> no action
    cfg.disable_lid_logo_on_battery = false;
    assert_eq!(
        lid_logo_action_for_transition(
            Some(PowerSource::UsbC),
            PowerSource::Battery,
            Some(LogoMode::Breathing),
            &cfg,
        ),
        None
    );
}
