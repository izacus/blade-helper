use rhelper_daemon::power_monitor::{
    should_trigger_power_check, PowerMonitor, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND,
    PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[test]
fn test_should_trigger_power_check_filters_events() {
    assert!(should_trigger_power_check(PBT_POWERSETTINGCHANGE));
    assert!(should_trigger_power_check(PBT_APMRESUMEAUTOMATIC));
    assert!(should_trigger_power_check(PBT_APMRESUMESUSPEND));
    // Must not wake USB when entering suspend
    assert!(!should_trigger_power_check(PBT_APMSUSPEND));
    assert!(!should_trigger_power_check(0));
}

#[cfg(windows)]
#[test]
fn test_windows_power_monitor_registers_event_driven_and_stops_cleanly() {
    let shutdown = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_cb = calls.clone();

    let monitor = PowerMonitor::start(shutdown.clone(), 2000, move || {
        calls_cb.fetch_add(1, Ordering::SeqCst);
    });

    assert!(
        monitor.is_event_driven(),
        "Windows power monitor should use event-driven GUID_ACDC_POWER_SOURCE notifications"
    );

    // Wait briefly for the initial startup check to run
    std::thread::sleep(Duration::from_millis(100));
    assert!(calls.load(Ordering::SeqCst) >= 1);

    shutdown.store(true, Ordering::SeqCst);
    monitor.stop();
}
