/// Windows Event Log source name used when `bladehelper-daemon` runs as a Windows Service.
pub const EVENT_SOURCE_NAME: &str = "BladeHelperDaemon";

/// Maximum message length passed to `ReportEventW` (Windows limits single strings to ~31,839 chars).
pub const MAX_EVENT_MESSAGE_CHARS: usize = 16_000;

/// Win32 `EVENTLOG_ERROR_TYPE`.
pub const EVENT_TYPE_ERROR: u16 = 0x0001;
/// Win32 `EVENTLOG_WARNING_TYPE`.
pub const EVENT_TYPE_WARNING: u16 = 0x0002;
/// Win32 `EVENTLOG_INFORMATION_TYPE`.
pub const EVENT_TYPE_INFORMATION: u16 = 0x0004;

/// Maps a Rust `log::Level` to the corresponding Windows Event Log event type constant.
pub fn map_event_type(level: log::Level) -> u16 {
    match level {
        log::Level::Error => EVENT_TYPE_ERROR,
        log::Level::Warn => EVENT_TYPE_WARNING,
        log::Level::Info | log::Level::Debug | log::Level::Trace => EVENT_TYPE_INFORMATION,
    }
}

/// Formats a `log::Record` for the Windows Event Log, safely truncating oversized messages
/// by UTF-16 code units (below `ReportEventW`'s 31,839-`WCHAR` limit) and stripping interior NUL bytes.
pub fn format_event_message(target: &str, message: &str) -> String {
    let mut formatted = if target.is_empty() {
        message.to_string()
    } else {
        format!("[{}] {}", target, message)
    };
    if formatted.contains('\0') {
        formatted = formatted.replace('\0', " ");
    }
    if formatted.encode_utf16().count() > MAX_EVENT_MESSAGE_CHARS {
        let budget = MAX_EVENT_MESSAGE_CHARS.saturating_sub(3);
        let mut truncated = String::new();
        let mut utf16_len = 0usize;
        for ch in formatted.chars() {
            let need = ch.len_utf16();
            if utf16_len + need > budget {
                break;
            }
            truncated.push(ch);
            utf16_len += need;
        }
        truncated.push_str("...");
        truncated
    } else {
        formatted
    }
}

#[cfg(windows)]
pub mod win_event_log {
    use super::{format_event_message, map_event_type, EVENT_SOURCE_NAME};
    use log::{LevelFilter, Log, Metadata, Record};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::EventLog::{
        DeregisterEventSource, RegisterEventSourceW, ReportEventW,
    };

    /// `log::Log` backend that writes records to the Windows Application Event Log
    /// under source `BladeHelperDaemon`.
    pub struct WindowsEventLogger {
        handle: HANDLE,
        max_level: LevelFilter,
    }

    // Event log HANDLEs returned by RegisterEventSourceW are process-wide and safe to use
    // concurrently from multiple threads in ReportEventW.
    unsafe impl Send for WindowsEventLogger {}
    unsafe impl Sync for WindowsEventLogger {}

    impl WindowsEventLogger {
        /// Opens the Windows Event Log source handle for `source_name`.
        pub fn new(source_name: &str, max_level: LevelFilter) -> Result<Self, std::io::Error> {
            let wide: Vec<u16> = OsStr::new(source_name)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let handle = unsafe { RegisterEventSourceW(ptr::null(), wide.as_ptr()) };
            if handle.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            Ok(Self { handle, max_level })
        }

        /// Registers this logger as the global `log` backend for the service process.
        pub fn init(max_level: LevelFilter) -> Result<(), String> {
            let logger = Self::new(EVENT_SOURCE_NAME, max_level)
                .map_err(|e| format!("RegisterEventSourceW failed: {}", e))?;
            log::set_boxed_logger(Box::new(logger))
                .map_err(|e| format!("Failed to install WindowsEventLogger: {}", e))?;
            log::set_max_level(max_level);
            Ok(())
        }
    }

    impl Drop for WindowsEventLogger {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    DeregisterEventSource(self.handle);
                }
            }
        }
    }

    impl Log for WindowsEventLogger {
        fn enabled(&self, metadata: &Metadata) -> bool {
            metadata.level() <= self.max_level
        }

        fn log(&self, record: &Record) {
            if !self.enabled(record.metadata()) {
                return;
            }
            let msg = format_event_message(record.target(), &record.args().to_string());
            let wide: Vec<u16> = OsStr::new(&msg)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let strings = [wide.as_ptr()];
            let event_type = map_event_type(record.level());
            unsafe {
                let _ = ReportEventW(
                    self.handle,
                    event_type,
                    0,
                    1,
                    ptr::null_mut(),
                    1,
                    0,
                    strings.as_ptr(),
                    ptr::null(),
                );
            }
        }

        fn flush(&self) {}
    }
}
