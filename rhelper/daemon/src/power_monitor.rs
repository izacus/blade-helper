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

/// Returns `true` if a Windows power broadcast event should trigger an EC power-source check.
///
/// Explicitly ignores `PBT_APMSUSPEND` so we never wake USB right as the system enters sleep.
pub fn should_trigger_power_check(event_type: u32) -> bool {
    matches!(
        event_type,
        PBT_POWERSETTINGCHANGE | PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MonitorSignal {
    PowerEvent,
    Shutdown,
}

/// Event-driven power-source monitor.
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
    /// Starts monitoring power-source changes and invokes `on_check` once on startup and
    /// whenever a power-source transition or resume-from-sleep occurs.
    pub fn start<F>(shutdown: Arc<AtomicBool>, fallback_poll_ms: u64, on_check: F) -> Self
    where
        F: Fn() + Send + 'static,
    {
        #[cfg(windows)]
        {
            let (tx, rx) = mpsc::channel::<MonitorSignal>();
            match win::register_notifications(tx.clone()) {
                Ok(guard) => {
                    info!(
                        "Power monitor active (event-driven via GUID_ACDC_POWER_SOURCE; zero idle polling)"
                    );
                    let worker = thread::spawn(move || {
                        // Initial check on startup
                        on_check();
                        while let Ok(sig) = rx.recv() {
                            match sig {
                                MonitorSignal::Shutdown => break,
                                MonitorSignal::PowerEvent => {
                                    // Brief coalesce window: OS may fire multiple power events
                                    // back-to-back and EC takes ~100ms to settle 0x078c
                                    thread::sleep(Duration::from_millis(250));
                                    let mut stop = false;
                                    while let Ok(extra) = rx.try_recv() {
                                        if extra == MonitorSignal::Shutdown {
                                            stop = true;
                                            break;
                                        }
                                    }
                                    if stop || shutdown.load(Ordering::Relaxed) {
                                        break;
                                    }
                                    debug!("Power event received; checking EC power source");
                                    on_check();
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
                on_check();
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
    use super::{should_trigger_power_check, MonitorSignal};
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
        if !context.is_null() && should_trigger_power_check(event_type) {
            let tx = &*(context as *const Sender<MonitorSignal>);
            let _ = tx.send(MonitorSignal::PowerEvent);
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
