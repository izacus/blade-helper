#[cfg(windows)]
use bladehelper_daemon::power_monitor::PowerMonitor;
use bladehelper_daemon::power_monitor::{
    classify_power_event, should_arm_followup_check, PowerEventFilter, PowerEventKind,
    DISPLAY_STATE_DIMMED, DISPLAY_STATE_OFF, DISPLAY_STATE_ON, LID_STATE_CLOSED, LID_STATE_OPEN,
    PBT_APMPOWERSTATUSCHANGE, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND,
    PBT_POWERSETTINGCHANGE, RECONFIGURE_FOLLOWUP_DELAY_MS,
};
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::time::Duration;

#[test]
fn test_classify_power_event_filters_and_distinguishes_resume() {
    assert_eq!(
        classify_power_event(PBT_POWERSETTINGCHANGE),
        Some(PowerEventKind::PowerSourceChanged)
    );
    assert_eq!(
        classify_power_event(PBT_APMPOWERSTATUSCHANGE),
        Some(PowerEventKind::PowerReconfigured)
    );
    assert_eq!(
        classify_power_event(PBT_APMRESUMEAUTOMATIC),
        Some(PowerEventKind::SystemResumed)
    );
    assert_eq!(
        classify_power_event(PBT_APMRESUMESUSPEND),
        Some(PowerEventKind::SystemResumed)
    );
    // Must not wake USB when entering suspend/hibernate
    assert_eq!(classify_power_event(PBT_APMSUSPEND), None);
    assert_eq!(classify_power_event(0), None);
}

#[test]
fn test_power_event_filter_handles_reconfiguration_and_power_scheme_events() {
    let mut filter = PowerEventFilter::new();

    // Initial GUID_POWERSCHEME_PERSONALITY callback on registration is ignored
    assert_eq!(filter.on_power_scheme_change(), None);
    // Subsequent scheme resets (e.g. GPU driver on eGPU attach) emit PowerReconfigured
    assert_eq!(
        filter.on_power_scheme_change(),
        Some(PowerEventKind::PowerReconfigured)
    );
    // PBT_APMPOWERSTATUSCHANGE and direct reconfiguration triggers emit PowerReconfigured
    assert_eq!(
        filter.on_raw_event(PBT_APMPOWERSTATUSCHANGE),
        Some(PowerEventKind::PowerReconfigured)
    );
    assert_eq!(
        filter.on_power_reconfigured(),
        Some(PowerEventKind::PowerReconfigured)
    );

    // All reconfiguration triggers are suppressed while suspended in S0 sleep
    assert_eq!(filter.on_raw_event(PBT_APMSUSPEND), None);
    assert_eq!(filter.on_power_reconfigured(), None);
    assert_eq!(filter.on_power_scheme_change(), None);
    assert_eq!(filter.on_raw_event(PBT_APMPOWERSTATUSCHANGE), None);

    // Resume re-enables them cleanly
    assert_eq!(
        filter.on_raw_event(PBT_APMRESUMEAUTOMATIC),
        Some(PowerEventKind::SystemResumed)
    );
    assert_eq!(
        filter.on_power_reconfigured(),
        Some(PowerEventKind::PowerReconfigured)
    );
}

#[test]
fn test_power_event_filter_suppresses_ac_battery_events_during_s0_sleep() {
    let mut filter = PowerEventFilter::new();
    assert!(!filter.is_suspended());

    // Normal awake state dispatches AC/Battery transitions
    assert_eq!(
        filter.on_raw_event(PBT_POWERSETTINGCHANGE),
        Some(PowerEventKind::PowerSourceChanged)
    );

    // Entering S0 Modern Standby / sleep suppresses subsequent power-source events
    assert_eq!(filter.on_raw_event(PBT_APMSUSPEND), None);
    assert!(filter.is_suspended());
    assert_eq!(filter.on_raw_event(PBT_POWERSETTINGCHANGE), None);
    assert_eq!(filter.on_raw_event(PBT_POWERSETTINGCHANGE), None);

    // Waking clears suspended state and emits SystemResumed so daemon reconciles EC state
    assert_eq!(
        filter.on_raw_event(PBT_APMRESUMEAUTOMATIC),
        Some(PowerEventKind::SystemResumed)
    );
    assert!(!filter.is_suspended());

    // After wake, AC/Battery transitions work normally again
    assert_eq!(
        filter.on_raw_event(PBT_POWERSETTINGCHANGE),
        Some(PowerEventKind::PowerSourceChanged)
    );

    // Same behavior for user-triggered resume (PBT_APMRESUMESUSPEND)
    assert_eq!(filter.on_raw_event(PBT_APMSUSPEND), None);
    assert_eq!(filter.on_raw_event(PBT_POWERSETTINGCHANGE), None);
    assert_eq!(
        filter.on_raw_event(PBT_APMRESUMESUSPEND),
        Some(PowerEventKind::SystemResumed)
    );
    assert!(!filter.is_suspended());
}

#[test]
fn test_power_event_filter_tracks_modern_standby_display_wake_and_closed_lid_burst() {
    let mut filter = PowerEventFilter::new();

    // Initial startup callback with display already ON must not emit a spurious resume
    assert_eq!(filter.on_display_state(DISPLAY_STATE_ON), None);
    assert!(!filter.is_display_off());

    // Display dim is ignored
    assert_eq!(filter.on_display_state(DISPLAY_STATE_DIMMED), None);
    assert!(!filter.is_display_off());

    // AC Modern Standby (506/507) without PBT_APMSUSPEND: Off -> On emits DisplayResumed
    assert_eq!(filter.on_display_state(DISPLAY_STATE_OFF), None);
    assert!(filter.is_display_off());
    assert_eq!(
        filter.on_display_state(DISPLAY_STATE_ON),
        Some(PowerEventKind::DisplayResumed)
    );
    assert!(!filter.is_display_off());

    // Closed-lid AC/DC Display Burst scenario:
    // 1. Lid closed -> display Off
    assert_eq!(filter.on_display_state(DISPLAY_STATE_OFF), None);
    // 2. Enters deep S0 sleep
    assert_eq!(filter.on_raw_event(PBT_APMSUSPEND), None);
    // 3. Charger plugged in while lid still closed -> PBT_APMRESUMEAUTOMATIC fires, display stays Off
    assert_eq!(
        filter.on_raw_event(PBT_APMRESUMEAUTOMATIC),
        Some(PowerEventKind::SystemResumed)
    );
    assert!(filter.is_display_off());
    // 4. Later, user opens lid -> display turns On without a second PBT_APMRESUMEAUTOMATIC
    assert_eq!(
        filter.on_display_state(DISPLAY_STATE_ON),
        Some(PowerEventKind::DisplayResumed)
    );
    assert!(!filter.is_display_off());
}

#[test]
fn test_power_event_filter_tracks_lid_open_transitions() {
    let mut filter = PowerEventFilter::new();
    assert!(!filter.is_lid_closed());

    // Initial registration callback when lid is already open must not emit LidOpened
    assert_eq!(filter.on_lid_state(LID_STATE_OPEN), None);
    assert!(!filter.is_lid_closed());

    // Clamshell close -> open while awake (external monitors active) emits LidOpened
    assert_eq!(filter.on_lid_state(LID_STATE_CLOSED), None);
    assert!(filter.is_lid_closed());
    assert_eq!(
        filter.on_lid_state(LID_STATE_OPEN),
        Some(PowerEventKind::LidOpened)
    );
    assert!(!filter.is_lid_closed());

    // Lid events while suspended in S0 sleep are suppressed
    assert_eq!(filter.on_raw_event(PBT_APMSUSPEND), None);
    assert_eq!(filter.on_lid_state(LID_STATE_CLOSED), None);
    assert_eq!(filter.on_lid_state(LID_STATE_OPEN), None);

    // After wake, lid transitions work again
    assert_eq!(
        filter.on_raw_event(PBT_APMRESUMEAUTOMATIC),
        Some(PowerEventKind::SystemResumed)
    );
    assert_eq!(filter.on_lid_state(LID_STATE_CLOSED), None);
    assert_eq!(
        filter.on_lid_state(LID_STATE_OPEN),
        Some(PowerEventKind::LidOpened)
    );
}

#[test]
fn test_should_arm_followup_check_only_for_power_events() {
    assert!(should_arm_followup_check(PowerEventKind::PowerReconfigured));
    assert!(should_arm_followup_check(
        PowerEventKind::PowerSourceChanged
    ));
    assert!(!should_arm_followup_check(PowerEventKind::SystemSuspended));
    assert!(!should_arm_followup_check(PowerEventKind::SystemResumed));
    assert!(!should_arm_followup_check(PowerEventKind::DisplayResumed));
    assert!(!should_arm_followup_check(PowerEventKind::LidOpened));
}

#[cfg(windows)]
#[test]
fn test_windows_power_monitor_registers_event_driven_and_stops_cleanly() {
    let shutdown = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_cb = calls.clone();

    let monitor = PowerMonitor::start(shutdown.clone(), 2000, move |_kind| {
        calls_cb.fetch_add(1, Ordering::SeqCst);
    });

    assert!(
        monitor.is_event_driven(),
        "Windows power monitor should use event-driven GUID_ACDC_POWER_SOURCE notifications"
    );

    // Wait briefly for the initial Windows GUID_ACDC_POWER_SOURCE callback + 250ms coalesce
    std::thread::sleep(Duration::from_millis(450));
    assert!(calls.load(Ordering::SeqCst) >= 1);

    // Injecting an external reconfiguration burst (e.g. PBT_APMPOWERSTATUSCHANGE) coalesces into one dispatch
    let before = calls.load(Ordering::SeqCst);
    let trigger = monitor.reconfigure_trigger();
    trigger.notify();
    trigger.notify();
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(calls.load(Ordering::SeqCst), before + 1);

    // Single delayed follow-up verification fires once after RECONFIGURE_FOLLOWUP_DELAY_MS
    // (catching late USB-C PD / DP Alt-Mode EC resets) and does not re-arm itself.
    std::thread::sleep(Duration::from_millis(RECONFIGURE_FOLLOWUP_DELAY_MS + 300));
    assert_eq!(calls.load(Ordering::SeqCst), before + 2);

    shutdown.store(true, Ordering::SeqCst);
    monitor.stop();
}
