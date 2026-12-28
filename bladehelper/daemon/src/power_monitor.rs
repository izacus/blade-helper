#[cfg(windows)]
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

/// Windows console display state values delivered with `GUID_CONSOLE_DISPLAY_STATE`.
pub const DISPLAY_STATE_OFF: u32 = 0;
pub const DISPLAY_STATE_ON: u32 = 1;
pub const DISPLAY_STATE_DIMMED: u32 = 2;

/// Kind of OS power event delivered to the daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEventKind {
    /// AC ↔ Battery power source changed.
    PowerSourceChanged,
    /// System entering sleep, Modern Standby (S0), or hibernate — release USB handle & go inert.
    SystemSuspended,
    /// System resumed from sleep, Modern Standby, or hibernate.
    SystemResumed,
    /// Console display turned back on after being off (catches Modern Standby `506`/`507`
    /// and lid-open cycles on AC where Windows does not fire `PBT_APMRESUMEAUTOMATIC`).
    DisplayResumed,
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

/// Stateful filter that suppresses `PBT_POWERSETTINGCHANGE` (AC ↔ Battery) notifications
/// while the system is suspended in S0 Modern Standby / sleep, preventing unnecessary USB
/// HID wakeups or lighting/profile changes while asleep. On wake (`PBT_APMRESUMEAUTOMATIC`
/// / `PBT_APMRESUMESUSPEND`), clears the suspended flag and emits `SystemResumed` so the
/// daemon reconciles all EC states for the current power source. Also tracks
/// `GUID_CONSOLE_DISPLAY_STATE` (`Off` → `On`) to catch Modern Standby (`506`/`507`) and
/// lid-open wakes on AC where Windows does not emit `PBT_APMRESUMEAUTOMATIC`.
#[derive(Debug, Default)]
pub struct PowerEventFilter {
    suspended: bool,
    display_off: bool,
}

impl PowerEventFilter {
    pub const fn new() -> Self {
        Self {
            suspended: false,
            display_off: false,
        }
    }

    pub const fn is_suspended(&self) -> bool {
        self.suspended
    }

    pub const fn is_display_off(&self) -> bool {
        self.display_off
    }

    /// Processes a raw Windows `PBT_*` power broadcast event (suspend/resume or
    /// `GUID_ACDC_POWER_SOURCE`) and returns whether the daemon should dispatch an event now.
    pub fn on_raw_event(&mut self, event_type: u32) -> Option<PowerEventKind> {
        match event_type {
            PBT_APMSUSPEND => {
                self.suspended = true;
                None
            }
            PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
                self.suspended = false;
                // Keep `display_off` tracking the real console display state: during a closed-lid
                // AC/DC Display Burst wake, the display stays off and only turns on later when the
                // lid is opened (without another PBT_APMRESUMEAUTOMATIC). If the display does turn
                // on immediately on wake, the 1000ms SystemResumed coalesce window merges them.
                Some(PowerEventKind::SystemResumed)
            }
            PBT_POWERSETTINGCHANGE => {
                if self.suspended {
                    None
                } else {
                    Some(PowerEventKind::PowerSourceChanged)
                }
            }
            _ => None,
        }
    }

    /// Processes a `GUID_CONSOLE_DISPLAY_STATE` payload (`0` = Off, `1` = On, `2` = Dimmed).
    ///
    /// Emits `DisplayResumed` only on an `Off` → `On` transition while not suspended (never
    /// on the initial registration callback when the display is already on, and never while
    /// turning off or dimmed).
    pub fn on_display_state(&mut self, state: u32) -> Option<PowerEventKind> {
        match state {
            DISPLAY_STATE_OFF => {
                self.display_off = true;
                None
            }
            DISPLAY_STATE_ON => {
                let was_off = self.display_off;
                self.display_off = false;
                if was_off && !self.suspended {
                    Some(PowerEventKind::DisplayResumed)
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MonitorSignal {
    #[cfg_attr(not(windows), allow(dead_code))]
    Event(PowerEventKind),
    #[cfg_attr(not(windows), allow(dead_code))]
    Suspended,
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
                        "Power monitor active (event-driven via GUID_ACDC_POWER_SOURCE + GUID_CONSOLE_DISPLAY_STATE + suspend/resume; zero idle polling)"
                    );
                    let worker = thread::spawn(move || {
                        while let Ok(sig) = rx.recv() {
                            match sig {
                                MonitorSignal::Shutdown => break,
                                MonitorSignal::Suspended => {
                                    debug!("System entering suspend/S0 sleep; placing daemon into inert standby until resume");
                                    on_event(PowerEventKind::SystemSuspended);
                                }
                                MonitorSignal::Event(mut kind) => {
                                    // Interruptible coalesce window: give USB/EC extra time to settle after resume/hibernate
                                    let mut deadline = std::time::Instant::now()
                                        + Duration::from_millis(match kind {
                                            PowerEventKind::SystemResumed => 1000,
                                            PowerEventKind::DisplayResumed => 500,
                                            PowerEventKind::PowerSourceChanged => 250,
                                            PowerEventKind::SystemSuspended => 0,
                                        });
                                    let mut stop = false;
                                    let mut canceled_by_suspend = false;
                                    loop {
                                        let now = std::time::Instant::now();
                                        if now >= deadline {
                                            break;
                                        }
                                        match rx.recv_timeout(deadline - now) {
                                            Ok(MonitorSignal::Shutdown) => {
                                                stop = true;
                                                break;
                                            }
                                            Ok(MonitorSignal::Suspended)
                                            | Ok(MonitorSignal::Event(
                                                PowerEventKind::SystemSuspended,
                                            )) => {
                                                debug!("System entered suspend during coalesce window; canceling pending {:?}", kind);
                                                canceled_by_suspend = true;
                                                break;
                                            }
                                            Ok(MonitorSignal::Event(
                                                PowerEventKind::SystemResumed,
                                            )) => {
                                                if kind != PowerEventKind::SystemResumed {
                                                    kind = PowerEventKind::SystemResumed;
                                                    deadline = std::time::Instant::now()
                                                        + Duration::from_millis(1000);
                                                }
                                            }
                                            Ok(MonitorSignal::Event(
                                                PowerEventKind::DisplayResumed,
                                            )) => {
                                                if kind == PowerEventKind::PowerSourceChanged {
                                                    kind = PowerEventKind::DisplayResumed;
                                                    deadline = std::time::Instant::now()
                                                        + Duration::from_millis(500);
                                                }
                                            }
                                            Ok(MonitorSignal::Event(
                                                PowerEventKind::PowerSourceChanged,
                                            )) => {}
                                            Err(mpsc::RecvTimeoutError::Timeout) => break,
                                            Err(mpsc::RecvTimeoutError::Disconnected) => {
                                                stop = true;
                                                break;
                                            }
                                        }
                                    }
                                    if stop || shutdown.load(Ordering::Relaxed) {
                                        break;
                                    }
                                    if canceled_by_suspend {
                                        on_event(PowerEventKind::SystemSuspended);
                                        continue;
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
    use super::{MonitorSignal, PowerEventFilter, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE};
    use log::warn;
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::mpsc::Sender;
    use std::sync::Mutex;
    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
    use windows_sys::Win32::System::Power::{
        PowerRegisterSuspendResumeNotification, PowerSettingRegisterNotification,
        PowerSettingUnregisterNotification, PowerUnregisterSuspendResumeNotification,
        DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, HPOWERNOTIFY, POWERBROADCAST_SETTING,
    };
    use windows_sys::Win32::System::SystemServices::{
        GUID_ACDC_POWER_SOURCE, GUID_CONSOLE_DISPLAY_STATE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_CALLBACK;

    struct CallbackState {
        tx: Sender<MonitorSignal>,
        filter: PowerEventFilter,
    }

    pub struct RegistrationGuard {
        power_handle: HPOWERNOTIFY,
        display_handle: HPOWERNOTIFY,
        suspend_handle: HPOWERNOTIFY,
        // Heap-allocated parameter block kept alive across the entire registration
        _params: Box<DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS>,
        // Mutex-wrapped state is Sync so concurrent OS thread-pool callbacks are sound
        _ctx: *mut Mutex<CallbackState>,
    }

    // RegistrationGuard is only moved to the owning PowerMonitor thread and dropped once.
    unsafe impl Send for RegistrationGuard {}

    impl Drop for RegistrationGuard {
        fn drop(&mut self) {
            let mut all_unregistered = true;
            unsafe {
                if self.power_handle != 0 {
                    if PowerSettingUnregisterNotification(self.power_handle) != ERROR_SUCCESS {
                        all_unregistered = false;
                    }
                    self.power_handle = 0;
                }
                if self.display_handle != 0 {
                    if PowerSettingUnregisterNotification(self.display_handle) != ERROR_SUCCESS {
                        all_unregistered = false;
                    }
                    self.display_handle = 0;
                }
                if self.suspend_handle != 0 {
                    if PowerUnregisterSuspendResumeNotification(self.suspend_handle)
                        != ERROR_SUCCESS
                    {
                        all_unregistered = false;
                    }
                    self.suspend_handle = 0;
                }
                // Only free context if all OS callbacks were successfully unregistered (avoids UAF)
                if all_unregistered && !self._ctx.is_null() {
                    drop(Box::from_raw(self._ctx));
                    self._ctx = ptr::null_mut();
                }
            }
        }
    }

    fn guid_eq(a: &GUID, b: &GUID) -> bool {
        a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
    }

    unsafe extern "system" fn power_callback(
        context: *const c_void,
        event_type: u32,
        setting: *const c_void,
    ) -> u32 {
        if !context.is_null() {
            let state_lock = &*(context as *const Mutex<CallbackState>);
            if let Ok(mut state) = state_lock.lock() {
                if event_type == PBT_APMSUSPEND {
                    let _ = state.filter.on_raw_event(event_type);
                    let _ = state.tx.send(MonitorSignal::Suspended);
                } else if event_type == PBT_POWERSETTINGCHANGE && !setting.is_null() {
                    let pbs = &*(setting as *const POWERBROADCAST_SETTING);
                    if guid_eq(&pbs.PowerSetting, &GUID_CONSOLE_DISPLAY_STATE) {
                        if pbs.DataLength >= std::mem::size_of::<u32>() as u32 {
                            let display_state =
                                ptr::read_unaligned(pbs.Data.as_ptr() as *const u32);
                            if let Some(kind) = state.filter.on_display_state(display_state) {
                                let _ = state.tx.send(MonitorSignal::Event(kind));
                            }
                        }
                    } else if let Some(kind) = state.filter.on_raw_event(event_type) {
                        let _ = state.tx.send(MonitorSignal::Event(kind));
                    }
                } else if let Some(kind) = state.filter.on_raw_event(event_type) {
                    let _ = state.tx.send(MonitorSignal::Event(kind));
                }
            }
        }
        ERROR_SUCCESS
    }

    pub fn register_notifications(
        tx: Sender<MonitorSignal>,
    ) -> Result<RegistrationGuard, std::io::Error> {
        let ctx_ptr = Box::into_raw(Box::new(Mutex::new(CallbackState {
            tx,
            filter: PowerEventFilter::new(),
        })));
        let mut params = Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(power_callback),
            Context: ctx_ptr.cast(),
        });

        let mut power_handle: HPOWERNOTIFY = 0;
        let status = unsafe {
            PowerSettingRegisterNotification(
                &GUID_ACDC_POWER_SOURCE,
                DEVICE_NOTIFY_CALLBACK,
                (&mut *params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast(),
                &mut power_handle as *mut HPOWERNOTIFY as *mut HANDLE,
            )
        };
        if status != ERROR_SUCCESS {
            unsafe {
                drop(Box::from_raw(ctx_ptr));
            }
            return Err(std::io::Error::from_raw_os_error(status as i32));
        }

        let mut display_handle: HPOWERNOTIFY = 0;
        let display_status = unsafe {
            PowerSettingRegisterNotification(
                &GUID_CONSOLE_DISPLAY_STATE,
                DEVICE_NOTIFY_CALLBACK,
                (&mut *params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast(),
                &mut display_handle as *mut HPOWERNOTIFY as *mut HANDLE,
            )
        };
        if display_status != ERROR_SUCCESS {
            warn!(
                "Failed to register Windows console display state notifications ({}); AC/Battery and suspend/resume events remain active",
                display_status
            );
            display_handle = 0;
        }

        let mut suspend_handle: HPOWERNOTIFY = 0;
        let suspend_status = unsafe {
            PowerRegisterSuspendResumeNotification(
                DEVICE_NOTIFY_CALLBACK,
                (&mut *params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast(),
                &mut suspend_handle as *mut HPOWERNOTIFY as *mut HANDLE,
            )
        };
        if suspend_status != ERROR_SUCCESS {
            warn!(
                "Failed to register Windows suspend/resume notifications ({}); AC/Battery events remain active",
                suspend_status
            );
            suspend_handle = 0;
        }

        Ok(RegistrationGuard {
            power_handle,
            display_handle,
            suspend_handle,
            _params: params,
            _ctx: ctx_ptr,
        })
    }
}
