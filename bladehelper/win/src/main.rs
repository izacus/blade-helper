#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("bladehelper-win is only supported on Windows.");
}

#[cfg(windows)]
mod app {
    use bladehelper_core::{ipc, DaemonConfig, DeviceSnapshot, Request, Response};
    use bladehelper_win::battery_power::{read_battery_telemetry, BatteryTelemetry};
    use bladehelper_win::capabilities::UiCapabilities;
    use bladehelper_win::display::{
        query_internal_display, set_internal_drr, set_internal_refresh_rate, InternalDisplayState,
    };
    use bladehelper_win::tray::{create_tray, format_tray_tooltip};
    use bladehelper_win::window_layout::{
        compute_clamped_position, compute_flyout_position, compute_logical_bounds, ease_out_alpha,
        PhysicalRect,
    };
    use librazer::types::{
        BatteryChargeLimit, CpuBoost, FanMode, FnKeyMode, GpuBoost, LogoMode, MaxFanSpeedMode,
        OneTimeCharge, PerfMode, PowerSource,
    };
    use log::{debug, error, warn};
    use slint::{CloseRequestResponse, ComponentHandle, SharedString, Timer, TimerMode};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, OnceLock};
    use std::time::{Duration, Instant};
    use tray_icon::{menu::MenuEvent, MouseButton, MouseButtonState, TrayIcon, TrayIconEvent};
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, POINT, RECT,
        WAIT_OBJECT_0,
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
        AllowSetForegroundWindow, EnumWindows, GetCursorPos, GetForegroundWindow, GetWindowLongW,
        GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, SendMessageW, SetForegroundWindow,
        SetLayeredWindowAttributes, SetWindowLongW, SetWindowPos, SystemParametersInfoW, ASFW_ANY,
        GWL_EXSTYLE, HTCAPTION, LWA_ALPHA, SPI_GETCLIENTAREAANIMATION, SPI_GETWORKAREA,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNORMAL,
        WM_NCLBUTTONDOWN, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    };

    /// Set to true when the user manually drags the flyout; reset to false when re-opened from tray.
    static USER_DRAGGED: AtomicBool = AtomicBool::new(false);

    const SINGLE_INSTANCE_MUTEX: &str = "Local\\BladeHelperWinSingleInstance\0";
    const SHOW_WINDOW_EVENT: &str = "Local\\BladeHelperWinShowEvent\0";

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

    /// Returns the work area and effective DPI of the monitor currently containing the cursor
    /// (falling back to the primary monitor's work area at 96 DPI).
    fn cursor_monitor_metrics() -> Option<(PhysicalRect, u32)> {
        unsafe {
            let mut pt = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut pt) != 0 {
                let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                if let Some(m) = monitor_work_area_and_dpi(hmon) {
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

    /// Updates `MainWindow`'s max logical width/height so the flyout never overflows the target
    /// monitor's work area at any DPI scaling factor (100%–300%).
    fn apply_monitor_bounds(ui: &MainWindow, use_cursor_monitor: bool) {
        let metrics = if use_cursor_monitor {
            cursor_monitor_metrics()
        } else {
            let hwnd = find_own_bladehelper_hwnd();
            window_monitor_metrics(hwnd).or_else(cursor_monitor_metrics)
        };
        if let Some((work_area, dpi)) = metrics {
            let bounds = compute_logical_bounds(work_area, dpi);
            ui.set_max_window_width(bounds.max_width);
            ui.set_max_window_height(bounds.max_height);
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

    /// Returns `true` if Windows "Animation effects" are enabled in system settings.
    fn animations_enabled() -> bool {
        let mut enabled: i32 = 1;
        unsafe {
            let _ = SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut enabled as *mut i32).cast(),
                0,
            );
        }
        enabled != 0
    }

    /// Sets the layered window opacity (`0..=255`).
    fn set_window_alpha(hwnd: HWND, alpha: u8) {
        if hwnd.is_null() {
            return;
        }
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
        }
    }

    /// Applies Windows 11 rounded corners, `WS_EX_TOOLWINDOW` (hides from Taskbar/Alt+Tab),
    /// and `WS_EX_LAYERED` (enables smooth DWM fade-in/fade-out transitions).
    fn apply_win11_flyout_style(hwnd: HWND) {
        if hwnd.is_null() {
            return;
        }
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            let desired =
                (ex | WS_EX_TOOLWINDOW as i32 | WS_EX_LAYERED as i32) & !(WS_EX_APPWINDOW as i32);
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

    /// Positions the popup near the bottom-right corner of the target monitor (cursor monitor
    /// on open, or current window monitor on dynamic height resize), clamped strictly inside `rcWork`
    /// with DPI-scaled margins and cross-monitor mixed-DPI projection.
    fn position_and_focus_window(use_cursor_monitor: bool, focus: bool) {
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
            let metrics = if use_cursor_monitor {
                cursor_monitor_metrics()
            } else {
                window_monitor_metrics(hwnd).or_else(cursor_monitor_metrics)
            };
            if let Some((work_area, target_dpi)) = metrics {
                if GetWindowRect(hwnd, &mut win_rect) != 0 {
                    let win_w = win_rect.right - win_rect.left;
                    let win_h = win_rect.bottom - win_rect.top;
                    let current_dpi = GetDpiForWindow(hwnd);
                    let (x, y) =
                        compute_flyout_position(work_area, win_w, win_h, current_dpi, target_dpi);
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        x,
                        y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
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
        if USER_DRAGGED.load(Ordering::Relaxed) {
            clamp_window_to_work_area();
        } else {
            position_and_focus_window(false, false);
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
        static LAST_TOOLTIP: RefCell<String> = const { RefCell::new(String::new()) };
        static ACTIVE_WINDOW: RefCell<Option<MainWindow>> = const { RefCell::new(None) };
        static CACHED_SNAPSHOT: RefCell<Option<(DeviceSnapshot, BatteryTelemetry)>> =
            const { RefCell::new(None) };
        static CACHED_DISPLAY: RefCell<Option<InternalDisplayState>> = const { RefCell::new(None) };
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

    fn apply_snapshot(ui: &MainWindow, snap: &DeviceSnapshot, bat: &BatteryTelemetry) {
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
        ui.set_has_fn_key_row(caps.has_fn_key_row);
        ui.set_has_lid_logo(caps.has_lighting_section);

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
        Ipc { request: Request },
        QueryDisplay,
        SetDisplayHz { hz: u32 },
        SetDisplayDrr { enable: bool },
    }

    static WORKER_TX: OnceLock<mpsc::Sender<WorkerCmd>> = OnceLock::new();

    fn worker_tx() -> &'static mpsc::Sender<WorkerCmd> {
        WORKER_TX.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<WorkerCmd>();
            std::thread::spawn(move || {
                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        WorkerCmd::Ipc { request } => {
                            let is_status_poll = matches!(request, Request::GetStatus);
                            let res = ipc::send_default_request(&request);
                            let bat = if matches!(res, Ok(Response::Status { .. })) {
                                Some(read_battery_telemetry())
                            } else {
                                None
                            };
                            let _ = slint::invoke_from_event_loop(move || match res {
                                Ok(Response::Status { snapshot }) => {
                                    let bat = bat.unwrap_or_default();
                                    set_tray_tooltip(&format_tray_tooltip(
                                        snapshot.perf_mode,
                                        snapshot.power_source,
                                    ));
                                    CACHED_SNAPSHOT.with(|slot| {
                                        *slot.borrow_mut() = Some((*snapshot.clone(), bat.clone()));
                                    });
                                    with_active_window(|w| {
                                        apply_snapshot(w, &snapshot, &bat);
                                        if w.window().is_visible() {
                                            apply_monitor_bounds(w, false);
                                            Timer::single_shot(Duration::from_millis(20), || {
                                                reposition_after_layout();
                                            });
                                        }
                                    });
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
                        WorkerCmd::QueryDisplay => {
                            let disp = query_internal_display();
                            let _ = slint::invoke_from_event_loop(move || {
                                CACHED_DISPLAY.with(|slot| *slot.borrow_mut() = Some(disp.clone()));
                                with_active_window(|w| {
                                    apply_display_state_value(w, &disp);
                                    if w.window().is_visible() {
                                        apply_monitor_bounds(w, false);
                                        Timer::single_shot(Duration::from_millis(20), || {
                                            reposition_after_layout();
                                        });
                                    }
                                });
                            });
                        }
                        WorkerCmd::SetDisplayHz { hz } => {
                            let err = set_internal_refresh_rate(hz).err();
                            let disp = query_internal_display();
                            let _ = slint::invoke_from_event_loop(move || {
                                CACHED_DISPLAY.with(|slot| *slot.borrow_mut() = Some(disp.clone()));
                                with_active_window(|w| {
                                    if let Some(ref e) = err {
                                        warn!("Failed to set display refresh rate: {}", e);
                                        w.set_status_message(SharedString::from(e.as_str()));
                                    }
                                    apply_display_state_value(w, &disp);
                                });
                            });
                        }
                        WorkerCmd::SetDisplayDrr { enable } => {
                            let err = set_internal_drr(enable).err();
                            let disp = query_internal_display();
                            let _ = slint::invoke_from_event_loop(move || {
                                CACHED_DISPLAY.with(|slot| *slot.borrow_mut() = Some(disp.clone()));
                                with_active_window(|w| {
                                    if let Some(ref e) = err {
                                        warn!("Failed to toggle dynamic refresh rate: {}", e);
                                        w.set_status_message(SharedString::from(e.as_str()));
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
        let _ = worker_tx().send(WorkerCmd::QueryDisplay);
    }

    fn send_and_update(request: Request) {
        let _ = worker_tx().send(WorkerCmd::Ipc { request });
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

                    let moved = begin_native_window_drag();
                    if moved {
                        USER_DRAGGED.store(true, Ordering::Relaxed);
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
                    let config = DaemonConfig {
                        auto_switch_power_profile: enabled,
                        ac_perf_mode: ac_index_to_perf_mode(ac_idx),
                        battery_perf_mode: battery_index_to_perf_mode(bat_idx),
                        poll_interval_ms: 2000,
                        disable_lid_logo_on_battery: w.get_disable_lid_logo_on_battery(),
                        ..DaemonConfig::default()
                    };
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
                    let config = DaemonConfig {
                        auto_switch_power_profile: w.get_auto_switch_power(),
                        ac_perf_mode: ac_index_to_perf_mode(w.get_ac_profile_index()),
                        battery_perf_mode: battery_index_to_perf_mode(
                            w.get_battery_profile_index(),
                        ),
                        poll_interval_ms: 2000,
                        disable_lid_logo_on_battery: disable,
                        ..DaemonConfig::default()
                    };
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
            let _ = worker_tx().send(WorkerCmd::SetDisplayHz { hz: hz as u32 });
        });
        ui.on_display_drr_toggled(|enable| {
            let _ = worker_tx().send(WorkerCmd::SetDisplayDrr { enable });
        });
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

        // Track when the popup was shown, whether it gained foreground focus, and
        // create timers/hide_popup FIRST so every hide path (X, Escape, Alt+F4, links) stops timers!
        let shown_at: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));
        let ever_focused: Rc<Cell<bool>> = Rc::new(Cell::new(false));
        let focus_timer = Rc::new(Timer::default());
        let poll_timer = Rc::new(Timer::default());
        let anim_timer = Rc::new(Timer::default());
        let hidden_at: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));

        let hide_popup: Rc<dyn Fn(bool)> = {
            let shown = shown_at.clone();
            let focused = ever_focused.clone();
            let hidden = hidden_at.clone();
            let ft = focus_timer.clone();
            let pt = poll_timer.clone();
            let at = anim_timer.clone();
            Rc::new(move |record_auto_hide: bool| {
                shown.set(None);
                focused.set(false);
                if record_auto_hide {
                    hidden.set(Some(Instant::now()));
                }
                ft.stop();
                pt.stop();
                at.stop();

                let mut is_visible = false;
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
                    is_visible = w.window().is_visible();
                });
                if !is_visible {
                    destroy_active_window();
                    return;
                }
                let hwnd = find_own_bladehelper_hwnd();
                if animations_enabled() && !hwnd.is_null() {
                    let start = Instant::now();
                    let dur = Duration::from_millis(80);
                    let at_inner = at.clone();
                    at.start(TimerMode::Repeated, Duration::from_millis(16), move || {
                        let t = start.elapsed().as_secs_f32() / dur.as_secs_f32();
                        let h = find_own_bladehelper_hwnd();
                        if t >= 1.0 {
                            at_inner.stop();
                            set_window_alpha(h, 0);
                            destroy_active_window();
                        } else {
                            set_window_alpha(h, ease_out_alpha(t, 255, 0));
                        }
                    });
                } else {
                    destroy_active_window();
                }
            })
        };

        let show_popup: Rc<dyn Fn()> = {
            let shown = shown_at.clone();
            let focused = ever_focused.clone();
            let ft = focus_timer.clone();
            let pt = poll_timer.clone();
            let at = anim_timer.clone();
            let hide_for_win = hide_popup.clone();
            Rc::new(move || {
                at.stop();
                USER_DRAGGED.store(false, Ordering::Relaxed);

                // Create a fresh MainWindow on demand (reusing only if mid-fade-out)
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
                        if let Some((ref snap, ref bat)) = *slot.borrow() {
                            apply_snapshot(&ui, snap, bat);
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
                let animate = animations_enabled();
                let mut shown_ok = false;
                with_active_window(|w| {
                    apply_monitor_bounds(w, true);
                    let pre_hwnd = find_own_bladehelper_hwnd();
                    if !pre_hwnd.is_null() {
                        apply_win11_flyout_style(pre_hwnd);
                        set_window_alpha(pre_hwnd, if animate { 0 } else { 255 });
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

                position_and_focus_window(true, true);
                let hwnd = find_own_bladehelper_hwnd();
                if animate && !hwnd.is_null() {
                    set_window_alpha(hwnd, 0);
                    let start = Instant::now();
                    let dur = Duration::from_millis(110);
                    let at_inner = at.clone();
                    at.start(TimerMode::Repeated, Duration::from_millis(16), move || {
                        let t = start.elapsed().as_secs_f32() / dur.as_secs_f32();
                        let h = find_own_bladehelper_hwnd();
                        if t >= 1.0 {
                            set_window_alpha(h, 255);
                            at_inner.stop();
                        } else {
                            set_window_alpha(h, ease_out_alpha(t, 0, 255));
                        }
                    });
                } else {
                    set_window_alpha(hwnd, 255);
                }
                Timer::single_shot(Duration::from_millis(30), || {
                    with_active_window(|w2| {
                        apply_monitor_bounds(w2, false);
                    });
                    position_and_focus_window(false, true);
                });
                shown.set(Some(Instant::now()));
                focused.set(false);

                // Start focus-loss watcher only while popup is visible
                let shown_f = shown.clone();
                let focused_f = focused.clone();
                let hide_f = hide_for_win.clone();
                ft.start(TimerMode::Repeated, Duration::from_millis(120), move || {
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
            apply_display_state();
            if !start_minimized {
                show_startup();
            }
        });

        // Register UI-thread callbacks in thread_local so event-driven OS callbacks
        // (zero idle polling!) can invoke show/toggle cleanly on the Slint event loop.
        thread_local! {
            static SHOW_CB: RefCell<Option<Rc<dyn Fn()>>> = RefCell::new(None);
            static TOGGLE_CB: RefCell<Option<Rc<dyn Fn()>>> = RefCell::new(None);
            static HOVER_REFRESH_CB: RefCell<Option<Rc<dyn Fn()>>> = RefCell::new(None);
        }

        {
            SHOW_CB.with(|slot| *slot.borrow_mut() = Some(show_popup.clone()));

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
            let toggle_rc: Rc<dyn Fn()> = Rc::new(move || {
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
                    show_toggle();
                }
            });
            TOGGLE_CB.with(|slot| *slot.borrow_mut() = Some(toggle_rc));
        }

        // Event-driven single-instance wake (blocking WaitForSingleObject, zero idle wakeups)
        instance_guard.spawn_show_listener(|| {
            let _ = slint::invoke_from_event_loop(|| {
                SHOW_CB.with(|slot| {
                    if let Some(cb) = slot.borrow().as_ref() {
                        cb();
                    }
                });
            });
        });

        // Event-driven tray icon left-click & hover-refresh handler (zero idle polling!)
        TrayIconEvent::set_event_handler(Some(|event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } => {
                let _ = slint::invoke_from_event_loop(|| {
                    TOGGLE_CB.with(|slot| {
                        if let Some(cb) = slot.borrow().as_ref() {
                            cb();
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
                            cb();
                        }
                    });
                });
            } else if event.id == quit_id {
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
        Ok(())
    }
}

#[cfg(windows)]
fn main() {
    if let Err(e) = app::run() {
        eprintln!("bladehelper-win error: {}", e);
        std::process::exit(1);
    }
}
