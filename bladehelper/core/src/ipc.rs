use crate::protocol::{Request, Response};
use interprocess::local_socket::{
    prelude::*, GenericFilePath, GenericNamespaced, ListenerOptions, Name, Stream,
};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;
use thiserror::Error;

/// Maximum IPC request line size accepted by the daemon (64 KiB) to prevent OOM DoS.
pub const MAX_IPC_REQUEST_BYTES: u64 = 64 * 1024;
/// Maximum IPC response line size accepted by clients (256 KiB).
pub const MAX_IPC_RESPONSE_BYTES: u64 = 256 * 1024;

/// Default IPC endpoint name (`\\.\pipe\bladehelper-daemon` on Windows, `@bladehelper-daemon.sock` / `/tmp/bladehelper-daemon.sock` on Linux).
pub const DEFAULT_PIPE_NAME: &str = "bladehelper-daemon.sock";

#[derive(Error, Debug)]
pub enum IpcError {
    #[error("IPC I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("IPC serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Invalid IPC endpoint name: {0}")]
    InvalidName(String),
}

pub type Result<T> = std::result::Result<T, IpcError>;

/// Returns `true` when `err` represents a benign client disconnect mid-request
/// (e.g. Windows `ERROR_NO_DATA` / os error 232 "The pipe is being closed",
/// `ERROR_BROKEN_PIPE` / os error 109, or `ErrorKind::BrokenPipe` / `ConnectionReset`).
pub fn is_client_disconnect(err: &IpcError) -> bool {
    let IpcError::Io(io_err) = err else {
        return false;
    };
    if matches!(
        io_err.kind(),
        std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
    ) {
        return true;
    }
    #[cfg(windows)]
    if matches!(io_err.raw_os_error(), Some(109 | 232)) {
        return true;
    }
    false
}

/// Builds a platform-appropriate local socket / named pipe [`Name`].
pub fn endpoint_name(name: &str) -> Result<Name<'_>> {
    if GenericNamespaced::is_supported() {
        name.to_ns_name::<GenericNamespaced>()
            .map_err(|e| IpcError::InvalidName(e.to_string()))
    } else {
        let path = format!("/tmp/{}", name);
        path.to_fs_name::<GenericFilePath>()
            .map_err(|e| IpcError::InvalidName(e.to_string()))
    }
}

/// Sends a single [`Request`] to the daemon over the named pipe / Unix socket and reads the [`Response`].
pub fn send_request(endpoint: &str, request: &Request) -> Result<Response> {
    let name = endpoint_name(endpoint)?;
    let mut stream = Stream::connect(name)?;
    let mut payload = serde_json::to_string(request)?;
    payload.push('\n');
    stream.write_all(payload.as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream).take(MAX_IPC_RESPONSE_BYTES);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    if !line.ends_with('\n') && line.len() as u64 >= MAX_IPC_RESPONSE_BYTES {
        return Err(IpcError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "IPC response exceeded maximum allowed size",
        )));
    }
    let response: Response = serde_json::from_str(line.trim())?;
    Ok(response)
}

/// Convenience wrapper using [`DEFAULT_PIPE_NAME`].
pub fn send_default_request(request: &Request) -> Result<Response> {
    send_request(DEFAULT_PIPE_NAME, request)
}

/// Wrapper around a platform-native local socket / named pipe listener.
pub struct IpcListener {
    inner: interprocess::local_socket::Listener,
}

impl IpcListener {
    /// Accepts the next incoming client connection.
    pub fn accept(&self) -> std::io::Result<Stream> {
        self.inner.accept()
    }
}

/// Windows SDDL for the daemon named pipe:
/// - `D:P`: protected DACL (no inherited ACEs)
/// - `SY` / `BA`: Full Access for `SYSTEM` and `Administrators`
/// - `IU`: `0x0012019b` (Read/Write **without** `FILE_CREATE_PIPE_INSTANCE` `0x0004`, so
///   interactive users can connect from local desktop or RDP but cannot squat extra pipe instances)
/// - `S:(ML;;NW;;;ME)`: Mandatory Integrity Label requiring Medium IL or higher (blocks Low-IL/sandboxed processes)
#[cfg(windows)]
pub const PIPE_SDDL: &str =
    "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;OW)(A;;0x0012019b;;;IU)S:(ML;;NW;;;ME)";

#[cfg(windows)]
fn build_pipe_security_descriptor(
) -> std::io::Result<interprocess::os::windows::security_descriptor::SecurityDescriptor> {
    use interprocess::os::windows::security_descriptor::{
        AsSecurityDescriptorExt, BorrowedSecurityDescriptor,
    };
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::PSECURITY_DESCRIPTOR;

    let sddl_wide: Vec<u16> = OsStr::new(PIPE_SDDL)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_wide.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            ptr::null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let owned = BorrowedSecurityDescriptor::from_ptr(sd).to_owned_sd();
        LocalFree(sd);
        owned
    }
}

/// Creates a local socket / named pipe listener for `bladehelper-daemon`.
pub fn bind_listener(endpoint: &str) -> Result<IpcListener> {
    #[cfg(unix)]
    {
        if !GenericNamespaced::is_supported() {
            let _ = std::fs::remove_file(format!("/tmp/{}", endpoint));
        }
    }
    let name = endpoint_name(endpoint)?;
    let opts = ListenerOptions::new().name(name);

    #[cfg(windows)]
    let opts = {
        use interprocess::os::windows::local_socket::ListenerOptionsExt;
        // Fail closed: never bind a Windows named pipe with a weaker default DACL
        let sd = build_pipe_security_descriptor()?;
        opts.security_descriptor(sd)
    };

    let inner = opts.create_sync()?;
    Ok(IpcListener { inner })
}

/// Returns `true` if a connecting client executable at `client_exe` is authorized to send
/// commands to the daemon located at `daemon_exe`.
///
/// Only permits `bladehelper-win` and `bladehelper-daemon` (for shutdown wake-up pings) residing
/// in the exact same directory as the running daemon executable.
pub fn is_authorized_client_exe(daemon_exe: &Path, client_exe: &Path) -> bool {
    let (Some(daemon_dir), Some(client_dir)) = (daemon_exe.parent(), client_exe.parent()) else {
        return false;
    };
    let Some(client_name) = client_exe.file_name().and_then(|s| s.to_str()) else {
        return false;
    };

    #[cfg(windows)]
    let same_dir = {
        let d = daemon_dir.to_string_lossy();
        let c = client_dir.to_string_lossy();
        let d_norm = d.strip_prefix(r"\\?\").unwrap_or(&d);
        let c_norm = c.strip_prefix(r"\\?\").unwrap_or(&c);
        d_norm.eq_ignore_ascii_case(c_norm)
    };
    #[cfg(not(windows))]
    let same_dir = daemon_dir == client_dir;

    if !same_dir {
        return false;
    }

    #[cfg(windows)]
    {
        client_name.eq_ignore_ascii_case("bladehelper.exe")
            || client_name.eq_ignore_ascii_case("bladehelper-daemon.exe")
    }
    #[cfg(not(windows))]
    {
        client_name == "bladehelper" || client_name == "bladehelper-daemon"
    }
}

/// Returns `true` if the connecting IPC client's Windows session ID is authorized to
/// communicate with the daemon:
/// - Always permits same-session peers (e.g. foreground dev mode or Session 0 self-ping).
/// - When running in Session 0 (`--service`), permits only the active physical console session
///   (`WTSGetActiveConsoleSessionId`), blocking cross-session RDP / switched-out sessions from
///   disrupting the console user's display or EC state.
pub fn is_authorized_client_session(
    daemon_session: u32,
    client_session: u32,
    active_console_session: u32,
) -> bool {
    if client_session == daemon_session {
        return true;
    }
    active_console_session != 0
        && active_console_session != 0xFFFF_FFFF
        && client_session == active_console_session
}

/// Queries the Windows Terminal Services session ID of the client process connected to a
/// Windows named pipe stream.
#[cfg(windows)]
pub fn peer_session_id(stream: &Stream) -> std::io::Result<u32> {
    use std::os::windows::io::{AsHandle, AsRawHandle};
    use windows_sys::Win32::System::Pipes::GetNamedPipeClientSessionId;

    let raw_handle = match stream {
        Stream::NamedPipe(pipe) => pipe.as_handle().as_raw_handle(),
    };
    let mut session_id: u32 = 0;
    let ok = unsafe { GetNamedPipeClientSessionId(raw_handle.cast(), &mut session_id) };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(session_id)
}

/// Queries the full executable path of the client process connected to a Windows named pipe stream.
#[cfg(windows)]
pub fn peer_executable_path(stream: &Stream) -> std::io::Result<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::{AsHandle, AsRawHandle};
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let raw_handle = match stream {
        Stream::NamedPipe(pipe) => pipe.as_handle().as_raw_handle(),
    };

    let mut client_pid: u32 = 0;
    let ok = unsafe { GetNamedPipeClientProcessId(raw_handle.cast(), &mut client_pid) };
    if ok == 0 || client_pid == 0 {
        return Err(std::io::Error::last_os_error());
    }

    let proc_handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, client_pid) };
    if proc_handle.is_null() {
        return Err(std::io::Error::last_os_error());
    }

    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    let query_ok =
        unsafe { QueryFullProcessImageNameW(proc_handle, 0, buf.as_mut_ptr(), &mut len) };
    unsafe {
        CloseHandle(proc_handle);
    }
    if query_ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    buf.truncate(len as usize);
    Ok(PathBuf::from(OsString::from_wide(&buf)))
}

/// Handles a single accepted client stream by reading one bounded JSON-line request and writing one JSON-line response.
pub fn handle_connection<F>(stream: Stream, handler: F) -> Result<()>
where
    F: FnOnce(Request) -> Response,
{
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let bytes_read = reader
        .by_ref()
        .take(MAX_IPC_REQUEST_BYTES + 1)
        .read_line(&mut line)?;
    if bytes_read == 0 || line.trim().is_empty() {
        return Ok(());
    }
    let response = if bytes_read as u64 > MAX_IPC_REQUEST_BYTES || !line.ends_with('\n') {
        Response::Error {
            message: "IPC request exceeded maximum allowed size".to_string(),
        }
    } else {
        match serde_json::from_str::<Request>(line.trim()) {
            Ok(req) => handler(req),
            Err(e) => Response::Error {
                message: format!("Invalid request: {}", e),
            },
        }
    };
    let mut payload = serde_json::to_string(&response)?;
    payload.push('\n');
    let mut stream = reader.into_inner();
    stream.write_all(payload.as_bytes())?;
    stream.flush()?;
    Ok(())
}
