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
pub const PBT_APMPOWERSTATUSCHANGE: u32 = 0x000A;
pub const PBT_APMRESUMEAUTOMATIC: u32 = 0x0012;
pub const PBT_POWERSETTINGCHANGE: u32 = 0x8013;

/// Windows console display state values delivered with `GUID_CONSOLE_DISPLAY_STATE`.
pub const DISPLAY_STATE_OFF: u32 = 0;
pub const DISPLAY_STATE_ON: u32 = 1;
pub const DISPLAY_STATE_DIMMED: u32 = 2;

/// Windows laptop lid switch state values delivered with `GUID_LIDSWITCH_STATE_CHANGE`.
pub const LID_STATE_CLOSED: u32 = 0;
pub const LID_STATE_OPEN: u32 = 1;

/// Kind of OS power event delivered to the daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEventKind {
    /// AC ↔ Battery power source changed.
    PowerSourceChanged,
    /// Power topology or charger configuration changed without necessarily flipping
    /// AC ↔ Battery (e.g., plugging in the Razer AC adapter alongside USB-C, USB-C PD
    /// wattage renegotiation on eGPU/dock attach, or ACPI battery/power status updates).
    PowerReconfigured,
    /// System entering sleep, Modern Standby (S0), or hibernate — release USB handle & go inert.
    SystemSuspended,
    /// System resumed from sleep, Modern Standby, or hibernate.
    SystemResumed,
    /// Console display turned back on after being off (catches Modern Standby `506`/`507`
    /// and lid-open cycles on AC where Windows does not fire `PBT_APMRESUMEAUTOMATIC`).
    DisplayResumed,
    /// Laptop lid transitioned from closed to open while awake (e.g. exiting clamshell mode
    /// while external monitors are already active, so `GUID_CONSOLE_DISPLAY_STATE` never toggled).
    LidOpened,
}

/// Classifies a Windows power broadcast event into a [`PowerEventKind`].
///
/// Explicitly ignores `PBT_APMSUSPEND` so we never wake USB right as the system enters sleep.
pub fn classify_power_event(event_type: u32) -> Option<PowerEventKind> {
    match event_type {
        PBT_POWERSETTINGCHANGE => Some(PowerEventKind::PowerSourceChanged),
        PBT_APMPOWERSTATUSCHANGE => Some(PowerEventKind::PowerReconfigured),
        PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => Some(PowerEventKind::SystemResumed),
        _ => None,
    }
}

/// Stateful filter that suppresses `PBT_POWERSETTINGCHANGE` (AC ↔ Battery) and power
/// reconfiguration notifications while the system is suspended in S0 Modern Standby / sleep,
/// preventing unnecessary USB HID wakeups or lighting/profile changes while asleep. On wake
/// (`PBT_APMRESUMEAUTOMATIC` / `PBT_APMRESUMESUSPEND`), clears the suspended flag and emits
/// `SystemResumed` so the daemon reconciles all EC states for the current power source. Also
/// tracks `GUID_CONSOLE_DISPLAY_STATE` (`Off` → `On`) to catch Modern Standby (`506`/`507`)
/// and lid-open wakes on AC where Windows does not emit `PBT_APMRESUMEAUTOMATIC`, and ignores
/// the initial `GUID_POWERSCHEME_PERSONALITY` registration callback.
#[derive(Debug, Default)]
pub struct PowerEventFilter {
    suspended: bool,
    display_off: bool,
    lid_closed: bool,
    power_scheme_initialized: bool,
}

impl PowerEventFilter {
    pub const fn new() -> Self {
        Self {
            suspended: false,
            display_off: false,
            lid_closed: false,
            power_scheme_initialized: false,
        }
    }

    pub const fn is_suspended(&self) -> bool {
        self.suspended
    }

    pub const fn is_display_off(&self) -> bool {
        self.display_off
    }

    pub const fn is_lid_closed(&self) -> bool {
        self.lid_closed
    }

    /// Processes a raw Windows `PBT_*` power broadcast event (suspend/resume,
    /// `PBT_APMPOWERSTATUSCHANGE`, or `GUID_ACDC_POWER_SOURCE`) and returns whether the daemon
    /// should dispatch an event now.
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
            PBT_APMPOWERSTATUSCHANGE => self.on_power_reconfigured(),
            _ => None,
        }
    }

    /// Processes a power reconfiguration hint (ACPI battery/EC status change, PnP dock/eGPU
    /// arrival/removal, or `PBT_APMPOWERSTATUSCHANGE`), suppressing it while suspended.
    pub fn on_power_reconfigured(&self) -> Option<PowerEventKind> {
        if self.suspended {
            None
        } else {
            Some(PowerEventKind::PowerReconfigured)
        }
    }

    /// Processes a `GUID_POWERSCHEME_PERSONALITY` notification.
    ///
    /// Ignores the initial callback fired immediately upon registration; subsequent callbacks
    /// (including GPU/chipset drivers resetting the scheme on eGPU/dock attach) emit
    /// `PowerReconfigured` while awake.
    pub fn on_power_scheme_change(&mut self) -> Option<PowerEventKind> {
        if !self.power_scheme_initialized {
            self.power_scheme_initialized = true;
            return None;
        }
        self.on_power_reconfigured()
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

    /// Processes a `GUID_LIDSWITCH_STATE_CHANGE` payload (`0` = Closed, `1` = Open).
    ///
    /// Emits `LidOpened` only on a `Closed` → `Open` transition while awake (never on the
    /// initial registration callback when the lid is already open, and never while suspended).
    pub fn on_lid_state(&mut self, state: u32) -> Option<PowerEventKind> {
        match state {
            LID_STATE_CLOSED => {
                self.lid_closed = true;
                None
            }
            LID_STATE_OPEN => {
                let was_closed = self.lid_closed;
                self.lid_closed = false;
                if was_closed && !self.suspended {
                    Some(PowerEventKind::LidOpened)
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
    ExternalPowerReconfigured,
    #[cfg_attr(not(windows), allow(dead_code))]
    Suspended,
    Shutdown,
}

/// Cloneable, thread-safe handle for feeding external OS power-reconfiguration signals
/// (such as Windows Service `SERVICE_CONTROL_POWEREVENT` / `PBT_APMPOWERSTATUSCHANGE`)
/// into [`PowerMonitor`]'s suspend gate and coalescing queue.
#[derive(Clone, Default)]
pub struct PowerReconfigureTrigger {
    tx: Option<mpsc::Sender<MonitorSignal>>,
}

impl PowerReconfigureTrigger {
    /// Signals a potential power reconfiguration (no-op if the monitor is stopped or polling).
    pub fn notify(&self) {
        if let Some(ref tx) = self.tx {
            let _ = tx.send(MonitorSignal::ExternalPowerReconfigured);
        }
    }
}

/// Delay before the one-shot follow-up verification check after a power reconfiguration
/// or power-source event. USB-C PD negotiation, DisplayPort Alt-Mode link training, and
/// dual-charger handoffs can cause the Razer EC to reset its performance mode 2–4 seconds
/// after the initial PnP/power event arrives.
pub const RECONFIGURE_FOLLOWUP_DELAY_MS: u64 = 3500;

/// Returns `true` if `kind` should arm a single delayed follow-up verification check to
/// catch late EC firmware resets after USB-C PD / monitor / dual-charger settlement.
pub const fn should_arm_followup_check(kind: PowerEventKind) -> bool {
    matches!(
        kind,
        PowerEventKind::PowerReconfigured | PowerEventKind::PowerSourceChanged
    )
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
                        "Power monitor active (event-driven via power settings, PnP dock/monitor/eGPU, WMI battery/ACPI, and suspend/resume; zero idle polling)"
                    );
                    let worker = thread::spawn(move || {
                        let mut worker_suspended = false;
                        let mut followup_deadline: Option<std::time::Instant> = None;
                        loop {
                            let sig = match followup_deadline {
                                Some(dl) => {
                                    let now = std::time::Instant::now();
                                    if now >= dl {
                                        followup_deadline = None;
                                        if !worker_suspended && !shutdown.load(Ordering::Relaxed) {
                                            debug!(
                                                "Dispatching follow-up power reconfiguration check"
                                            );
                                            on_event(PowerEventKind::PowerReconfigured);
                                        }
                                        continue;
                                    }
                                    match rx.recv_timeout(dl - now) {
                                        Ok(sig) => sig,
                                        Err(mpsc::RecvTimeoutError::Timeout) => {
                                            followup_deadline = None;
                                            if !worker_suspended
                                                && !shutdown.load(Ordering::Relaxed)
                                            {
                                                debug!("Dispatching follow-up power reconfiguration check");
                                                on_event(PowerEventKind::PowerReconfigured);
                                            }
                                            continue;
                                        }
                                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                                    }
                                }
                                None => match rx.recv() {
                                    Ok(sig) => sig,
                                    Err(_) => break,
                                },
                            };
                            match sig {
                                MonitorSignal::Shutdown => break,
                                MonitorSignal::Suspended => {
                                    worker_suspended = true;
                                    followup_deadline = None;
                                    debug!("System entering suspend/S0 sleep; placing daemon into inert standby until resume");
                                    on_event(PowerEventKind::SystemSuspended);
                                }
                                MonitorSignal::ExternalPowerReconfigured if worker_suspended => {
                                    debug!("Suppressing external power reconfiguration signal while suspended");
                                }
                                MonitorSignal::Event(_)
                                | MonitorSignal::ExternalPowerReconfigured => {
                                    let mut kind = match sig {
                                        MonitorSignal::Event(k) => k,
                                        MonitorSignal::ExternalPowerReconfigured => {
                                            PowerEventKind::PowerReconfigured
                                        }
                                        _ => unreachable!(),
                                    };
                                    if kind == PowerEventKind::SystemResumed {
                                        worker_suspended = false;
                                    }
                                    // Clear any prior follow-up; it will be re-armed after this
                                    // coalesced dispatch completes if applicable.
                                    followup_deadline = None;
                                    // Interruptible coalesce window: give USB-C PD, barrel AC handoff,
                                    // eGPU/monitor enumeration, or resume extra time to settle before reading EC.
                                    let first_at = std::time::Instant::now();
                                    let max_deadline = first_at + Duration::from_millis(1500);
                                    let mut deadline = first_at
                                        + Duration::from_millis(match kind {
                                            PowerEventKind::SystemResumed => 1000,
                                            PowerEventKind::LidOpened => 1000,
                                            PowerEventKind::PowerReconfigured => 750,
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
                                                worker_suspended = true;
                                                debug!("System entered suspend during coalesce window; canceling pending {:?}", kind);
                                                canceled_by_suspend = true;
                                                break;
                                            }
                                            Ok(MonitorSignal::Event(
                                                PowerEventKind::SystemResumed,
                                            )) => {
                                                worker_suspended = false;
                                                if kind != PowerEventKind::SystemResumed {
                                                    kind = PowerEventKind::SystemResumed;
                                                    deadline = std::time::Instant::now()
                                                        + Duration::from_millis(1000);
                                                }
                                            }
                                            Ok(MonitorSignal::Event(
                                                PowerEventKind::DisplayResumed,
                                            )) => {
                                                if matches!(
                                                    kind,
                                                    PowerEventKind::PowerSourceChanged
                                                        | PowerEventKind::PowerReconfigured
                                                        | PowerEventKind::LidOpened
                                                ) {
                                                    kind = PowerEventKind::DisplayResumed;
                                                    deadline = std::time::Instant::now()
                                                        + Duration::from_millis(500);
                                                }
                                            }
                                            Ok(MonitorSignal::Event(
                                                PowerEventKind::PowerSourceChanged,
                                            )) => {
                                                if matches!(
                                                    kind,
                                                    PowerEventKind::PowerReconfigured
                                                        | PowerEventKind::LidOpened
                                                ) {
                                                    kind = PowerEventKind::PowerSourceChanged;
                                                }
                                            }
                                            Ok(MonitorSignal::Event(PowerEventKind::LidOpened)) => {
                                                // Never downgrade a power/resume event, but give CCD
                                                // enough settle time for the internal panel to come up.
                                                let extended = (std::time::Instant::now()
                                                    + Duration::from_millis(1000))
                                                .min(max_deadline);
                                                if extended > deadline {
                                                    deadline = extended;
                                                }
                                            }
                                            Ok(MonitorSignal::Event(
                                                PowerEventKind::PowerReconfigured,
                                            ))
                                            | Ok(MonitorSignal::ExternalPowerReconfigured) => {
                                                if kind == PowerEventKind::LidOpened {
                                                    kind = PowerEventKind::PowerReconfigured;
                                                }
                                                if kind == PowerEventKind::PowerReconfigured {
                                                    // Gently slide the coalesce window during bursty
                                                    // dock/eGPU/PD handoffs, capped at 1500ms total.
                                                    let extended = (std::time::Instant::now()
                                                        + Duration::from_millis(500))
                                                    .min(max_deadline);
                                                    if extended > deadline {
                                                        deadline = extended;
                                                    }
                                                }
                                            }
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
                                        followup_deadline = None;
                                        on_event(PowerEventKind::SystemSuspended);
                                        continue;
                                    }
                                    debug!("Dispatching power event: {:?}", kind);
                                    on_event(kind);
                                    if should_arm_followup_check(kind) {
                                        followup_deadline = Some(
                                            std::time::Instant::now()
                                                + Duration::from_millis(
                                                    RECONFIGURE_FOLLOWUP_DELAY_MS,
                                                ),
                                        );
                                    }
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

    /// Returns a cloneable trigger handle for injecting external power-reconfiguration
    /// notifications (e.g., Windows Service `PBT_APMPOWERSTATUSCHANGE`).
    pub fn reconfigure_trigger(&self) -> PowerReconfigureTrigger {
        PowerReconfigureTrigger {
            tx: self.tx.clone(),
        }
    }

    /// Injects an external power-reconfiguration notification into the monitor's
    /// suspend gate and coalescing queue.
    pub fn notify_power_reconfigured(&self) {
        self.reconfigure_trigger().notify();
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
    use log::{debug, warn};
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr;
    use std::sync::mpsc::Sender;
    use std::sync::Mutex;
    use windows_sys::core::GUID;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Register_Notification, CM_Unregister_Notification, CM_NOTIFY_ACTION,
        CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL, CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL,
        CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER, CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CR_SUCCESS,
        HCMNOTIFICATION,
    };
    use windows_sys::Win32::Devices::Display::{
        GUID_DEVINTERFACE_DISPLAY_ADAPTER, GUID_DEVINTERFACE_MONITOR,
    };
    use windows_sys::Win32::Devices::Usb::{
        GUID_DEVINTERFACE_USB_HOST_CONTROLLER, GUID_DEVINTERFACE_USB_HUB,
    };
    use windows_sys::Win32::Foundation::{FreeLibrary, ERROR_SUCCESS, HANDLE, HMODULE};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::System::Power::{
        PowerRegisterSuspendResumeNotification, PowerSettingRegisterNotification,
        PowerSettingUnregisterNotification, PowerUnregisterSuspendResumeNotification,
        DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, GUID_DEVICE_BATTERY, HPOWERNOTIFY,
        POWERBROADCAST_SETTING,
    };
    use windows_sys::Win32::System::SystemServices::{
        GUID_ACDC_POWER_SOURCE, GUID_CONSOLE_DISPLAY_STATE, GUID_LIDSWITCH_STATE_CHANGE,
        GUID_POWERSCHEME_PERSONALITY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_CALLBACK;

    /// Kernel WMI `BatteryStatusChange` (`{cddfa0c3-7c5b-4e43-a034-059fa5b84364}`),
    /// fired by `cmbatt.sys`/`battc.sys` on ACPI `Notify(AC0/BAT0, 0x80)` whenever an
    /// adapter or USB-C PD contract reconfigures—even when AC remains online.
    const BATTERY_STATUS_CHANGE_WMI_GUID: GUID =
        GUID::from_u128(0xcddfa0c3_7c5b_4e43_a034_059fa5b84364);

    /// ACPI-WMI `Acpi_Event` (`{ada7eacb-96e1-4d5d-8a87-a055572ecc04}`),
    /// fired on firmware/EC ACPI-WMI hardware notifications.
    const ACPI_EVENT_WMI_GUID: GUID = GUID::from_u128(0xada7eacb_96e1_4d5d_8a87_a055572ecc04);

    /// `wmium.h` flag for invoking the WMI notification callback directly.
    const NOTIFICATION_CALLBACK_DIRECT: u32 = 0x0000_0004;

    type WmiNotificationRegistrationWFn = unsafe extern "system" fn(
        guid: *mut GUID,
        enable: u8,
        delivery_info: *mut c_void,
        delivery_context: usize,
        flags: u32,
    ) -> u32;

    struct CallbackState {
        tx: Sender<MonitorSignal>,
        filter: PowerEventFilter,
    }

    pub struct RegistrationGuard {
        power_handle: HPOWERNOTIFY,
        display_handle: HPOWERNOTIFY,
        lid_handle: HPOWERNOTIFY,
        scheme_handle: HPOWERNOTIFY,
        suspend_handle: HPOWERNOTIFY,
        pnp_handles: Vec<HCMNOTIFICATION>,
        wmi_module: HMODULE,
        wmi_register_fn: Option<WmiNotificationRegistrationWFn>,
        wmi_guids: Vec<GUID>,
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
                if self.lid_handle != 0 {
                    if PowerSettingUnregisterNotification(self.lid_handle) != ERROR_SUCCESS {
                        all_unregistered = false;
                    }
                    self.lid_handle = 0;
                }
                if self.scheme_handle != 0 {
                    if PowerSettingUnregisterNotification(self.scheme_handle) != ERROR_SUCCESS {
                        all_unregistered = false;
                    }
                    self.scheme_handle = 0;
                }
                if self.suspend_handle != 0 {
                    if PowerUnregisterSuspendResumeNotification(self.suspend_handle)
                        != ERROR_SUCCESS
                    {
                        all_unregistered = false;
                    }
                    self.suspend_handle = 0;
                }
                for handle in self.pnp_handles.drain(..) {
                    if !handle.is_null() && CM_Unregister_Notification(handle) != CR_SUCCESS {
                        all_unregistered = false;
                    }
                }
                if let Some(wmi_reg) = self.wmi_register_fn {
                    for mut guid in self.wmi_guids.drain(..) {
                        let status = wmi_reg(
                            &mut guid,
                            0,
                            wmi_callback as *mut c_void,
                            self._ctx as usize,
                            NOTIFICATION_CALLBACK_DIRECT,
                        );
                        if status != ERROR_SUCCESS {
                            all_unregistered = false;
                        }
                    }
                }
                if all_unregistered && !self.wmi_module.is_null() {
                    let _ = FreeLibrary(self.wmi_module);
                    self.wmi_module = ptr::null_mut();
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
                    } else if guid_eq(&pbs.PowerSetting, &GUID_LIDSWITCH_STATE_CHANGE) {
                        if pbs.DataLength >= std::mem::size_of::<u32>() as u32 {
                            let lid_state = ptr::read_unaligned(pbs.Data.as_ptr() as *const u32);
                            if let Some(kind) = state.filter.on_lid_state(lid_state) {
                                let _ = state.tx.send(MonitorSignal::Event(kind));
                            }
                        }
                    } else if guid_eq(&pbs.PowerSetting, &GUID_POWERSCHEME_PERSONALITY) {
                        if let Some(kind) = state.filter.on_power_scheme_change() {
                            let _ = state.tx.send(MonitorSignal::Event(kind));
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

    unsafe extern "system" fn pnp_callback(
        _hnotify: HCMNOTIFICATION,
        context: *const c_void,
        action: CM_NOTIFY_ACTION,
        _event_data: *const CM_NOTIFY_EVENT_DATA,
        _event_data_size: u32,
    ) -> u32 {
        if !context.is_null()
            && matches!(
                action,
                CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL | CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL
            )
        {
            let state_lock = &*(context as *const Mutex<CallbackState>);
            if let Ok(state) = state_lock.lock() {
                if let Some(kind) = state.filter.on_power_reconfigured() {
                    let _ = state.tx.send(MonitorSignal::Event(kind));
                }
            }
        }
        ERROR_SUCCESS
    }

    unsafe extern "system" fn wmi_callback(_wnode: *mut c_void, notification_context: usize) {
        if notification_context != 0 {
            let state_lock = &*(notification_context as *const Mutex<CallbackState>);
            if let Ok(state) = state_lock.lock() {
                if let Some(kind) = state.filter.on_power_reconfigured() {
                    let _ = state.tx.send(MonitorSignal::Event(kind));
                }
            }
        }
    }

    fn register_pnp_interfaces(ctx_ptr: *mut Mutex<CallbackState>) -> Vec<HCMNOTIFICATION> {
        let guids = [
            ("USB Hub", GUID_DEVINTERFACE_USB_HUB),
            ("USB Host Controller", GUID_DEVINTERFACE_USB_HOST_CONTROLLER),
            ("Display Adapter", GUID_DEVINTERFACE_DISPLAY_ADAPTER),
            ("Monitor", GUID_DEVINTERFACE_MONITOR),
            ("Battery", GUID_DEVICE_BATTERY),
        ];
        let mut handles = Vec::new();
        for (label, class_guid) in guids {
            let mut filter: CM_NOTIFY_FILTER = unsafe { zeroed() };
            filter.cbSize = size_of::<CM_NOTIFY_FILTER>() as u32;
            filter.FilterType = CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE;
            filter.u.DeviceInterface.ClassGuid = class_guid;

            let mut handle: HCMNOTIFICATION = ptr::null_mut();
            let cr = unsafe {
                CM_Register_Notification(&filter, ctx_ptr.cast(), Some(pnp_callback), &mut handle)
            };
            if cr == CR_SUCCESS && !handle.is_null() {
                handles.push(handle);
            } else {
                debug!(
                    "Failed to register PnP notification for {} (CR={}); continuing without it",
                    label, cr
                );
            }
        }
        handles
    }

    fn register_wmi_notifications(
        ctx_ptr: *mut Mutex<CallbackState>,
    ) -> (HMODULE, Option<WmiNotificationRegistrationWFn>, Vec<GUID>) {
        let dll_wide: Vec<u16> = "advapi32.dll\0".encode_utf16().collect();
        let module = unsafe { LoadLibraryW(dll_wide.as_ptr()) };
        if module.is_null() {
            return (ptr::null_mut(), None, Vec::new());
        }
        let proc =
            unsafe { GetProcAddress(module, c"WmiNotificationRegistrationW".as_ptr().cast()) };
        let Some(raw_fn) = proc else {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return (ptr::null_mut(), None, Vec::new());
        };
        let wmi_reg: WmiNotificationRegistrationWFn = unsafe { std::mem::transmute(raw_fn) };

        let targets = [
            ("BatteryStatusChange", BATTERY_STATUS_CHANGE_WMI_GUID),
            ("Acpi_Event", ACPI_EVENT_WMI_GUID),
        ];
        let mut registered = Vec::new();
        for (label, mut guid) in targets {
            let status = unsafe {
                wmi_reg(
                    &mut guid,
                    1,
                    wmi_callback as *mut c_void,
                    ctx_ptr as usize,
                    NOTIFICATION_CALLBACK_DIRECT,
                )
            };
            if status == ERROR_SUCCESS {
                debug!("Registered kernel WMI notification for {}", label);
                registered.push(guid);
            } else {
                debug!(
                    "Kernel WMI notification for {} unavailable (status={}); falling back to Win32 power/PnP triggers",
                    label, status
                );
            }
        }

        if registered.is_empty() {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return (ptr::null_mut(), None, Vec::new());
        }
        (module, Some(wmi_reg), registered)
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

        let mut lid_handle: HPOWERNOTIFY = 0;
        let lid_status = unsafe {
            PowerSettingRegisterNotification(
                &GUID_LIDSWITCH_STATE_CHANGE,
                DEVICE_NOTIFY_CALLBACK,
                (&mut *params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast(),
                &mut lid_handle as *mut HPOWERNOTIFY as *mut HANDLE,
            )
        };
        if lid_status != ERROR_SUCCESS {
            debug!(
                "Failed to register Windows lid switch state notifications ({})",
                lid_status
            );
            lid_handle = 0;
        }

        let mut scheme_handle: HPOWERNOTIFY = 0;
        let scheme_status = unsafe {
            PowerSettingRegisterNotification(
                &GUID_POWERSCHEME_PERSONALITY,
                DEVICE_NOTIFY_CALLBACK,
                (&mut *params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast(),
                &mut scheme_handle as *mut HPOWERNOTIFY as *mut HANDLE,
            )
        };
        if scheme_status != ERROR_SUCCESS {
            debug!(
                "Failed to register Windows power scheme personality notifications ({})",
                scheme_status
            );
            scheme_handle = 0;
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

        let pnp_handles = register_pnp_interfaces(ctx_ptr);
        let (wmi_module, wmi_register_fn, wmi_guids) = register_wmi_notifications(ctx_ptr);

        Ok(RegistrationGuard {
            power_handle,
            display_handle,
            lid_handle,
            scheme_handle,
            suspend_handle,
            pnp_handles,
            wmi_module,
            wmi_register_fn,
            wmi_guids,
            _params: params,
            _ctx: ctx_ptr,
        })
    }
}
