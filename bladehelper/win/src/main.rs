#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("bladehelper-win is only supported on Windows.");
}

#[cfg(windows)]
mod app {
    use bladehelper_core::{
        ipc, is_dynamic_lighting_enabled_for_pid, DaemonConfig, DeviceSnapshot, Request, Response,
    };
    use bladehelper_win::battery_power::{read_battery_telemetry, BatteryTelemetry};
    use bladehelper_win::capabilities::UiCapabilities;
    use bladehelper_win::color_picker;
    use bladehelper_win::display::{
        query_internal_display, set_internal_drr, set_internal_refresh_rate, InternalDisplayState,
    };
    use bladehelper_win::tray::{create_tray, format_tray_tooltip};
    use bladehelper_win::window_layout::{
        compute_clamped_position, compute_flyout_position, compute_logical_bounds, PhysicalRect,
    };
    use librazer::types::{
        BatteryChargeLimit, CpuBoost, FanMode, FnKeyMode, GpuBoost, KeyboardEffect,
        KeyboardEffectKind, LogoMode, MaxFanSpeedMode, OneTimeCharge, PerfMode, PowerSource, Rgb,
        WaveDirection,
    };
    use log::{debug, error, warn};
    use slint::{
        CloseRequestResponse, Color, ComponentHandle, Model, ModelRc, SharedString, Timer,
        TimerMode, VecModel,
    };
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
    use std::sync::{mpsc, OnceLock};
    use std::time::{Duration, Instant};
    use tray_icon::{menu::MenuEvent, MouseButton, MouseButtonState, TrayIcon, TrayIconEvent};
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT,
        RECT, WAIT_OBJECT_0, WPARAM,
    };
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HMONITOR, MONITORINFO,
        MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, GetCurrentProcessId, OpenEventW, SetEvent, WaitForSingleObject,
        EVENT_MODIFY_STATE, INFINITE,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows,
        GetCursorPos, GetForegroundWindow, GetWindowLongW, GetWindowRect, GetWindowTextW,
        GetWindowThreadProcessId, RegisterClassW, SendMessageW, SetForegroundWindow,
        SetWindowLongW, SetWindowPos, SystemParametersInfoW, UnregisterClassW, ASFW_ANY,
        GWL_EXSTYLE, HTCAPTION, HWND_TOPMOST, SPI_GETWORKAREA, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_SHOWNORMAL, WM_CLOSE,
        WM_DISPLAYCHANGE, WM_ENDSESSION, WM_NCLBUTTONDOWN, WM_QUERYENDSESSION, WNDCLASSW,
        WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
    };

    /// Set to true when the user manually drags the flyout; reset to false when re-opened from tray.
    static USER_DRAGGED: AtomicBool = AtomicBool::new(false);
    /// Set to true while the native Win32 caption-drag modal loop is active so background
    /// telemetry timers never snap the flyout back mid-drag.
    static IS_DRAGGING: AtomicBool = AtomicBool::new(false);
    /// Set to true while a native Win32 modal dialog (e.g. Color Picker) is open so focus-loss
    /// auto-hide never dismisses the popup out from under the dialog.
    static MODAL_DIALOG_OPEN: AtomicBool = AtomicBool::new(false);
    /// Tracks the last PID for which a `ProbeKeyboardEffects` request succeeded with effects.
    static PROBED_EFFECTS_PID: AtomicU16 = AtomicU16::new(0);
    /// Guards against dispatching duplicate concurrent `ProbeKeyboardEffects` requests.
    static PROBE_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
    /// Monotonic generation incremented on every user-initiated keyboard effect mutation so
    /// stale 2.5s `GetStatus` responses never snap UI controls back mid-edit.
    static KBD_MUTATION_GEN: AtomicU64 = AtomicU64::new(0);
    /// Monotonic generation incremented on every user-initiated `UpdateConfig` mutation so
    /// in-flight `GetStatus` polls never snap checkboxes/profiles back or cause clobbering.
    static CONFIG_MUTATION_GEN: AtomicU64 = AtomicU64::new(0);
    /// Monotonic generation incremented on every user-initiated display mutation so stale
    /// `QueryDisplay` polls never bounce refresh-rate pills or checkboxes.
    static DISPLAY_MUTATION_GEN: AtomicU64 = AtomicU64::new(0);
    /// Incremented whenever the popup hides or Dynamic Lighting turns on so an in-flight
    /// Color Picker closing with OK is ignored cleanly.
    static PICKER_CANCEL_SEQ: AtomicU64 = AtomicU64::new(0);

    const SINGLE_INSTANCE_MUTEX: &str = "Local\\BladeHelperWinSingleInstance\0";
    const SHOW_WINDOW_EVENT: &str = "Local\\BladeHelperWinShowEvent\0";
    const SHUTDOWN_WINDOW_CLASS: &str = "BladeHelperShutdownWindow\0";

    /// Tears down any open modal/flyout, removes the system tray icon deterministically,
    /// and quits the Slint event loop cleanly.
    fn quit_ui_cleanly() {
        PICKER_CANCEL_SEQ.fetch_add(1, Ordering::AcqRel);
        color_picker::close_active_picker();
        destroy_active_window();
        DISPLAY_CHANGE_CB.with(|slot| *slot.borrow_mut() = None);
        TRAY_ICON.with(|slot| *slot.borrow_mut() = None);
        let _ = slint::quit_event_loop();
    }

    /// Persistent hidden top-level window on the UI thread that receives external `WM_CLOSE`
    /// (e.g., `taskkill /IM bladehelper.exe`, WiX `CloseMessage`) and Windows session-end /
    /// Restart Manager messages (`WM_QUERYENDSESSION` / `WM_ENDSESSION`) so installers and OS
    /// shutdown can exit BladeHelper cleanly without leaving a ghost tray icon.
    struct ShutdownWindow {
        hwnd: HWND,
        class_name: Vec<u16>,
    }

    impl ShutdownWindow {
        fn create() -> Option<Self> {
            unsafe extern "system" fn wnd_proc(
                hwnd: HWND,
                msg: u32,
                wparam: WPARAM,
                lparam: LPARAM,
            ) -> LRESULT {
                match msg {
                    WM_QUERYENDSESSION => 1,
                    WM_CLOSE => {
                        quit_ui_cleanly();
                        0
                    }
                    WM_ENDSESSION => {
                        if wparam != 0 {
                            quit_ui_cleanly();
                        }
                        0
                    }
                    WM_DISPLAYCHANGE => {
                        DISPLAY_CHANGE_CB.with(|slot| {
                            if let Some(cb) = slot.borrow().as_ref() {
                                cb();
                            }
                        });
                        0
                    }
                    _ => DefWindowProcW(hwnd, msg, wparam, lparam),
                }
            }

            let class_name: Vec<u16> = SHUTDOWN_WINDOW_CLASS.encode_utf16().collect();
            let title: Vec<u16> = "BladeHelperShutdown\0".encode_utf16().collect();
            unsafe {
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(wnd_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: std::ptr::null_mut(),
                    hIcon: std::ptr::null_mut(),
                    hCursor: std::ptr::null_mut(),
                    hbrBackground: std::ptr::null_mut(),
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: class_name.as_ptr(),
                };
                if RegisterClassW(&wc) == 0 {
                    warn!(
                        "RegisterClassW for ShutdownWindow failed: {}",
                        GetLastError()
                    );
                    return None;
                }
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    class_name.as_ptr(),
                    title.as_ptr(),
                    WS_OVERLAPPED,
                    0,
                    0,
                    0,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                );
                if hwnd.is_null() {
                    warn!(
                        "CreateWindowExW for ShutdownWindow failed: {}",
                        GetLastError()
                    );
                    UnregisterClassW(class_name.as_ptr(), std::ptr::null_mut());
                    return None;
                }
                Some(Self { hwnd, class_name })
            }
        }
    }

    impl Drop for ShutdownWindow {
        fn drop(&mut self) {
            unsafe {
                if !self.hwnd.is_null() {
                    DestroyWindow(self.hwnd);
                    self.hwnd = std::ptr::null_mut();
                }
                UnregisterClassW(self.class_name.as_ptr(), std::ptr::null_mut());
            }
        }
    }

    /// Holds the Win32 single-instance mutex and show-signal event for the lifetime of the app.
    struct SingleInstanceGuard {
        mutex: HANDLE,
        show_event: HANDLE,
    }

    impl SingleInstanceGuard {
        /// Acquires the single-instance mutex. Returns `Ok(None)` if another instance is already
        /// running (after signalling it to show its window).
        fn acquire_or_signal_existing() -> Option<Self> {
            let mutex_name: Vec<u16> = SINGLE_INSTANCE_MUTEX.encode_utf16().collect();
            let event_name: Vec<u16> = SHOW_WINDOW_EVENT.encode_utf16().collect();
            unsafe {
                let mutex = CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr());
                if mutex.is_null() {
                    return None;
                }
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    AllowSetForegroundWindow(ASFW_ANY);
                    let evt = OpenEventW(EVENT_MODIFY_STATE, 0, event_name.as_ptr());
                    if !evt.is_null() {
                        SetEvent(evt);
                        CloseHandle(evt);
                    }
                    CloseHandle(mutex);
                    return None;
                }
                let show_event = CreateEventW(std::ptr::null(), 0, 0, event_name.as_ptr());
                Some(Self { mutex, show_event })
            }
        }

        /// Spawns a zero-CPU-wakeup blocking thread waiting on `show_event`.
        fn spawn_show_listener<F>(&self, on_show: F)
        where
            F: Fn() + Send + 'static,
        {
            let evt_raw = self.show_event as isize;
            if evt_raw == 0 {
                return;
            }
            std::thread::spawn(move || {
                let evt = evt_raw as HANDLE;
                loop {
                    let res = unsafe { WaitForSingleObject(evt, INFINITE) };
                    if res == WAIT_OBJECT_0 {
                        on_show();
                    } else {
                        break;
                    }
                }
            });
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            unsafe {
                if !self.show_event.is_null() {
                    CloseHandle(self.show_event);
                }
                if !self.mutex.is_null() {
                    CloseHandle(self.mutex);
                }
            }
        }
    }

    /// Returns true if the current process owns the active foreground window.
    fn is_own_window_foreground() -> bool {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return false;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            pid == GetCurrentProcessId()
        }
    }

    /// Returns the work area (`rcWork`, physical px) and effective DPI for `hmon`.
    fn monitor_work_area_and_dpi(hmon: HMONITOR) -> Option<(PhysicalRect, u32)> {
        if hmon.is_null() {
            return None;
        }
        unsafe {
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                rcMonitor: RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                rcWork: RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                dwFlags: 0,
            };
            if GetMonitorInfoW(hmon, &mut info) == 0 {
                return None;
            }
            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            let hr = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
            let dpi = if hr == 0 && dpi_x > 0 { dpi_x } else { 96 };
            Some((
                PhysicalRect {
                    left: info.rcWork.left,
                    top: info.rcWork.top,
                    right: info.rcWork.right,
                    bottom: info.rcWork.bottom,
                },
                dpi,
            ))
        }
    }

    /// Returns the work area and effective DPI of the monitor containing physical screen `pt`.
    fn point_monitor_metrics(pt: (i32, i32)) -> Option<(PhysicalRect, u32)> {
        let hmon =
            unsafe { MonitorFromPoint(POINT { x: pt.0, y: pt.1 }, MONITOR_DEFAULTTONEAREST) };
        monitor_work_area_and_dpi(hmon)
    }

    /// Returns the work area and effective DPI of the monitor currently containing the cursor
    /// (falling back to the primary monitor's work area at 96 DPI).
    fn cursor_monitor_metrics() -> Option<(PhysicalRect, u32)> {
        unsafe {
            let mut pt = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut pt) != 0 {
                if let Some(m) = point_monitor_metrics((pt.x, pt.y)) {
                    return Some(m);
                }
            }
            let mut work_area = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work_area as *mut RECT).cast(), 0)
                != 0
            {
                Some((
                    PhysicalRect {
                        left: work_area.left,
                        top: work_area.top,
                        right: work_area.right,
                        bottom: work_area.bottom,
                    },
                    96,
                ))
            } else {
                None
            }
        }
    }

    /// Returns the work area and effective DPI for the monitor containing `hwnd`.
    fn window_monitor_metrics(hwnd: HWND) -> Option<(PhysicalRect, u32)> {
        if hwnd.is_null() {
            return None;
        }
        let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        monitor_work_area_and_dpi(hmon)
    }

    fn target_monitor_metrics(hwnd: HWND) -> Option<(PhysicalRect, u32)> {
        if !USER_DRAGGED.load(Ordering::Relaxed) {
            if let Some(anchor) = TARGET_ANCHOR_MONITOR.with(|slot| *slot.borrow()) {
                return Some(anchor);
            }
        }
        window_monitor_metrics(hwnd).or_else(cursor_monitor_metrics)
    }

    fn apply_monitor_bounds_for(ui: &MainWindow, work_area: PhysicalRect, dpi: u32) {
        let bounds = compute_logical_bounds(work_area, dpi);
        ui.set_max_window_width(bounds.max_width);
        ui.set_max_window_height(bounds.max_height);
    }

    /// Updates `MainWindow`'s max logical width/height so the flyout never overflows the target
    /// monitor's work area at any DPI scaling factor (100%–300%).
    fn apply_monitor_bounds(ui: &MainWindow, use_cursor_monitor: bool) {
        let metrics = if use_cursor_monitor {
            cursor_monitor_metrics()
        } else {
            let hwnd = find_own_bladehelper_hwnd();
            target_monitor_metrics(hwnd)
        };
        if let Some((work_area, dpi)) = metrics {
            apply_monitor_bounds_for(ui, work_area, dpi);
        }
    }

    /// Finds this process's own `"BladeHelper"` top-level window (never hijacking another process).
    fn find_own_bladehelper_hwnd() -> HWND {
        struct Search {
            pid: u32,
            found: HWND,
        }
        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let state = &mut *(lparam as *mut Search);
            let mut win_pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut win_pid);
            if win_pid == state.pid {
                let mut buf = [0u16; 32];
                let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
                if len > 0 && String::from_utf16_lossy(&buf[..len as usize]) == "BladeHelper" {
                    state.found = hwnd;
                    return 0;
                }
            }
            1
        }
        let mut search = Search {
            pid: unsafe { GetCurrentProcessId() },
            found: std::ptr::null_mut(),
        };
        unsafe {
            EnumWindows(Some(enum_proc), &mut search as *mut Search as LPARAM);
        }
        search.found
    }

    /// Applies Windows 11 rounded corners and `WS_EX_TOOLWINDOW` (hides from Taskbar/Alt+Tab).
    ///
    /// Deliberately avoids `WS_EX_LAYERED` on the hardware-accelerated WGL/OpenGL (`femtovg`)
    /// window so DWM never blanks or stalls presentation on multi-GPU / eGPU setups.
    fn apply_win11_flyout_style(hwnd: HWND) {
        if hwnd.is_null() {
            return;
        }
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            let desired = (ex | WS_EX_TOOLWINDOW as i32) & !(WS_EX_APPWINDOW as i32);
            if desired != ex {
                SetWindowLongW(hwnd, GWL_EXSTYLE, desired);
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
            let pref = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&pref as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
    }

    /// Positions the popup near the bottom-right corner of the anchored target monitor,
    /// clamped strictly inside `rcWork` with DPI-scaled margins and mixed-DPI projection.
    fn position_and_focus_window(focus: bool) {
        let hwnd = find_own_bladehelper_hwnd();
        if hwnd.is_null() {
            return;
        }
        apply_win11_flyout_style(hwnd);
        unsafe {
            let mut win_rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if let Some((work_area, target_dpi)) = target_monitor_metrics(hwnd) {
                if GetWindowRect(hwnd, &mut win_rect) != 0 {
                    let win_w = win_rect.right - win_rect.left;
                    let win_h = win_rect.bottom - win_rect.top;
                    let current_dpi = GetDpiForWindow(hwnd);
                    let (x, y) =
                        compute_flyout_position(work_area, win_w, win_h, current_dpi, target_dpi);
                    if focus {
                        SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW);
                    } else if x != win_rect.left || y != win_rect.top {
                        SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                    }
                }
            }
            if focus {
                SetForegroundWindow(hwnd);
            }
        }
    }

    /// Clamps a user-dragged window inside its current monitor's `rcWork` if dynamic layout
    /// changes made it extend past an edge, without snapping it back to the bottom-right corner.
    fn clamp_window_to_work_area() {
        let hwnd = find_own_bladehelper_hwnd();
        if hwnd.is_null() {
            return;
        }
        unsafe {
            let mut win_rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if let Some((work_area, _dpi)) = window_monitor_metrics(hwnd) {
                if GetWindowRect(hwnd, &mut win_rect) != 0 {
                    let win_w = win_rect.right - win_rect.left;
                    let win_h = win_rect.bottom - win_rect.top;
                    let (nx, ny) = compute_clamped_position(
                        work_area,
                        win_rect.left,
                        win_rect.top,
                        win_w,
                        win_h,
                    );
                    if nx != win_rect.left || ny != win_rect.top {
                        SetWindowPos(
                            hwnd,
                            std::ptr::null_mut(),
                            nx,
                            ny,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
            }
        }
    }

    /// Repositions the window after a layout/state update: preserves user-dragged placement
    /// (clamping only on overflow) or keeps it anchored at the bottom-right corner.
    fn reposition_after_layout() {
        if IS_DRAGGING.load(Ordering::Acquire) {
            return;
        }
        if USER_DRAGGED.load(Ordering::Relaxed) {
            clamp_window_to_work_area();
        } else {
            position_and_focus_window(false);
        }
    }

    /// Starts a native Win32 caption drag loop so Windows handles live Per-Monitor V2 DPI
    /// scaling smoothly when dragging across monitors with different scaling factors.
    /// Returns `true` if the window actually moved (ignoring simple clicks on the header).
    fn begin_native_window_drag() -> bool {
        let hwnd = find_own_bladehelper_hwnd();
        if hwnd.is_null() {
            return false;
        }
        unsafe {
            let mut before = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let _ = GetWindowRect(hwnd, &mut before);
            let mut pt = POINT { x: 0, y: 0 };
            let lparam = if GetCursorPos(&mut pt) != 0 {
                ((pt.y as i16 as u16 as usize) << 16) | (pt.x as i16 as u16 as usize)
            } else {
                0
            } as isize;
            ReleaseCapture();
            SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, lparam);
            let mut after = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd, &mut after) != 0 {
                after.left != before.left || after.top != before.top
            } else {
                false
            }
        }
    }

    use bladehelper_win::ui::*;

    fn perf_mode_to_index(mode: PerfMode) -> i32 {
        match mode {
            PerfMode::Balanced => 0,
            PerfMode::Performance => 1,
            PerfMode::Silent => 2,
            PerfMode::Custom => 3,
            PerfMode::BatterySaver => 4,
            PerfMode::BatteryBalanced => 5,
        }
    }

    fn index_to_perf_mode(idx: i32) -> PerfMode {
        match idx {
            1 => PerfMode::Performance,
            2 => PerfMode::Silent,
            3 => PerfMode::Custom,
            4 => PerfMode::BatterySaver,
            5 => PerfMode::BatteryBalanced,
            _ => PerfMode::Balanced,
        }
    }

    fn ac_index_to_perf_mode(idx: i32) -> PerfMode {
        match idx {
            1 => PerfMode::Performance,
            2 => PerfMode::Silent,
            3 => PerfMode::Custom,
            _ => PerfMode::Balanced,
        }
    }

    fn perf_mode_to_ac_index(mode: PerfMode) -> i32 {
        match mode {
            PerfMode::Performance => 1,
            PerfMode::Silent => 2,
            PerfMode::Custom => 3,
            _ => 0,
        }
    }

    fn battery_index_to_perf_mode(idx: i32) -> PerfMode {
        index_to_perf_mode(idx)
    }

    fn perf_mode_to_battery_index(mode: PerfMode) -> i32 {
        perf_mode_to_index(mode)
    }

    fn perf_mode_label(mode: PerfMode) -> &'static str {
        match mode {
            PerfMode::Balanced => "Balanced",
            PerfMode::Performance => "Performance",
            PerfMode::Silent => "Silent",
            PerfMode::Custom => "Custom",
            PerfMode::BatterySaver => "Battery Saver",
            PerfMode::BatteryBalanced => "Battery Balanced",
        }
    }

    thread_local! {
        static TRAY_ICON: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
        static DISPLAY_CHANGE_CB: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
        static TARGET_ANCHOR_MONITOR: RefCell<Option<(PhysicalRect, u32)>> =
            const { RefCell::new(None) };
        static LAST_TOOLTIP: RefCell<String> = const { RefCell::new(String::new()) };
        static ACTIVE_WINDOW: RefCell<Option<MainWindow>> = const { RefCell::new(None) };
        static CACHED_SNAPSHOT: RefCell<Option<(DeviceSnapshot, BatteryTelemetry, bool)>> =
            const { RefCell::new(None) };
        static CACHED_DISPLAY: RefCell<Option<InternalDisplayState>> = const { RefCell::new(None) };
        static CACHED_KBD_EFFECTS: RefCell<Vec<KeyboardEffectKind>> =
            const { RefCell::new(Vec::new()) };
        static SELECTED_KBD_COLOR: Cell<Rgb> = const { Cell::new(Rgb::RAZER_GREEN) };
        static SELECTED_KBD_COLOR2: Cell<Rgb> = const { Cell::new(Rgb::new(0, 0, 0)) };
        static SELECTED_KBD_SPEED: Cell<u8> = const { Cell::new(2) };
        static SELECTED_KBD_DIRECTION: Cell<WaveDirection> = const { Cell::new(WaveDirection::Right) };
        static MODAL_CLOSED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    }

    fn format_color_accessible_text(rgb: Rgb, is_secondary: bool) -> SharedString {
        if is_secondary && rgb == Rgb::new(0, 0, 0) {
            SharedString::from("Off (#000000)")
        } else {
            SharedString::from(rgb.to_string())
        }
    }

    fn build_effect_from_ui_state(
        kind: KeyboardEffectKind,
        color1: Rgb,
        color2: Rgb,
        speed: u8,
        direction: WaveDirection,
    ) -> KeyboardEffect {
        if kind == KeyboardEffectKind::Wave {
            return KeyboardEffect::Wave { direction };
        }
        let secondary = (color2 != Rgb::new(0, 0, 0)).then_some(color2);
        KeyboardEffect::from_kind_and_params(kind, color1, secondary, speed)
    }

    fn speed_to_index(speed: u8) -> i32 {
        match speed.clamp(1, 3) {
            1 => 0,
            2 => 1,
            _ => 2,
        }
    }

    fn index_to_speed(idx: i32) -> u8 {
        match idx {
            0 => 1,
            1 => 2,
            _ => 3,
        }
    }

    fn with_active_window(f: impl FnOnce(&MainWindow)) {
        ACTIVE_WINDOW.with(|slot| {
            if let Some(w) = slot.borrow().as_ref() {
                f(w);
            }
        });
    }

    fn destroy_active_window() {
        let old = ACTIVE_WINDOW.with(|slot| slot.borrow_mut().take());
        if let Some(w) = old {
            let _ = w.hide();
            drop(w);
        }
    }

    fn set_tray_tooltip(text: &str) {
        let changed = LAST_TOOLTIP.with(|last| {
            let mut prev = last.borrow_mut();
            if *prev == text {
                false
            } else {
                prev.clear();
                prev.push_str(text);
                true
            }
        });
        if !changed {
            return;
        }
        TRAY_ICON.with(|slot| {
            if let Some(tray) = slot.borrow().as_ref() {
                let _ = tray.set_tooltip(Some(text));
            }
        });
    }

    fn apply_snapshot(
        ui: &MainWindow,
        snap: &DeviceSnapshot,
        bat: &BatteryTelemetry,
        dl_enabled: bool,
        apply_kbd_effect_state: bool,
        apply_config_state: bool,
    ) {
        set_tray_tooltip(&format_tray_tooltip(snap.perf_mode, snap.power_source));
        ui.set_connected(true);
        ui.set_device_name(SharedString::from(format!(
            "BladeHelper — {}",
            snap.device_name
        )));
        let fw = snap
            .firmware
            .as_deref()
            .map(|f| format!(" • FW {}", f))
            .unwrap_or_default();
        ui.set_device_subtitle(SharedString::from(format!(
            "{}{} • v{}",
            snap.model,
            fw,
            env!("CARGO_PKG_VERSION")
        )));
        ui.set_power_source(SharedString::from(
            snap.power_source
                .map(|p| p.to_string())
                .unwrap_or_else(|| "Unknown".to_string()),
        ));
        ui.set_on_battery(snap.power_source == Some(PowerSource::Battery));

        let caps = UiCapabilities::from_snapshot(snap);
        ui.set_has_plugged_in_section(caps.has_plugged_in_section);
        ui.set_has_silent_mode(caps.has_silent_mode);
        ui.set_has_balanced_mode(caps.has_balanced_mode);
        ui.set_has_performance_mode(caps.has_performance_mode);
        ui.set_has_custom_mode(caps.has_custom_mode);
        ui.set_has_battery_section(caps.has_battery_section);
        ui.set_has_battery_saver_mode(caps.has_battery_saver_mode);
        ui.set_has_battery_balanced_mode(caps.has_battery_balanced_mode);
        ui.set_battery_uses_shared_modes(caps.battery_uses_shared_modes);
        ui.set_has_fan_section(caps.has_fan_section);
        ui.set_has_battery_care(caps.has_battery_care_section);
        ui.set_has_keyboard_section(caps.has_keyboard_section);
        ui.set_has_kbd_backlight(caps.has_kbd_backlight);
        ui.set_has_kbd_rgb(caps.has_kbd_rgb);
        ui.set_has_fn_key_row(caps.has_fn_key_row);
        ui.set_has_lid_logo(caps.has_lighting_section);
        ui.set_dynamic_lighting_enabled(dl_enabled);

        if let Some(mode) = snap.perf_mode {
            ui.set_perf_mode_index(perf_mode_to_index(mode));
            ui.set_active_mode_label(SharedString::from(perf_mode_label(mode)));
        }
        if let Some(cpu) = snap.cpu_boost {
            ui.set_cpu_boost_index(match cpu {
                CpuBoost::Low => 0,
                CpuBoost::Medium => 1,
                CpuBoost::High => 2,
                CpuBoost::Boost => 3,
                CpuBoost::Overclock => 4,
            });
        }
        if let Some(gpu) = snap.gpu_boost {
            ui.set_gpu_boost_index(match gpu {
                GpuBoost::Low => 0,
                GpuBoost::Medium => 1,
                GpuBoost::High => 2,
            });
        }
        ui.set_fan_manual(snap.fan_mode == Some(FanMode::Manual));
        ui.set_fan_rpm_min(snap.fan_rpm_range.0 as i32);
        ui.set_fan_rpm_max(snap.fan_rpm_range.1 as i32);
        if let Some(rpm) = snap.fan_rpm_target {
            ui.set_fan_rpm_target(rpm as i32);
        } else {
            let clamped = ui
                .get_fan_rpm_target()
                .clamp(snap.fan_rpm_range.0 as i32, snap.fan_rpm_range.1 as i32);
            ui.set_fan_rpm_target(clamped);
        }
        ui.set_max_fan_speed(snap.max_fan_speed == Some(MaxFanSpeedMode::Enable));

        if apply_config_state {
            ui.set_auto_switch_power(snap.config.auto_switch_power_profile);
            ui.set_ac_profile_index(perf_mode_to_ac_index(snap.config.ac_perf_mode));
            let effective_bat_pref = if snap
                .supported_perf_modes
                .contains(&snap.config.battery_perf_mode)
            {
                snap.config.battery_perf_mode
            } else {
                snap.exit_perf_mode_battery
            };
            ui.set_battery_profile_index(perf_mode_to_battery_index(effective_bat_pref));
            ui.set_disable_lid_logo_on_battery(snap.config.disable_lid_logo_on_battery);
            ui.set_display_switch_on_battery(snap.config.switch_refresh_rate_on_battery);
        }

        if let Some(care) = snap.battery_care {
            ui.set_battery_care_enabled(care.enabled);
            ui.set_battery_charge_limit(care.limit as i32);
        }
        ui.set_one_time_charge(snap.one_time_charge == Some(OneTimeCharge::Enable));
        ui.set_battery_power_text(SharedString::from(bat.power_text.clone()));
        ui.set_battery_charge_pct(bat.charge_percent.unwrap_or(0) as i32);
        ui.set_battery_health_text(SharedString::from(bat.health_text.clone()));

        if let Some(b) = snap.keyboard_brightness {
            ui.set_keyboard_brightness(b as i32);
        }
        if caps.has_kbd_rgb && apply_kbd_effect_state {
            let effects: Vec<KeyboardEffectKind> = if snap.supported_keyboard_effects.is_empty() {
                vec![KeyboardEffectKind::Static]
            } else {
                snap.supported_keyboard_effects.clone()
            };
            let desired_names: Vec<SharedString> = effects
                .iter()
                .map(|k| SharedString::from(k.display_name()))
                .collect();
            let existing = ui.get_kbd_effect_names();
            let model_matches = existing.row_count() == desired_names.len()
                && desired_names
                    .iter()
                    .enumerate()
                    .all(|(i, name)| existing.row_data(i).as_ref() == Some(name));
            if !model_matches {
                ui.set_kbd_effect_names(ModelRc::from(Rc::new(VecModel::from(desired_names))));
            }
            CACHED_KBD_EFFECTS.with(|slot| *slot.borrow_mut() = effects.clone());

            let active_kind = snap.keyboard_effect.map(|e| e.kind()).unwrap_or(effects[0]);
            let active_idx = effects.iter().position(|&k| k == active_kind).unwrap_or(0);
            if ui.get_kbd_effect_index() != active_idx as i32 {
                ui.set_kbd_effect_index(active_idx as i32);
            }
            ui.set_kbd_effect_uses_color(active_kind.uses_color());
            ui.set_kbd_effect_uses_color2(active_kind.uses_secondary_color());
            ui.set_kbd_effect_uses_speed(active_kind.uses_speed());
            ui.set_kbd_effect_uses_direction(active_kind == KeyboardEffectKind::Wave);

            if let Some(color) = snap.keyboard_effect.and_then(|e| e.primary_color()) {
                SELECTED_KBD_COLOR.with(|slot| slot.set(color));
            }
            if let Some(eff) = snap.keyboard_effect {
                if eff.kind().uses_secondary_color() {
                    SELECTED_KBD_COLOR2.with(|slot| {
                        slot.set(eff.secondary_color().unwrap_or(Rgb::new(0, 0, 0)));
                    });
                }
                if let KeyboardEffect::Wave { direction } = eff {
                    SELECTED_KBD_DIRECTION.with(|slot| slot.set(direction));
                }
                if let Some(spd) = eff.speed() {
                    SELECTED_KBD_SPEED.with(|slot| slot.set(spd.clamp(1, 3)));
                }
            }
            let spd_idx = speed_to_index(SELECTED_KBD_SPEED.with(|slot| slot.get()));
            if ui.get_kbd_effect_speed_index() != spd_idx {
                ui.set_kbd_effect_speed_index(spd_idx);
            }
            let swatch = SELECTED_KBD_COLOR.with(|slot| slot.get());
            ui.set_kbd_color(Color::from_rgb_u8(swatch.r, swatch.g, swatch.b));
            ui.set_kbd_color_text(format_color_accessible_text(swatch, false));
            let swatch2 = SELECTED_KBD_COLOR2.with(|slot| slot.get());
            ui.set_kbd_color2(Color::from_rgb_u8(swatch2.r, swatch2.g, swatch2.b));
            ui.set_kbd_color2_text(format_color_accessible_text(swatch2, true));
            let dir = SELECTED_KBD_DIRECTION.with(|slot| slot.get());
            ui.set_kbd_wave_direction(if dir == WaveDirection::Left { 0 } else { 1 });
        }
        if let Some(fn_key) = snap.fn_key_mode {
            ui.set_fn_key_index(match fn_key {
                FnKeyMode::Function => 0,
                FnKeyMode::Multimedia => 1,
            });
        }
        if let Some(logo) = snap.logo_mode {
            ui.set_logo_index(match logo {
                LogoMode::Off => 0,
                LogoMode::Static => 1,
                LogoMode::Breathing => 2,
            });
        }
        ui.set_status_message(SharedString::from(""));
    }

    fn apply_display_state_value(ui: &MainWindow, disp: &InternalDisplayState) {
        ui.set_has_display_control(disp.available);
        ui.set_has_display_drr(disp.available && disp.drr_supported);
        if disp.available {
            ui.set_display_min_hz(disp.min_hz as i32);
            ui.set_display_max_hz(disp.max_hz as i32);
            ui.set_display_current_hz(disp.current_hz as i32);
            ui.set_display_drr_enabled(disp.drr_enabled);
        }
    }

    enum WorkerCmd {
        Ipc {
            request: Request,
            kbd_gen: u64,
            config_gen: u64,
        },
        QueryDisplay {
            display_gen: u64,
        },
        SetDisplayHz {
            hz: u32,
            display_gen: u64,
        },
        SetDisplayDrr {
            enable: bool,
            display_gen: u64,
        },
    }

    static WORKER_TX: OnceLock<mpsc::Sender<WorkerCmd>> = OnceLock::new();

    fn worker_tx() -> &'static mpsc::Sender<WorkerCmd> {
        WORKER_TX.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<WorkerCmd>();
            std::thread::spawn(move || {
                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        WorkerCmd::Ipc {
                            request,
                            kbd_gen,
                            config_gen,
                        } => {
                            let is_status_poll = matches!(request, Request::GetStatus);
                            let is_probe = matches!(request, Request::ProbeKeyboardEffects);
                            let res = ipc::send_default_request(&request);
                            if is_probe {
                                PROBE_IN_FLIGHT.store(false, Ordering::Release);
                            }
                            let (bat, dl_enabled) = match &res {
                                Ok(Response::Status { snapshot }) => (
                                    Some(read_battery_telemetry()),
                                    is_dynamic_lighting_enabled_for_pid(snapshot.pid),
                                ),
                                _ => (None, false),
                            };
                            let _ = slint::invoke_from_event_loop(move || match res {
                                Ok(Response::Status { snapshot }) => {
                                    let bat = bat.unwrap_or_default();
                                    if !snapshot.supported_keyboard_effects.is_empty() {
                                        PROBED_EFFECTS_PID.store(snapshot.pid, Ordering::Release);
                                    }
                                    // If Dynamic Lighting turned on while a Color Picker is open, close it cleanly
                                    if dl_enabled && MODAL_DIALOG_OPEN.load(Ordering::Acquire) {
                                        PICKER_CANCEL_SEQ.fetch_add(1, Ordering::AcqRel);
                                        color_picker::close_active_picker();
                                    }
                                    let should_probe_effects = snapshot
                                        .features
                                        .iter()
                                        .any(|f| f == librazer::feature::KBDRGB)
                                        && !dl_enabled
                                        && snapshot.supported_keyboard_effects.is_empty()
                                        && PROBED_EFFECTS_PID.load(Ordering::Acquire)
                                            != snapshot.pid
                                        && !PROBE_IN_FLIGHT.swap(true, Ordering::AcqRel);
                                    set_tray_tooltip(&format_tray_tooltip(
                                        snapshot.perf_mode,
                                        snapshot.power_source,
                                    ));
                                    CACHED_SNAPSHOT.with(|slot| {
                                        *slot.borrow_mut() =
                                            Some((*snapshot.clone(), bat.clone(), dl_enabled));
                                    });
                                    let apply_kbd =
                                        kbd_gen >= KBD_MUTATION_GEN.load(Ordering::Acquire);
                                    let apply_cfg =
                                        config_gen >= CONFIG_MUTATION_GEN.load(Ordering::Acquire);
                                    with_active_window(|w| {
                                        apply_snapshot(
                                            w, &snapshot, &bat, dl_enabled, apply_kbd, apply_cfg,
                                        );
                                        if w.window().is_visible() {
                                            apply_monitor_bounds(w, false);
                                            Timer::single_shot(Duration::from_millis(20), || {
                                                reposition_after_layout();
                                            });
                                        }
                                    });
                                    if should_probe_effects {
                                        send_and_update(Request::ProbeKeyboardEffects);
                                    }
                                }
                                Ok(Response::Pong) => {}
                                Ok(Response::Error { message }) => {
                                    warn!("Daemon returned error: {}", message);
                                    with_active_window(|w| {
                                        if !w.get_connected() {
                                            w.set_device_name(SharedString::from(
                                                "BladeHelper — Device Unavailable",
                                            ));
                                        }
                                        w.set_status_message(SharedString::from(format!(
                                            "Error: {}",
                                            message
                                        )));
                                    });
                                    // Re-sync optimistic UI controls back to EC truth on mutation error
                                    if !is_status_poll {
                                        send_and_update(Request::GetStatus);
                                    }
                                }
                                Err(e) => {
                                    debug!("IPC request failed: {}", e);
                                    PROBED_EFFECTS_PID.store(0, Ordering::Release);
                                    set_tray_tooltip("BladeHelper — Service Offline");
                                    CACHED_SNAPSHOT.with(|slot| *slot.borrow_mut() = None);
                                    with_active_window(|w| {
                                        w.set_connected(false);
                                        w.set_device_name(SharedString::from(
                                            "BladeHelper — Service Offline",
                                        ));
                                        w.set_device_subtitle(SharedString::from(format!(
                                            "v{}",
                                            env!("CARGO_PKG_VERSION")
                                        )));
                                        w.set_status_message(SharedString::from(format!(
                                            "Cannot reach bladehelper-daemon ({}). Start the BladeHelperDaemon service and click Retry.",
                                            e
                                        )));
                                    });
                                }
                            });
                        }
                        WorkerCmd::QueryDisplay { display_gen } => {
                            let disp = query_internal_display();
                            let _ = slint::invoke_from_event_loop(move || {
                                if display_gen < DISPLAY_MUTATION_GEN.load(Ordering::Acquire) {
                                    return;
                                }
                                let (changed, layout_changed) = CACHED_DISPLAY.with(|slot| {
                                    let mut guard = slot.borrow_mut();
                                    let changed = guard.as_ref() != Some(&disp);
                                    let layout_changed = guard.as_ref().is_none_or(|prev| {
                                        prev.available != disp.available
                                            || prev.drr_supported != disp.drr_supported
                                    });
                                    *guard = Some(disp.clone());
                                    (changed, layout_changed)
                                });
                                if !changed {
                                    return;
                                }
                                with_active_window(|w| {
                                    apply_display_state_value(w, &disp);
                                    if layout_changed && w.window().is_visible() {
                                        apply_monitor_bounds(w, false);
                                        Timer::single_shot(Duration::from_millis(20), || {
                                            reposition_after_layout();
                                        });
                                    }
                                });
                            });
                        }
                        WorkerCmd::SetDisplayHz { hz, display_gen } => {
                            let err = set_internal_refresh_rate(hz).err();
                            let disp = query_internal_display();
                            let _ = slint::invoke_from_event_loop(move || {
                                if display_gen < DISPLAY_MUTATION_GEN.load(Ordering::Acquire) {
                                    return;
                                }
                                CACHED_DISPLAY.with(|slot| *slot.borrow_mut() = Some(disp.clone()));
                                with_active_window(|w| {
                                    if let Some(ref e) = err {
                                        warn!("Failed to set display refresh rate: {}", e);
                                        if w.get_connected() {
                                            w.set_status_message(SharedString::from(e.as_str()));
                                        }
                                    }
                                    apply_display_state_value(w, &disp);
                                });
                            });
                        }
                        WorkerCmd::SetDisplayDrr {
                            enable,
                            display_gen,
                        } => {
                            let err = set_internal_drr(enable).err();
                            let disp = query_internal_display();
                            let _ = slint::invoke_from_event_loop(move || {
                                if display_gen < DISPLAY_MUTATION_GEN.load(Ordering::Acquire) {
                                    return;
                                }
                                CACHED_DISPLAY.with(|slot| *slot.borrow_mut() = Some(disp.clone()));
                                with_active_window(|w| {
                                    if let Some(ref e) = err {
                                        warn!("Failed to toggle dynamic refresh rate: {}", e);
                                        if w.get_connected() {
                                            w.set_status_message(SharedString::from(e.as_str()));
                                        }
                                    }
                                    apply_display_state_value(w, &disp);
                                });
                            });
                        }
                    }
                }
            });
            tx
        })
    }

    fn apply_display_state() {
        let display_gen = DISPLAY_MUTATION_GEN.load(Ordering::Acquire);
        let _ = worker_tx().send(WorkerCmd::QueryDisplay { display_gen });
    }

    fn send_and_update(request: Request) {
        let kbd_gen = if matches!(
            request,
            Request::SetKeyboardEffect { .. } | Request::SetKeyboardColor { .. }
        ) {
            KBD_MUTATION_GEN.fetch_add(1, Ordering::AcqRel) + 1
        } else {
            KBD_MUTATION_GEN.load(Ordering::Acquire)
        };
        let config_gen = if matches!(request, Request::UpdateConfig { .. }) {
            CONFIG_MUTATION_GEN.fetch_add(1, Ordering::AcqRel) + 1
        } else {
            CONFIG_MUTATION_GEN.load(Ordering::Acquire)
        };
        let _ = worker_tx().send(WorkerCmd::Ipc {
            request,
            kbd_gen,
            config_gen,
        });
    }

    /// Builds a base `DaemonConfig` for UI-initiated `UpdateConfig` requests, clearing
    /// daemon-managed / optional TOML-only fields so a stale `CACHED_SNAPSHOT` can never
    /// overwrite newer keyboard effects or saved lid logo state on the daemon.
    fn base_daemon_config() -> DaemonConfig {
        let mut cfg = CACHED_SNAPSHOT.with(|slot| {
            slot.borrow()
                .as_ref()
                .map(|(snap, _, _)| snap.config.clone())
                .unwrap_or_default()
        });
        cfg.saved_lid_logo_mode = None;
        cfg.ac_keyboard_color = None;
        cfg.battery_keyboard_color = None;
        cfg.ac_keyboard_brightness = None;
        cfg.battery_keyboard_brightness = None;
        cfg.keyboard_effect = None;
        cfg.ac_keyboard_effect = None;
        cfg.battery_keyboard_effect = None;
        cfg.mode_keyboard_effects.clear();
        cfg
    }

    /// Attaches all UI callbacks to a freshly created `MainWindow`.
    fn wire_window_callbacks(ui: &MainWindow, hide_popup: Rc<dyn Fn(bool)>) {
        // Clicking window close (X or Alt+F4) hides/destroys the popup and stops all active timers
        let hide_close = hide_popup.clone();
        ui.window().on_close_requested(move || {
            hide_close(false);
            CloseRequestResponse::KeepWindowShown
        });

        {
            let hide_x = hide_popup.clone();
            ui.on_close_clicked(move || {
                hide_x(false);
            });
        }
        {
            let weak = ui.as_weak();
            ui.on_start_drag(move || {
                // Defer the Win32 modal drag loop out of Slint's pointer-event callback.
                // Running SendMessageW(WM_NCLBUTTONDOWN) synchronously inside TouchArea::pointer-event
                // caused TouchArea to return GrabMouse AFTER the drag ended and WM_LBUTTONUP was
                // already consumed by Windows, leaving the whole window stuck ignoring mouse input.
                let weak_drag = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(w) = weak_drag.upgrade() else { return };
                    // Release Slint's TouchArea grab before entering Windows' modal caption-drag loop
                    w.window()
                        .dispatch_event(slint::platform::WindowEvent::PointerReleased {
                            position: slint::LogicalPosition::new(-1.0, -1.0),
                            button: slint::platform::PointerEventButton::Left,
                        });
                    w.window()
                        .dispatch_event(slint::platform::WindowEvent::PointerExited);

                    IS_DRAGGING.store(true, Ordering::Release);
                    let moved = begin_native_window_drag();
                    IS_DRAGGING.store(false, Ordering::Release);
                    if moved {
                        USER_DRAGGED.store(true, Ordering::Relaxed);
                        TARGET_ANCHOR_MONITOR.with(|slot| *slot.borrow_mut() = None);
                    }

                    // Ensure clean pointer state after the modal drag loop exits
                    w.window()
                        .dispatch_event(slint::platform::WindowEvent::PointerReleased {
                            position: slint::LogicalPosition::new(-1.0, -1.0),
                            button: slint::platform::PointerEventButton::Left,
                        });
                    w.window()
                        .dispatch_event(slint::platform::WindowEvent::PointerExited);

                    if moved {
                        apply_monitor_bounds(&w, false);
                        Timer::single_shot(Duration::from_millis(20), || {
                            clamp_window_to_work_area();
                        });
                    }
                });
            });
        }

        // Wire UI callbacks -> bladehelper-daemon IPC
        ui.on_refresh_clicked(|| {
            send_and_update(Request::ResumeControl);
        });
        ui.on_perf_mode_selected(|idx| {
            send_and_update(Request::SetPerfMode {
                mode: index_to_perf_mode(idx),
            });
        });
        ui.on_cpu_boost_selected(|idx| {
            let boost = match idx {
                0 => CpuBoost::Low,
                1 => CpuBoost::Medium,
                2 => CpuBoost::High,
                3 => CpuBoost::Boost,
                _ => CpuBoost::Overclock,
            };
            send_and_update(Request::SetCpuBoost { boost });
        });
        ui.on_gpu_boost_selected(|idx| {
            let boost = match idx {
                0 => GpuBoost::Low,
                1 => GpuBoost::Medium,
                _ => GpuBoost::High,
            };
            send_and_update(Request::SetGpuBoost { boost });
        });
        {
            let weak = ui.as_weak();
            ui.on_fan_mode_toggled(move |manual| {
                if let Some(w) = weak.upgrade() {
                    let req = if manual {
                        Request::SetFan {
                            mode: FanMode::Manual,
                            rpm: Some(w.get_fan_rpm_target() as u16),
                            gpu_rpm: None,
                        }
                    } else {
                        Request::SetFan {
                            mode: FanMode::Auto,
                            rpm: None,
                            gpu_rpm: None,
                        }
                    };
                    send_and_update(req);
                }
            });
        }
        ui.on_fan_rpm_changed(|rpm| {
            send_and_update(Request::SetFan {
                mode: FanMode::Manual,
                rpm: Some(rpm as u16),
                gpu_rpm: None,
            });
        });
        ui.on_max_fan_toggled(|enable| {
            send_and_update(Request::SetMaxFanSpeed {
                mode: if enable {
                    MaxFanSpeedMode::Enable
                } else {
                    MaxFanSpeedMode::Disable
                },
            });
        });
        {
            let weak = ui.as_weak();
            ui.on_auto_switch_changed(move |enabled, ac_idx, bat_idx| {
                if let Some(w) = weak.upgrade() {
                    let mut config = base_daemon_config();
                    config.auto_switch_power_profile = enabled;
                    config.ac_perf_mode = ac_index_to_perf_mode(ac_idx);
                    config.battery_perf_mode = battery_index_to_perf_mode(bat_idx);
                    config.disable_lid_logo_on_battery = w.get_disable_lid_logo_on_battery();
                    config.switch_refresh_rate_on_battery = w.get_display_switch_on_battery();
                    send_and_update(Request::UpdateConfig { config });
                }
            });
        }
        {
            let weak = ui.as_weak();
            ui.on_battery_care_changed(move |enabled, limit| {
                if let Some(w) = weak.upgrade() {
                    let bcl = if enabled {
                        match BatteryChargeLimit::enabled(limit as u8) {
                            Ok(v) => v,
                            Err(e) => {
                                w.set_status_message(SharedString::from(e.to_string()));
                                return;
                            }
                        }
                    } else {
                        BatteryChargeLimit::disabled()
                    };
                    send_and_update(Request::SetBatteryCare { limit: bcl });
                }
            });
        }
        ui.on_one_time_charge_toggled(|enable| {
            send_and_update(Request::SetOneTimeCharge {
                mode: if enable {
                    OneTimeCharge::Enable
                } else {
                    OneTimeCharge::Disable
                },
            });
        });
        ui.on_keyboard_brightness_changed(|brightness| {
            send_and_update(Request::SetKeyboardBrightness {
                brightness: brightness.clamp(0, 255) as u8,
            });
        });
        {
            let weak = ui.as_weak();
            ui.on_kbd_effect_selected(move |idx| {
                let kind = CACHED_KBD_EFFECTS.with(|slot| {
                    let list = slot.borrow();
                    list.get(idx as usize)
                        .copied()
                        .unwrap_or(KeyboardEffectKind::Static)
                });
                let color1 = SELECTED_KBD_COLOR.with(|slot| slot.get());
                let color2 = SELECTED_KBD_COLOR2.with(|slot| slot.get());
                let speed = SELECTED_KBD_SPEED.with(|slot| slot.get());
                let direction = SELECTED_KBD_DIRECTION.with(|slot| slot.get());
                if let Some(w) = weak.upgrade() {
                    w.set_kbd_effect_uses_color(kind.uses_color());
                    w.set_kbd_effect_uses_color2(kind.uses_secondary_color());
                    w.set_kbd_effect_uses_speed(kind.uses_speed());
                    w.set_kbd_effect_uses_direction(kind == KeyboardEffectKind::Wave);
                    w.set_kbd_effect_speed_index(speed_to_index(speed));
                    w.set_kbd_wave_direction(if direction == WaveDirection::Left {
                        0
                    } else {
                        1
                    });
                }
                let effect = build_effect_from_ui_state(kind, color1, color2, speed, direction);
                send_and_update(Request::SetKeyboardEffect { effect });
            });
        }
        {
            ui.on_kbd_wave_direction_selected(move |dir_idx| {
                let direction = if dir_idx == 0 {
                    WaveDirection::Left
                } else {
                    WaveDirection::Right
                };
                SELECTED_KBD_DIRECTION.with(|slot| slot.set(direction));
                let effect = KeyboardEffect::Wave { direction };
                send_and_update(Request::SetKeyboardEffect { effect });
            });
        }
        {
            let weak = ui.as_weak();
            ui.on_kbd_speed_selected(move |speed_idx| {
                let speed = index_to_speed(speed_idx);
                SELECTED_KBD_SPEED.with(|slot| slot.set(speed));
                let color1 = SELECTED_KBD_COLOR.with(|slot| slot.get());
                let color2 = SELECTED_KBD_COLOR2.with(|slot| slot.get());
                let direction = SELECTED_KBD_DIRECTION.with(|slot| slot.get());
                let kind = weak
                    .upgrade()
                    .map(|w| {
                        let idx = w.get_kbd_effect_index();
                        CACHED_KBD_EFFECTS.with(|slot| {
                            slot.borrow()
                                .get(idx as usize)
                                .copied()
                                .unwrap_or(KeyboardEffectKind::Static)
                        })
                    })
                    .unwrap_or(KeyboardEffectKind::Static);
                if kind.uses_speed() {
                    let effect = build_effect_from_ui_state(kind, color1, color2, speed, direction);
                    send_and_update(Request::SetKeyboardEffect { effect });
                }
            });
        }
        ui.on_focus_active_picker(|| {
            color_picker::focus_active_picker();
        });
        {
            let weak = ui.as_weak();
            ui.on_kbd_color_picker_clicked(move |slot_idx| {
                // If a Color Picker dialog is already open, bring it back to front.
                if MODAL_DIALOG_OPEN.swap(true, Ordering::AcqRel) {
                    color_picker::focus_active_picker();
                    return;
                }

                let opened_kind = weak
                    .upgrade()
                    .map(|w| {
                        w.set_modal_picker_open(true);
                        let idx = w.get_kbd_effect_index();
                        CACHED_KBD_EFFECTS.with(|slot| {
                            slot.borrow()
                                .get(idx as usize)
                                .copied()
                                .unwrap_or(KeyboardEffectKind::Static)
                        })
                    })
                    .unwrap_or(KeyboardEffectKind::Static);

                let cancel_epoch = PICKER_CANCEL_SEQ.load(Ordering::Acquire);
                let initial = if slot_idx == 1 {
                    SELECTED_KBD_COLOR2.with(|slot| slot.get())
                } else {
                    SELECTED_KBD_COLOR.with(|slot| slot.get())
                };
                let hwnd = find_own_bladehelper_hwnd();
                let anchor_rect = if !hwnd.is_null() {
                    let mut r = RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    if unsafe { GetWindowRect(hwnd, &mut r) } != 0 {
                        Some((r.left, r.top, r.right, r.bottom))
                    } else {
                        None
                    }
                } else {
                    None
                };
                let return_hwnd = hwnd as isize;

                // Run ChooseColorW on its own OS thread so it never blocks or re-enters
                // Winit/Slint's event loop (which causes re-entrancy crashes/hangs).
                let weak_pick = weak.clone();
                let spawn_res = std::thread::Builder::new()
                    .name("color-picker".to_string())
                    .spawn(move || {
                        let picked = color_picker::pick_color(initial, anchor_rect, return_hwnd);
                        let delivered = slint::invoke_from_event_loop(move || {
                            let h = find_own_bladehelper_hwnd();
                            if !h.is_null() {
                                unsafe {
                                    SetForegroundWindow(h);
                                }
                            }
                            MODAL_CLOSED_AT.with(|slot| slot.set(Some(Instant::now())));
                            MODAL_DIALOG_OPEN.store(false, Ordering::Release);
                            if let Some(w) = weak_pick.upgrade() {
                                w.set_modal_picker_open(false);
                            }

                            // Ignore pick if popup was hidden or Dynamic Lighting took over mid-pick
                            if PICKER_CANCEL_SEQ.load(Ordering::Acquire) != cancel_epoch {
                                return;
                            }
                            let dl_now = CACHED_SNAPSHOT
                                .with(|slot| slot.borrow().as_ref().is_some_and(|(_, _, dl)| *dl));
                            if dl_now {
                                return;
                            }

                            if let Some(rgb) = picked {
                                if slot_idx == 1 {
                                    SELECTED_KBD_COLOR2.with(|slot| slot.set(rgb));
                                } else {
                                    SELECTED_KBD_COLOR.with(|slot| slot.set(rgb));
                                }
                                let color1 = SELECTED_KBD_COLOR.with(|slot| slot.get());
                                let color2 = SELECTED_KBD_COLOR2.with(|slot| slot.get());
                                let speed = SELECTED_KBD_SPEED.with(|slot| slot.get());
                                let direction = SELECTED_KBD_DIRECTION.with(|slot| slot.get());
                                if let Some(w) = weak_pick.upgrade() {
                                    if slot_idx == 1 {
                                        w.set_kbd_color2(Color::from_rgb_u8(rgb.r, rgb.g, rgb.b));
                                        w.set_kbd_color2_text(format_color_accessible_text(
                                            rgb, true,
                                        ));
                                    } else {
                                        w.set_kbd_color(Color::from_rgb_u8(rgb.r, rgb.g, rgb.b));
                                        w.set_kbd_color_text(format_color_accessible_text(
                                            rgb, false,
                                        ));
                                    }
                                }
                                let effect = build_effect_from_ui_state(
                                    opened_kind,
                                    color1,
                                    color2,
                                    speed,
                                    direction,
                                );
                                send_and_update(Request::SetKeyboardEffect { effect });
                            }
                        });
                        if delivered.is_err() {
                            MODAL_DIALOG_OPEN.store(false, Ordering::Release);
                        }
                    });
                if spawn_res.is_err() {
                    MODAL_DIALOG_OPEN.store(false, Ordering::Release);
                    if let Some(w) = weak.upgrade() {
                        w.set_modal_picker_open(false);
                    }
                }
            });
        }
        ui.on_fn_key_selected(|idx| {
            let mode = if idx == 1 {
                FnKeyMode::Multimedia
            } else {
                FnKeyMode::Function
            };
            send_and_update(Request::SetFnKeyMode { mode });
        });
        ui.on_logo_selected(|idx| {
            let mode = match idx {
                1 => LogoMode::Static,
                2 => LogoMode::Breathing,
                _ => LogoMode::Off,
            };
            send_and_update(Request::SetLogoMode { mode });
        });
        {
            let weak = ui.as_weak();
            ui.on_disable_lid_logo_on_battery_toggled(move |disable| {
                if let Some(w) = weak.upgrade() {
                    let mut config = base_daemon_config();
                    config.auto_switch_power_profile = w.get_auto_switch_power();
                    config.ac_perf_mode = ac_index_to_perf_mode(w.get_ac_profile_index());
                    config.battery_perf_mode =
                        battery_index_to_perf_mode(w.get_battery_profile_index());
                    config.disable_lid_logo_on_battery = disable;
                    config.switch_refresh_rate_on_battery = w.get_display_switch_on_battery();
                    send_and_update(Request::UpdateConfig { config });
                }
            });
        }
        {
            let hide_dl = hide_popup.clone();
            ui.on_open_dynamic_lighting(move || {
                let op: Vec<u16> = "open\0".encode_utf16().collect();
                let uri: Vec<u16> = "ms-settings:personalization-lighting\0"
                    .encode_utf16()
                    .collect();
                unsafe {
                    ShellExecuteW(
                        std::ptr::null_mut(),
                        op.as_ptr(),
                        uri.as_ptr(),
                        std::ptr::null(),
                        std::ptr::null(),
                        SW_SHOWNORMAL,
                    );
                }
                hide_dl(false);
            });
        }
        ui.on_display_refresh_rate_selected(|hz| {
            let display_gen = DISPLAY_MUTATION_GEN.fetch_add(1, Ordering::AcqRel) + 1;
            let _ = worker_tx().send(WorkerCmd::SetDisplayHz {
                hz: hz as u32,
                display_gen,
            });
        });
        ui.on_display_drr_toggled(|enable| {
            let display_gen = DISPLAY_MUTATION_GEN.fetch_add(1, Ordering::AcqRel) + 1;
            let _ = worker_tx().send(WorkerCmd::SetDisplayDrr {
                enable,
                display_gen,
            });
        });
        {
            let weak = ui.as_weak();
            ui.on_display_switch_on_battery_toggled(move |enable| {
                if let Some(w) = weak.upgrade() {
                    let mut config = base_daemon_config();
                    config.auto_switch_power_profile = w.get_auto_switch_power();
                    config.ac_perf_mode = ac_index_to_perf_mode(w.get_ac_profile_index());
                    config.battery_perf_mode =
                        battery_index_to_perf_mode(w.get_battery_profile_index());
                    config.disable_lid_logo_on_battery = w.get_disable_lid_logo_on_battery();
                    config.switch_refresh_rate_on_battery = enable;
                    DISPLAY_MUTATION_GEN.fetch_add(1, Ordering::AcqRel);
                    send_and_update(Request::UpdateConfig { config });
                    apply_display_state();
                    // Re-query shortly after async daemon display worker completes on battery
                    Timer::single_shot(Duration::from_millis(600), || {
                        apply_display_state();
                    });
                }
            });
        }
    }

    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

        // Single-instance guard: if already running, signal existing instance to show UI and exit
        let Some(instance_guard) = SingleInstanceGuard::acquire_or_signal_existing() else {
            return Ok(());
        };

        // Create only the tray icon at startup; MainWindow (and its HWND/GPU surface) is
        // created lazily on open and destroyed on close to keep idle memory minimal.
        let (tray, tray_ids) = create_tray()?;
        TRAY_ICON.with(|slot| *slot.borrow_mut() = Some(tray));
        let shutdown_window = ShutdownWindow::create();

        // Track when the popup was shown, whether it gained foreground focus, and
        // create timers/hide_popup FIRST so every hide path (X, Escape, Alt+F4, links) stops timers!
        let shown_at: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));
        let ever_focused: Rc<Cell<bool>> = Rc::new(Cell::new(false));
        let focus_timer = Rc::new(Timer::default());
        let poll_timer = Rc::new(Timer::default());
        let hidden_at: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));

        let hide_popup: Rc<dyn Fn(bool)> = {
            let shown = shown_at.clone();
            let focused = ever_focused.clone();
            let hidden = hidden_at.clone();
            let ft = focus_timer.clone();
            let pt = poll_timer.clone();
            Rc::new(move |record_auto_hide: bool| {
                shown.set(None);
                focused.set(false);
                TARGET_ANCHOR_MONITOR.with(|slot| *slot.borrow_mut() = None);
                if record_auto_hide {
                    hidden.set(Some(Instant::now()));
                }
                ft.stop();
                pt.stop();

                // Close any open native Color Picker dialog so it is never orphaned as HWND_TOPMOST
                if MODAL_DIALOG_OPEN.load(Ordering::Acquire) {
                    PICKER_CANCEL_SEQ.fetch_add(1, Ordering::AcqRel);
                    color_picker::close_active_picker();
                }

                with_active_window(|w| {
                    // Cancel any active slider drag before synthetic pointer release
                    w.set_drag_cancel_seq(w.get_drag_cancel_seq().wrapping_add(1));
                    w.window()
                        .dispatch_event(slint::platform::WindowEvent::PointerReleased {
                            position: slint::LogicalPosition::new(-1.0, -1.0),
                            button: slint::platform::PointerEventButton::Left,
                        });
                    w.window()
                        .dispatch_event(slint::platform::WindowEvent::PointerExited);
                });
                destroy_active_window();
            })
        };

        type ClickPoint = (i32, i32);
        type PopupAction = Rc<dyn Fn(Option<ClickPoint>)>;

        let show_popup: PopupAction = {
            let shown = shown_at.clone();
            let focused = ever_focused.clone();
            let ft = focus_timer.clone();
            let pt = poll_timer.clone();
            let hide_for_win = hide_popup.clone();
            Rc::new(move |click_pos: Option<(i32, i32)>| {
                USER_DRAGGED.store(false, Ordering::Relaxed);

                // Resolve and pin the target monitor BEFORE MainWindow::new()/show() so slow GPU
                // initialization or post-click mouse movement can never send the flyout to the wrong monitor.
                let anchor = click_pos
                    .and_then(point_monitor_metrics)
                    .or_else(cursor_monitor_metrics);
                TARGET_ANCHOR_MONITOR.with(|slot| *slot.borrow_mut() = anchor);

                // Create a fresh MainWindow on demand
                let already_exists = ACTIVE_WINDOW.with(|slot| slot.borrow().is_some());
                if !already_exists {
                    let ui = match MainWindow::new() {
                        Ok(w) => w,
                        Err(e) => {
                            error!("Failed to create MainWindow: {}", e);
                            return;
                        }
                    };
                    wire_window_callbacks(&ui, hide_for_win.clone());
                    // Pre-populate immediately from last cached telemetry (no blank flash)
                    CACHED_SNAPSHOT.with(|slot| {
                        if let Some((ref snap, ref bat, dl_enabled)) = *slot.borrow() {
                            apply_snapshot(&ui, snap, bat, dl_enabled, true, true);
                        }
                    });
                    CACHED_DISPLAY.with(|slot| {
                        if let Some(ref disp) = *slot.borrow() {
                            apply_display_state_value(&ui, disp);
                        }
                    });
                    ACTIVE_WINDOW.with(|slot| *slot.borrow_mut() = Some(ui));
                }

                send_and_update(Request::GetStatus);
                apply_display_state();
                let mut shown_ok = false;
                with_active_window(|w| {
                    if let Some((work_area, target_dpi)) = anchor {
                        apply_monitor_bounds_for(w, work_area, target_dpi);
                        // Pre-position on the target monitor before show() so Winit creates the
                        // HWND on the right monitor/DPI/GPU immediately.
                        let est_w = ((436 * target_dpi) / 96) as i32;
                        let est_h = ((560 * target_dpi) / 96).min(work_area.height() as u32) as i32;
                        let (pre_x, pre_y) = compute_flyout_position(
                            work_area, est_w, est_h, target_dpi, target_dpi,
                        );
                        w.window()
                            .set_position(slint::PhysicalPosition::new(pre_x, pre_y));
                    } else {
                        apply_monitor_bounds(w, true);
                    }
                    match w.show() {
                        Ok(()) => {
                            w.invoke_focus_root();
                            shown_ok = true;
                        }
                        Err(e) => {
                            error!("Failed to show window: {}", e);
                        }
                    }
                });
                if !shown_ok {
                    destroy_active_window();
                    return;
                }

                position_and_focus_window(true);
                // Re-anchor once Slint settles its laid-out preferred height on the target monitor
                for delay_ms in [20u64, 80u64] {
                    Timer::single_shot(Duration::from_millis(delay_ms), move || {
                        if USER_DRAGGED.load(Ordering::Relaxed) {
                            return;
                        }
                        with_active_window(|w2| {
                            apply_monitor_bounds(w2, false);
                        });
                        position_and_focus_window(delay_ms == 20);
                    });
                }
                shown.set(Some(Instant::now()));
                focused.set(false);

                // Start focus-loss watcher only while popup is visible
                let shown_f = shown.clone();
                let focused_f = focused.clone();
                let hide_f = hide_for_win.clone();
                ft.start(TimerMode::Repeated, Duration::from_millis(120), move || {
                    if MODAL_DIALOG_OPEN.load(Ordering::Acquire) {
                        return;
                    }
                    // Allow a brief grace window after closing a modal dialog for Windows to hand
                    // foreground focus back to BladeHelper so focus-loss auto-hide never fires prematurely.
                    if let Some(closed_at) = MODAL_CLOSED_AT.with(|slot| slot.get()) {
                        if closed_at.elapsed() < Duration::from_millis(350) {
                            return;
                        }
                        MODAL_CLOSED_AT.with(|slot| slot.set(None));
                    }
                    if let Some(t) = shown_f.get() {
                        if is_own_window_foreground() {
                            focused_f.set(true);
                        } else if focused_f.get() && t.elapsed() > Duration::from_millis(200) {
                            hide_f(true);
                        }
                    }
                });

                // Start telemetry refresh (2.5s) only while popup is visible
                pt.start(TimerMode::Repeated, Duration::from_millis(2500), || {
                    let visible = ACTIVE_WINDOW.with(|slot| {
                        slot.borrow()
                            .as_ref()
                            .is_some_and(|w| w.window().is_visible())
                    });
                    if visible {
                        send_and_update(Request::GetStatus);
                        apply_display_state();
                    }
                });
            })
        };

        // Re-enable daemon control & warm cached snapshot/tooltip once the event loop starts
        // (without creating MainWindow when launched --minimized at boot)
        let start_minimized = std::env::args().any(|a| a == "--minimized" || a == "--tray");
        let show_startup = show_popup.clone();
        Timer::single_shot(Duration::from_millis(10), move || {
            send_and_update(Request::ResumeControl);
            if !start_minimized {
                show_startup(None);
            } else {
                apply_display_state();
            }
        });

        // Register UI-thread callbacks in thread_local so event-driven OS callbacks
        // (zero idle polling!) can invoke show/toggle cleanly on the Slint event loop.
        thread_local! {
            static SHOW_CB: RefCell<Option<PopupAction>> = const { RefCell::new(None) };
            static TOGGLE_CB: RefCell<Option<PopupAction>> = const { RefCell::new(None) };
            static HOVER_REFRESH_CB: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
        }

        {
            SHOW_CB.with(|slot| *slot.borrow_mut() = Some(show_popup.clone()));

            let display_change_timer = Rc::new(Timer::default());
            let dct = display_change_timer.clone();
            let display_change_rc: Rc<dyn Fn()> = Rc::new(move || {
                // Debounce bursts of WM_DISPLAYCHANGE during dock/undock or Win+P transitions
                dct.start(TimerMode::SingleShot, Duration::from_millis(500), || {
                    send_and_update(Request::DisplayTopologyChanged);
                    apply_display_state();
                });
            });
            DISPLAY_CHANGE_CB.with(|slot| *slot.borrow_mut() = Some(display_change_rc));

            let last_hover_refresh: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));
            let hover_rc: Rc<dyn Fn()> = Rc::new(move || {
                if let Some(prev) = last_hover_refresh.get() {
                    if prev.elapsed() < Duration::from_secs(2) {
                        return;
                    }
                }
                last_hover_refresh.set(Some(Instant::now()));
                send_and_update(Request::GetStatus);
            });
            HOVER_REFRESH_CB.with(|slot| *slot.borrow_mut() = Some(hover_rc));

            let hidden_toggle = hidden_at.clone();
            let hide_toggle = hide_popup.clone();
            let show_toggle = show_popup.clone();
            let toggle_rc: PopupAction = Rc::new(move |click_pos| {
                // Prevent bounce-back when focus-loss auto-hid the popup on tray mouse-down
                if let Some(h) = hidden_toggle.get() {
                    if h.elapsed() < Duration::from_millis(300) {
                        hidden_toggle.set(None);
                        return;
                    }
                }
                let is_open = ACTIVE_WINDOW.with(|slot| {
                    slot.borrow()
                        .as_ref()
                        .is_some_and(|w| w.window().is_visible())
                });
                if is_open {
                    hide_toggle(false);
                } else {
                    show_toggle(click_pos);
                }
            });
            TOGGLE_CB.with(|slot| *slot.borrow_mut() = Some(toggle_rc));
        }

        // Event-driven single-instance wake (blocking WaitForSingleObject, zero idle wakeups)
        instance_guard.spawn_show_listener(|| {
            let _ = slint::invoke_from_event_loop(|| {
                SHOW_CB.with(|slot| {
                    if let Some(cb) = slot.borrow().as_ref() {
                        cb(None);
                    }
                });
            });
        });

        // Event-driven tray icon left-click & hover-refresh handler (zero idle polling!)
        TrayIconEvent::set_event_handler(Some(|event| match event {
            TrayIconEvent::Click {
                position,
                rect,
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } => {
                let click_pos = if position.x != 0.0 || position.y != 0.0 {
                    Some((position.x.round() as i32, position.y.round() as i32))
                } else if rect.size.width > 0 || rect.size.height > 0 {
                    Some((
                        (rect.position.x + (rect.size.width as f64) / 2.0).round() as i32,
                        (rect.position.y + (rect.size.height as f64) / 2.0).round() as i32,
                    ))
                } else {
                    None
                };
                let _ = slint::invoke_from_event_loop(move || {
                    TOGGLE_CB.with(|slot| {
                        if let Some(cb) = slot.borrow().as_ref() {
                            cb(click_pos);
                        }
                    });
                });
            }
            TrayIconEvent::Enter { .. } => {
                let _ = slint::invoke_from_event_loop(|| {
                    HOVER_REFRESH_CB.with(|slot| {
                        if let Some(cb) = slot.borrow().as_ref() {
                            cb();
                        }
                    });
                });
            }
            _ => {}
        }));

        // Event-driven tray context menu handler (zero idle polling!)
        let show_id = tray_ids.show;
        let quit_id = tray_ids.quit;
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            if event.id == show_id {
                let _ = slint::invoke_from_event_loop(|| {
                    SHOW_CB.with(|slot| {
                        if let Some(cb) = slot.borrow().as_ref() {
                            cb(None);
                        }
                    });
                });
            } else if event.id == quit_id {
                // Close any active native Color Picker before tearing down the event loop
                PICKER_CANCEL_SEQ.fetch_add(1, Ordering::AcqRel);
                color_picker::close_active_picker();
                // Non-blocking exit: restore descriptor exit mode on a background thread then quit
                std::thread::spawn(|| {
                    let _ = ipc::send_default_request(&Request::RestoreExitMode);
                    let _ = slint::invoke_from_event_loop(|| {
                        let _ = slint::quit_event_loop();
                    });
                });
            }
        })));

        // Keep event loop alive even when window is hidden to tray
        slint::run_event_loop_until_quit()?;
        destroy_active_window();
        DISPLAY_CHANGE_CB.with(|slot| *slot.borrow_mut() = None);
        TRAY_ICON.with(|slot| *slot.borrow_mut() = None);
        drop(shutdown_window);
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn shutdown_window_handles_close_and_session_end_without_matching_flyout_hwnd() {
            let sw = ShutdownWindow::create().expect("ShutdownWindow should be created");
            assert!(!sw.hwnd.is_null());
            assert_ne!(
                find_own_bladehelper_hwnd(),
                sw.hwnd,
                "ShutdownWindow must never be mistaken for the BladeHelper flyout window"
            );

            unsafe {
                assert_eq!(SendMessageW(sw.hwnd, WM_DISPLAYCHANGE, 32, 0), 0);
                assert_eq!(SendMessageW(sw.hwnd, WM_QUERYENDSESSION, 0, 0), 1);
                assert_eq!(SendMessageW(sw.hwnd, WM_CLOSE, 0, 0), 0);
                assert_eq!(SendMessageW(sw.hwnd, WM_ENDSESSION, 1, 0), 0);
            }

            drop(sw);

            // Dropping should unregister the window class so recreation succeeds cleanly.
            let sw2 = ShutdownWindow::create().expect("ShutdownWindow should recreate after drop");
            assert!(!sw2.hwnd.is_null());
        }
    }
}

#[cfg(windows)]
fn main() {
    if let Err(e) = app::run() {
        eprintln!("bladehelper-win error: {}", e);
        std::process::exit(1);
    }
}
