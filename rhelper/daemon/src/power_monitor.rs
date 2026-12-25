use log::{debug, info, warn};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Windows power broadcast event constants (safe to test on all platforms).
pub const PBT_APMSUSPEND: u32 = 0x0004;
pub const PBT_APMRESUMESUSPEND: u32 = 0x0007;
pub const PBT_APMRESUMEAUTOMATIC: u32 = 0x0012;
pub const PBT_POWERSETTINGCHANGE: u32 = 0x8013;

/// Kind of OS power event delivered to the daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEventKind {
    /// AC ↔ Battery power source changed.
    PowerSourceChanged,
    /// System resumed from sleep, Modern Standby, or hibernate.
    SystemResumed,
}

/// Classifies a Windows power broadcast event into a [`PowerEventKind`].
///
/// Explicitly ignores `PBT_APMSUSPEND` so we never wake USB right as the system enters sleep.
pub fn classify_power_event(event_type: u32) -> Option<PowerEventKind> {
    match event_type {
        PBT_POWERSETTINGCHANGE => Some(PowerEventKind::PowerSourceChanged),
        PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => Some(PowerEventKind::SystemResumed),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MonitorSignal {
    Event(PowerEventKind),
    Shutdown,
}

/// Event-driven power-source & suspend/hibernate/resume monitor.
///
/// On Windows, registers for `GUID_ACDC_POWER_SOURCE` and suspend/resume callbacks via
/// `PowerSettingRegisterNotification` / `PowerRegisterSuspendResumeNotification`, resulting
/// in **zero** idle USB HID polling. Falls back to periodic polling only if OS registration
/// fails or on non-Windows platforms.
pub struct PowerMonitor {
    event_driven: bool,
    tx: Option<mpsc::Sender<MonitorSignal>>,
    worker: Option<JoinHandle<()>>,
    #[cfg(windows)]
    win_handles: Option<win::RegistrationGuard>,
}

impl PowerMonitor {
    /// Starts monitoring power-source and sleep/hibernate resume events.
    ///
    /// Invokes `on_event(PowerEventKind::PowerSourceChanged)` once on startup and on every
    /// AC ↔ Battery change, and `on_event(PowerEventKind::SystemResumed)` after waking from
    /// sleep, Modern Standby, or hibernate so EC states and USB handles are cleanly restored.
    pub fn start<F>(shutdown: Arc<AtomicBool>, fallback_poll_ms: u64, on_event: F) -> Self
    where
        F: Fn(PowerEventKind) + Send + 'static,
    {
        #[cfg(windows)]
        {
            let (tx, rx) = mpsc::channel::<MonitorSignal>();
            match win::register_notifications(tx.clone()) {
                Ok(guard) => {
                    info!(
                        "Power monitor active (event-driven via GUID_ACDC_POWER_SOURCE + suspend/resume; zero idle polling)"
                    );
                    let worker = thread::spawn(move || {
                        // Initial check on startup
                        on_event(PowerEventKind::PowerSourceChanged);
                        while let Ok(sig) = rx.recv() {
                            match sig {
                                MonitorSignal::Shutdown => break,
                                MonitorSignal::Event(mut kind) => {
                                    // Coalesce burst events; give USB/EC extra time to settle after resume/hibernate
                                    let settle_ms = match kind {
                                        PowerEventKind::SystemResumed => 1000,
                                        PowerEventKind::PowerSourceChanged => 250,
                                    };
                                    thread::sleep(Duration::from_millis(settle_ms));
                                    let mut stop = false;
                                    while let Ok(extra) = rx.try_recv() {
                                        match extra {
                                            MonitorSignal::Shutdown => {
                                                stop = true;
                                                break;
                                            }
                                            MonitorSignal::Event(PowerEventKind::SystemResumed) => {
                                                // Promote to SystemResumed if resume arrived in the same burst
                                                kind = PowerEventKind::SystemResumed;
                                            }
                                            MonitorSignal::Event(
                                                PowerEventKind::PowerSourceChanged,
                                            ) => {}
                                        }
                                    }
                                    if stop || shutdown.load(Ordering::Relaxed) {
                                        break;
                                    }
                                    debug!("Dispatching power event: {:?}", kind);
                                    on_event(kind);
                                }
                            }
                        }
                    });
                    return Self {
                        event_driven: true,
                        tx: Some(tx),
                        worker: Some(worker),
                        win_handles: Some(guard),
                    };
                }
                Err(e) => {
                    warn!(
                        "Failed to register Windows power notifications ({}); falling back to {}ms polling",
                        e, fallback_poll_ms
                    );
                }
            }
        }

        // Fallback periodic polling (non-Windows or if Windows registration failed)
        let poll_ms = fallback_poll_ms.max(500);
        let worker = thread::spawn(move || {
            while !shutdown.load(Ordering::Relaxed) {
                on_event(PowerEventKind::PowerSourceChanged);
                thread::sleep(Duration::from_millis(poll_ms));
            }
        });

        Self {
            event_driven: false,
            tx: None,
            worker: Some(worker),
            #[cfg(windows)]
            win_handles: None,
        }
    }

    /// Returns `true` if using OS event-driven notifications (zero idle polling).
    pub fn is_event_driven(&self) -> bool {
        self.event_driven
    }

    /// Unregisters OS callbacks and waits for the background monitor thread to exit.
    pub fn stop(mut self) {
        #[cfg(windows)]
        {
            self.win_handles.take();
        }
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(MonitorSignal::Shutdown);
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PowerMonitor {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            self.win_handles.take();
        }
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(MonitorSignal::Shutdown);
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(windows)]
mod win {
    use super::{classify_power_event, MonitorSignal};
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::mpsc::Sender;
    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
    use windows_sys::Win32::System::Power::{
        PowerRegisterSuspendResumeNotification, PowerSettingRegisterNotification,
        PowerSettingUnregisterNotification, PowerUnregisterSuspendResumeNotification,
        DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, HPOWERNOTIFY,
    };
    use windows_sys::Win32::System::SystemServices::GUID_ACDC_POWER_SOURCE;
    use windows_sys::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_CALLBACK;

    pub struct RegistrationGuard {
        power_handle: HPOWERNOTIFY,
        suspend_handle: HPOWERNOTIFY,
        // Boxed sender kept alive until handles are unregistered in Drop
        _ctx: *mut Sender<MonitorSignal>,
    }

    // RegistrationGuard is only moved to the owning PowerMonitor thread and dropped once.
    unsafe impl Send for RegistrationGuard {}

    impl Drop for RegistrationGuard {
        fn drop(&mut self) {
            unsafe {
                if self.power_handle != 0 {
                    PowerSettingUnregisterNotification(self.power_handle);
                    self.power_handle = 0;
                }
                if self.suspend_handle != 0 {
                    PowerUnregisterSuspendResumeNotification(self.suspend_handle);
                    self.suspend_handle = 0;
                }
                if !self._ctx.is_null() {
                    drop(Box::from_raw(self._ctx));
                    self._ctx = ptr::null_mut();
                }
            }
        }
    }

    unsafe extern "system" fn power_callback(
        context: *const c_void,
        event_type: u32,
        _setting: *const c_void,
    ) -> u32 {
        if !context.is_null() {
            if let Some(kind) = classify_power_event(event_type) {
                let tx = &*(context as *const Sender<MonitorSignal>);
                let _ = tx.send(MonitorSignal::Event(kind));
            }
        }
        ERROR_SUCCESS
    }

    pub fn register_notifications(
        tx: Sender<MonitorSignal>,
    ) -> Result<RegistrationGuard, std::io::Error> {
        let ctx_ptr = Box::into_raw(Box::new(tx));
        let mut params = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(power_callback),
            Context: ctx_ptr.cast(),
        };

        let mut power_handle: HPOWERNOTIFY = 0;
        let status = unsafe {
            PowerSettingRegisterNotification(
                &GUID_ACDC_POWER_SOURCE,
                DEVICE_NOTIFY_CALLBACK,
                (&mut params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast(),
                &mut power_handle as *mut HPOWERNOTIFY as *mut HANDLE,
            )
        };
        if status != ERROR_SUCCESS {
            unsafe {
                drop(Box::from_raw(ctx_ptr));
            }
            return Err(std::io::Error::from_raw_os_error(status as i32));
        }

        let mut suspend_handle: HPOWERNOTIFY = 0;
        let suspend_status = unsafe {
            PowerRegisterSuspendResumeNotification(
                DEVICE_NOTIFY_CALLBACK,
                (&mut params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast(),
                &mut suspend_handle as *mut HPOWERNOTIFY as *mut HANDLE,
            )
        };
        if suspend_status != ERROR_SUCCESS {
            // Non-fatal: GUID_ACDC_POWER_SOURCE still works even if suspend registration fails
            suspend_handle = 0;
        }

        Ok(RegistrationGuard {
            power_handle,
            suspend_handle,
            _ctx: ctx_ptr,
        })
    }
}
