//! Asynchronous, non-blocking internal display refresh-rate switcher for `bladehelper-daemon`.
//!
//! All display operations run on a single dedicated background worker thread using a
//! 1-slot latest-wins coalescing queue, so `Mutex<DeviceController>`, IPC threads,
//! `PowerMonitor`, S0 suspend handlers, and SCM shutdown are never blocked by display APIs
//! or cross-session process launches.
//!
//! - In interactive/foreground mode, calls [`bladehelper_core::display::apply_display_refresh_target`]
//!   directly in-process.
//! - When running as a `LocalSystem` Windows Service (`--service`, Session 0), spawns a
//!   short-lived, windowless helper (`bladehelper-daemon.exe apply-display-refresh <min|max>`)
//!   into the active physical console session (`WTSActive`) using:
//!   - A scoped RAII privilege guard (`SE_TCB_NAME`, `SE_ASSIGNPRIMARYTOKEN_NAME`, `SE_INCREASE_QUOTA_NAME`)
//!   - A least-privilege restricted token (`CreateRestrictedToken(..., DISABLE_MAX_PRIVILEGE | LUA_TOKEN)`)
//!   - A minimal sterile Unicode environment block (`SystemRoot`, `WINDIR`, `SystemDrive`)
//!   - `System32` as working directory and explicit `lpApplicationName` + non-lossy wide command line
//!   - Shutdown-interruptible wait (`WaitForMultipleObjects`) + `TerminateProcess` on timeout/shutdown.

use bladehelper_core::{DisplayRefreshTarget, DisplaySwitchOutcome};
use log::{debug, info, warn};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Bounded settle retry delays after a `Deferred` outcome (e.g. USB-C dock unplug where
/// Windows takes 1–3s to tear down external DisplayPort monitors and light up the internal panel).
const SETTLE_RETRY_DELAYS: [Duration; 2] =
    [Duration::from_millis(1500), Duration::from_millis(3000)];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ScheduledSwitch {
    target: DisplayRefreshTarget,
    retry_on_failure: bool,
    settle_attempt: u8,
}

#[derive(Debug, Default)]
struct WorkerState {
    pending: Option<ScheduledSwitch>,
    retry_target: Option<DisplayRefreshTarget>,
    last_scheduled: Option<DisplayRefreshTarget>,
    shutdown: bool,
    /// Optional in-memory log used by `DisplaySwitchWorker::new_mock()` in unit tests.
    recorded: Vec<DisplayRefreshTarget>,
    mock_mode: bool,
    mock_always_defer: bool,
}

/// Non-blocking, single-slot coalescing worker that applies internal display refresh-rate
/// targets off the `DeviceController` mutex.
pub struct DisplaySwitchWorker {
    state: Arc<(Mutex<WorkerState>, Condvar)>,
    #[cfg(windows)]
    shutdown_event: Option<win::ShutdownEvent>,
    worker: Option<JoinHandle<()>>,
}

impl DisplaySwitchWorker {
    /// Starts the real background display-switch worker thread.
    pub fn start() -> Self {
        let state = Arc::new((Mutex::new(WorkerState::default()), Condvar::new()));
        #[cfg(windows)]
        let shutdown_event = win::ShutdownEvent::create();
        #[cfg(windows)]
        let shutdown_handle_raw = shutdown_event.as_ref().map(|e| e.raw_isize()).unwrap_or(0);

        let worker_state = state.clone();
        let worker = thread::Builder::new()
            .name("display-switch".to_string())
            .spawn(move || {
                let (lock, cvar) = &*worker_state;
                loop {
                    let job = {
                        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while st.pending.is_none() && !st.shutdown {
                            st = cvar.wait(st).unwrap_or_else(|e| e.into_inner());
                        }
                        if st.shutdown {
                            break;
                        }
                        st.pending.take()
                    };

                    let Some(job) = job else {
                        continue;
                    };

                    #[cfg(windows)]
                    let result = win::apply_display_refresh_from_daemon(
                        job.target,
                        shutdown_handle_raw,
                    );
                    #[cfg(not(windows))]
                    let result: Result<DisplaySwitchOutcome, String> =
                        Ok(DisplaySwitchOutcome::NotNeeded);

                    let (should_retry, allow_settle_retry) = match &result {
                        Ok(DisplaySwitchOutcome::Switched(hz)) => {
                            info!(
                                "Switched internal display refresh rate to {}Hz ({:?})",
                                hz, job.target
                            );
                            (false, false)
                        }
                        Ok(DisplaySwitchOutcome::NotNeeded) => {
                            debug!(
                                "Display refresh switch ({:?}) not needed (DRR/VRR supported or already at target)",
                                job.target
                            );
                            (false, false)
                        }
                        Ok(DisplaySwitchOutcome::Deferred(reason)) => {
                            debug!(
                                "Deferred internal display refresh switch ({:?}, attempt {}): {}",
                                job.target,
                                job.settle_attempt + 1,
                                reason
                            );
                            (job.retry_on_failure, job.retry_on_failure)
                        }
                        Err(e) => {
                            warn!(
                                "Failed to switch internal display refresh rate ({:?}): {}",
                                job.target, e
                            );
                            (job.retry_on_failure, false)
                        }
                    };

                    let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                    if st.shutdown {
                        break;
                    }
                    // Only record retry_target if no newer request superseded this job while in flight
                    if st.pending.is_none() && st.last_scheduled == Some(job.target) {
                        st.retry_target = if should_retry { Some(job.target) } else { None };
                        if allow_settle_retry {
                            if let Some(&delay) =
                                SETTLE_RETRY_DELAYS.get(job.settle_attempt as usize)
                            {
                                let deadline = Instant::now() + delay;
                                while !st.shutdown
                                    && st.pending.is_none()
                                    && st.last_scheduled == Some(job.target)
                                    && st.retry_target == Some(job.target)
                                {
                                    let Some(rem) =
                                        deadline.checked_duration_since(Instant::now())
                                    else {
                                        break;
                                    };
                                    if rem.is_zero() {
                                        break;
                                    }
                                    let (guard, timeout_res) =
                                        cvar.wait_timeout(st, rem).unwrap_or_else(|e| e.into_inner());
                                    st = guard;
                                    if timeout_res.timed_out() {
                                        break;
                                    }
                                }
                                if st.shutdown {
                                    break;
                                }
                                if st.pending.is_none()
                                    && st.last_scheduled == Some(job.target)
                                    && st.retry_target == Some(job.target)
                                {
                                    st.retry_target = None;
                                    st.pending = Some(ScheduledSwitch {
                                        target: job.target,
                                        retry_on_failure: true,
                                        settle_attempt: job.settle_attempt + 1,
                                    });
                                }
                            }
                        }
                    }
                }
            })
            .ok();

        Self {
            state,
            #[cfg(windows)]
            shutdown_event,
            worker,
        }
    }

    /// Creates an in-memory mock worker that never spawns threads or touches OS displays
    /// (for unit tests).
    pub fn new_mock(always_defer: bool) -> Self {
        let state = Arc::new((
            Mutex::new(WorkerState {
                mock_mode: true,
                mock_always_defer: always_defer,
                ..WorkerState::default()
            }),
            Condvar::new(),
        ));
        Self {
            state,
            #[cfg(windows)]
            shutdown_event: None,
            worker: None,
        }
    }

    /// Schedules a display refresh switch, coalescing any unstarted prior request.
    /// Never blocks on display APIs or child processes.
    pub fn schedule(&self, target: DisplayRefreshTarget, retry_on_failure: bool) {
        let (lock, cvar) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if st.shutdown {
            return;
        }
        st.last_scheduled = Some(target);
        if st.mock_mode {
            st.recorded.push(target);
            st.retry_target = if st.mock_always_defer && retry_on_failure {
                Some(target)
            } else {
                None
            };
            return;
        }
        st.retry_target = None;
        st.pending = Some(ScheduledSwitch {
            target,
            retry_on_failure,
            settle_attempt: 0,
        });
        cvar.notify_one();
    }

    /// Retries a previously deferred/failed switch (e.g. after session logon, unlock,
    /// console connect, or display wake). No-op if nothing is pending retry.
    pub fn retry_if_needed(&self) {
        let (lock, cvar) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if st.shutdown || st.pending.is_some() {
            return;
        }
        let Some(target) = st.retry_target.take() else {
            return;
        };
        st.last_scheduled = Some(target);
        if st.mock_mode {
            st.recorded.push(target);
            if st.mock_always_defer {
                st.retry_target = Some(target);
            }
            return;
        }
        st.pending = Some(ScheduledSwitch {
            target,
            retry_on_failure: true,
            settle_attempt: 0,
        });
        cvar.notify_one();
    }

    /// Cancels all queued work and clears any deferred retry state (used on feature disable
    /// or S0 suspend). Wakes any in-progress settle wait immediately.
    pub fn cancel(&self) {
        let (lock, cvar) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.pending = None;
        st.retry_target = None;
        st.last_scheduled = None;
        cvar.notify_one();
    }

    /// Clears deferred retry state without cancelling a one-shot exit restore already queued.
    pub fn clear_retries(&self) {
        let (lock, cvar) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.retry_target = None;
        if st.pending.is_some_and(|p| p.retry_on_failure) {
            st.pending = None;
        }
        cvar.notify_one();
    }

    /// Returns `true` if a deferred/failed display refresh switch is waiting for retry.
    pub fn has_pending_retry(&self) -> bool {
        let (lock, _) = &*self.state;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .retry_target
            .is_some()
    }

    /// Returns targets scheduled in mock mode (for unit testing).
    pub fn recorded_targets(&self) -> Vec<DisplayRefreshTarget> {
        let (lock, _) = &*self.state;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .recorded
            .clone()
    }

    /// Signals shutdown, interrupts any in-flight helper wait, and joins the worker thread.
    pub fn stop(&mut self) {
        {
            let (lock, cvar) = &*self.state;
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            st.shutdown = true;
            st.pending = None;
            st.retry_target = None;
            cvar.notify_all();
        }
        #[cfg(windows)]
        if let Some(ref evt) = self.shutdown_event {
            evt.signal();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for DisplaySwitchWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
mod win {
    use bladehelper_core::display::{
        apply_display_refresh_target, DISPLAY_HELPER_EXIT_DEFERRED_ACCESS,
        DISPLAY_HELPER_EXIT_DEFERRED_CLONED, DISPLAY_HELPER_EXIT_DEFERRED_INACTIVE,
        DISPLAY_HELPER_EXIT_OK,
    };
    use bladehelper_core::{DisplayRefreshTarget, DisplaySwitchOutcome};
    use log::{debug, warn};
    use std::ffi::{OsStr, OsString};
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::ptr;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_SUCCESS, HANDLE, INVALID_HANDLE_VALUE, LUID, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Security::{
        AdjustTokenPrivileges, CreateRestrictedToken, LookupPrivilegeValueW, DISABLE_MAX_PRIVILEGE,
        LUA_TOKEN, SE_ASSIGNPRIMARYTOKEN_NAME, SE_INCREASE_QUOTA_NAME, SE_PRIVILEGE_ENABLED,
        SE_TCB_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::RemoteDesktop::{
        ProcessIdToSessionId, WTSActive, WTSConnectState, WTSFreeMemory,
        WTSGetActiveConsoleSessionId, WTSQuerySessionInformationW, WTSQueryUserToken,
        WTS_CURRENT_SERVER_HANDLE,
    };
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateProcessAsUserW, GetCurrentProcess, GetCurrentProcessId,
        GetExitCodeProcess, OpenProcessToken, SetEvent, TerminateProcess, WaitForMultipleObjects,
        WaitForSingleObject, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION,
        STARTF_USESHOWWINDOW, STARTUPINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    pub struct ShutdownEvent(HANDLE);

    // Win32 Event HANDLE is safe to send/signal across threads.
    unsafe impl Send for ShutdownEvent {}
    unsafe impl Sync for ShutdownEvent {}

    impl ShutdownEvent {
        pub fn create() -> Option<Self> {
            let h = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
            if h.is_null() || h == INVALID_HANDLE_VALUE {
                None
            } else {
                Some(Self(h))
            }
        }

        pub fn raw_isize(&self) -> isize {
            self.0 as isize
        }

        pub fn signal(&self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    let _ = SetEvent(self.0);
                }
            }
        }
    }

    impl Drop for ShutdownEvent {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.0);
                }
                self.0 = ptr::null_mut();
            }
        }
    }

    struct HandleGuard(HANDLE);

    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.0);
                }
                self.0 = ptr::null_mut();
            }
        }
    }

    /// Scoped RAII guard that temporarily enables required privileges on the current
    /// `LocalSystem` process token and restores their previous state on `Drop`.
    struct PrivilegeGuard {
        token: HandleGuard,
        previous: Vec<TOKEN_PRIVILEGES>,
    }

    impl PrivilegeGuard {
        fn enable(priv_names: &[*const u16]) -> Option<Self> {
            let mut raw_token: HANDLE = ptr::null_mut();
            if unsafe {
                OpenProcessToken(
                    GetCurrentProcess(),
                    TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                    &mut raw_token,
                )
            } == 0
                || raw_token.is_null()
            {
                return None;
            }
            let token = HandleGuard(raw_token);
            let mut previous = Vec::with_capacity(priv_names.len());
            for &priv_name in priv_names {
                let mut luid: LUID = unsafe { zeroed() };
                if unsafe { LookupPrivilegeValueW(ptr::null(), priv_name, &mut luid) } == 0 {
                    continue;
                }
                let mut new_state: TOKEN_PRIVILEGES = unsafe { zeroed() };
                new_state.PrivilegeCount = 1;
                new_state.Privileges[0].Luid = luid;
                new_state.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;

                let mut prev_state: TOKEN_PRIVILEGES = unsafe { zeroed() };
                let mut ret_len: u32 = 0;
                let ok = unsafe {
                    AdjustTokenPrivileges(
                        token.0,
                        0,
                        &new_state,
                        size_of::<TOKEN_PRIVILEGES>() as u32,
                        &mut prev_state,
                        &mut ret_len,
                    )
                };
                if ok != 0 {
                    let err = unsafe { GetLastError() };
                    if err == ERROR_SUCCESS {
                        if prev_state.PrivilegeCount > 0 {
                            previous.push(prev_state);
                        }
                    } else {
                        debug!("AdjustTokenPrivileges partially applied (code {})", err);
                    }
                }
            }
            Some(Self { token, previous })
        }
    }

    impl Drop for PrivilegeGuard {
        fn drop(&mut self) {
            for prev in self.previous.iter().rev() {
                unsafe {
                    let _ = AdjustTokenPrivileges(
                        self.token.0,
                        0,
                        prev,
                        0,
                        ptr::null_mut(),
                        ptr::null_mut(),
                    );
                }
            }
        }
    }

    fn to_wide_null(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn is_session_zero() -> bool {
        let mut session_id: u32 = 1;
        let ok = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session_id) };
        ok != 0 && session_id == 0
    }

    /// Returns `true` if `session_id` is currently in the `WTSActive` state.
    fn is_session_active(session_id: u32) -> bool {
        let mut buf: *mut u16 = ptr::null_mut();
        let mut bytes: u32 = 0;
        let ok = unsafe {
            WTSQuerySessionInformationW(
                WTS_CURRENT_SERVER_HANDLE,
                session_id,
                WTSConnectState,
                &mut buf,
                &mut bytes,
            )
        };
        if ok == 0 || buf.is_null() {
            return false;
        }
        let active = if bytes as usize >= size_of::<i32>() {
            let state = unsafe { *(buf as *const i32) };
            state == WTSActive
        } else {
            false
        };
        unsafe {
            WTSFreeMemory(buf.cast());
        }
        active
    }

    /// Resolves `%SystemRoot%\System32` via `GetSystemDirectoryW`.
    fn system32_dir() -> Option<OsString> {
        let mut buf = vec![0u16; 260];
        let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
        if len == 0 || len as usize >= buf.len() {
            return None;
        }
        buf.truncate(len as usize);
        Some(OsString::from_wide(&buf))
    }

    /// Builds a minimal sterile Unicode environment block (`SystemDrive`, `SystemRoot`, `WINDIR`,
    /// double-NUL terminated) so the console-session helper never inherits `LocalSystem`'s
    /// Session 0 environment variables (`USERPROFILE=systemprofile`, `TEMP=C:\Windows\TEMP`, etc.).
    fn build_sterile_environment_block(sys32: &OsStr) -> Vec<u16> {
        let sys32_path = std::path::Path::new(sys32);
        let win_dir = sys32_path
            .parent()
            .map(|p| p.as_os_str().to_os_string())
            .unwrap_or_else(|| OsString::from(r"C:\Windows"));
        let sys_drive = win_dir
            .to_string_lossy()
            .get(..2)
            .map(OsString::from)
            .unwrap_or_else(|| OsString::from("C:"));

        let mut block = Vec::new();
        for (key, val) in [
            ("SystemDrive=", sys_drive.as_os_str()),
            ("SystemRoot=", win_dir.as_os_str()),
            ("WINDIR=", win_dir.as_os_str()),
        ] {
            block.extend(key.encode_utf16());
            block.extend(val.encode_wide());
            block.push(0);
        }
        block.push(0);
        block
    }

    /// Builds a non-lossy UTF-16 command line: `"<exe_path>" apply-display-refresh <min|max>\0`.
    fn build_helper_command_line(exe_path: &OsStr, target: DisplayRefreshTarget) -> Vec<u16> {
        let mut cmd = Vec::new();
        cmd.push(b'"' as u16);
        cmd.extend(exe_path.encode_wide());
        cmd.extend("\" apply-display-refresh ".encode_utf16());
        cmd.extend(target.as_arg().encode_utf16());
        cmd.push(0);
        cmd
    }

    pub fn apply_display_refresh_from_daemon(
        target: DisplayRefreshTarget,
        shutdown_event_raw: isize,
    ) -> Result<DisplaySwitchOutcome, String> {
        if !is_session_zero() {
            return apply_display_refresh_target(target);
        }

        let session_id = unsafe { WTSGetActiveConsoleSessionId() };
        if session_id == 0 || session_id == 0xFFFF_FFFF {
            return Ok(DisplaySwitchOutcome::Deferred(
                "no active physical console session".to_string(),
            ));
        }
        if !is_session_active(session_id) {
            return Ok(DisplaySwitchOutcome::Deferred(format!(
                "console session {} is not WTSActive",
                session_id
            )));
        }

        let _priv_guard = PrivilegeGuard::enable(&[
            SE_TCB_NAME,
            SE_ASSIGNPRIMARYTOKEN_NAME,
            SE_INCREASE_QUOTA_NAME,
        ]);

        let mut raw_user_token: HANDLE = ptr::null_mut();
        let ok = unsafe { WTSQueryUserToken(session_id, &mut raw_user_token) };
        if ok == 0 || raw_user_token.is_null() {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(1008) {
                // ERROR_NO_TOKEN: nobody is logged on yet
                return Ok(DisplaySwitchOutcome::Deferred(format!(
                    "no logged-on user in session {}",
                    session_id
                )));
            }
            return Err(format!(
                "WTSQueryUserToken(session={}) failed: {}",
                session_id, err
            ));
        }
        let user_token = HandleGuard(raw_user_token);

        // Derive a least-privilege token (strips admin groups/privileges even if UAC is off)
        let mut raw_restricted: HANDLE = ptr::null_mut();
        let spawn_token = if unsafe {
            CreateRestrictedToken(
                user_token.0,
                DISABLE_MAX_PRIVILEGE | LUA_TOKEN,
                0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                &mut raw_restricted,
            )
        } != 0
            && !raw_restricted.is_null()
        {
            HandleGuard(raw_restricted)
        } else {
            warn!(
                "CreateRestrictedToken failed ({}); refusing to launch over-privileged helper",
                std::io::Error::last_os_error()
            );
            return Err("Failed to create least-privilege console session token".to_string());
        };

        let exe_path = std::env::current_exe()
            .map_err(|e| format!("Failed to resolve daemon executable path: {}", e))?;
        let app_wide = to_wide_null(exe_path.as_os_str());
        let mut cmd_wide = build_helper_command_line(exe_path.as_os_str(), target);
        let mut desktop_wide = to_wide_null(OsStr::new("winsta0\\default"));
        let sys32 = system32_dir().unwrap_or_else(|| OsString::from(r"C:\Windows\System32"));
        let cur_dir_wide = to_wide_null(sys32.as_os_str());
        let env_block = build_sterile_environment_block(sys32.as_os_str());

        let mut si: STARTUPINFOW = unsafe { zeroed() };
        si.cb = size_of::<STARTUPINFOW>() as u32;
        si.lpDesktop = desktop_wide.as_mut_ptr();
        si.dwFlags = STARTF_USESHOWWINDOW;
        si.wShowWindow = SW_HIDE as u16;

        let mut pi: PROCESS_INFORMATION = unsafe { zeroed() };
        let created = unsafe {
            CreateProcessAsUserW(
                spawn_token.0,
                app_wide.as_ptr(),
                cmd_wide.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                0,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                env_block.as_ptr().cast(),
                cur_dir_wide.as_ptr(),
                &si,
                &mut pi,
            )
        };
        if created == 0 {
            let err = std::io::Error::last_os_error();
            return Err(format!(
                "CreateProcessAsUserW(session={}) failed: {}",
                session_id, err
            ));
        }
        let proc_guard = HandleGuard(pi.hProcess);
        let _thread_guard = HandleGuard(pi.hThread);

        const HELPER_TIMEOUT_MS: u32 = 5_000;
        let wait = if shutdown_event_raw != 0 {
            let handles = [proc_guard.0, shutdown_event_raw as HANDLE];
            unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, HELPER_TIMEOUT_MS) }
        } else {
            unsafe { WaitForSingleObject(proc_guard.0, HELPER_TIMEOUT_MS) }
        };

        if wait != WAIT_OBJECT_0 {
            // Terminate hung or interrupted helper so it can never linger and flip refresh rate later
            unsafe {
                let _ = TerminateProcess(proc_guard.0, 1);
                let _ = WaitForSingleObject(proc_guard.0, 500);
            }
            if wait == WAIT_OBJECT_0 + 1 {
                return Ok(DisplaySwitchOutcome::Deferred(
                    "interrupted by daemon shutdown".to_string(),
                ));
            }
            return Err(format!(
                "Display refresh helper timed out after {}ms (wait={}) and was terminated",
                HELPER_TIMEOUT_MS, wait
            ));
        }

        let mut exit_code: u32 = 1;
        if unsafe { GetExitCodeProcess(proc_guard.0, &mut exit_code) } == 0 {
            return Err(format!(
                "GetExitCodeProcess failed: {}",
                std::io::Error::last_os_error()
            ));
        }

        match exit_code as i32 {
            DISPLAY_HELPER_EXIT_OK => {
                debug!(
                    "Console session {} display refresh helper completed ({:?})",
                    session_id, target
                );
                Ok(DisplaySwitchOutcome::NotNeeded)
            }
            DISPLAY_HELPER_EXIT_DEFERRED_ACCESS => Ok(DisplaySwitchOutcome::Deferred(
                "display access denied (lock screen/UAC/RDP)".to_string(),
            )),
            DISPLAY_HELPER_EXIT_DEFERRED_INACTIVE => Ok(DisplaySwitchOutcome::Deferred(
                "internal display inactive (clamshell/lid closed)".to_string(),
            )),
            DISPLAY_HELPER_EXIT_DEFERRED_CLONED => Ok(DisplaySwitchOutcome::Deferred(
                "internal display is cloned with another monitor".to_string(),
            )),
            other => Err(format!(
                "Display refresh helper failed in session {} (exit code {})",
                session_id, other
            )),
        }
    }
}
