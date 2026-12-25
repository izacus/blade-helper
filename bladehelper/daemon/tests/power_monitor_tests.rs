#[cfg(windows)]
use bladehelper_daemon::power_monitor::PowerMonitor;
use bladehelper_daemon::power_monitor::{
    classify_power_event, PowerEventKind, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND,
    PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE,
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

    shutdown.store(true, Ordering::SeqCst);
    monitor.stop();
}
