use crate::protocol::{Request, Response};
use interprocess::local_socket::{
    prelude::*, GenericFilePath, GenericNamespaced, ListenerOptions, Name, Stream,
};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;
use thiserror::Error;

/// Default IPC endpoint name (`\\.\pipe\rhelper-daemon` on Windows, `@rhelper-daemon.sock` / `/tmp/rhelper-daemon.sock` on Linux).
pub const DEFAULT_PIPE_NAME: &str = "rhelper-daemon.sock";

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

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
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
/// - `IU`: File Read/Write (`FRFW`) for logged-in `Interactive Users` (local desktop + RDP)
/// - `S:(ML;;NW;;;ME)`: Mandatory Integrity Label requiring Medium IL or higher (blocks Low-IL/sandboxed processes)
#[cfg(windows)]
pub const PIPE_SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;FRFW;;;IU)S:(ML;;NW;;;ME)";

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

/// Creates a local socket / named pipe listener for `rhelper-daemon`.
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
        match build_pipe_security_descriptor() {
            Ok(sd) => opts.security_descriptor(sd),
            Err(e) => {
                log::warn!("Could not build named pipe security descriptor: {}", e);
                opts
            }
        }
    };

    let inner = opts.create_sync()?;
    Ok(IpcListener { inner })
}

/// Returns `true` if a connecting client executable at `client_exe` is authorized to send
/// commands to the daemon located at `daemon_exe`.
///
/// Only permits `rhelper-win` and `rhelper-daemon` (for shutdown wake-up pings) residing
/// in the exact same directory as the running daemon executable.
pub fn is_authorized_client_exe(daemon_exe: &Path, client_exe: &Path) -> bool {
    let (Some(daemon_dir), Some(client_dir)) = (daemon_exe.parent(), client_exe.parent()) else {
        return false;
    };
    let Some(client_name) = client_exe.file_name().and_then(|s| s.to_str()) else {
        return false;
    };

    #[cfg(windows)]
    let same_dir = daemon_dir
        .to_string_lossy()
        .eq_ignore_ascii_case(&client_dir.to_string_lossy());
    #[cfg(not(windows))]
    let same_dir = daemon_dir == client_dir;

    if !same_dir {
        return false;
    }

    #[cfg(windows)]
    {
        client_name.eq_ignore_ascii_case("rhelper-win.exe")
            || client_name.eq_ignore_ascii_case("rhelper-daemon.exe")
    }
    #[cfg(not(windows))]
    {
        client_name == "rhelper-win" || client_name == "rhelper-daemon"
    }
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

/// Handles a single accepted client stream by reading one JSON-line request and writing one JSON-line response.
pub fn handle_connection<F>(stream: Stream, handler: F) -> Result<()>
where
    F: FnOnce(Request) -> Response,
{
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    if line.trim().is_empty() {
        return Ok(());
    }
    let response = match serde_json::from_str::<Request>(line.trim()) {
        Ok(req) => handler(req),
        Err(e) => Response::Error {
            message: format!("Invalid request: {}", e),
        },
    };
    let mut payload = serde_json::to_string(&response)?;
    payload.push('\n');
    let mut stream = reader.into_inner();
    stream.write_all(payload.as_bytes())?;
    stream.flush()?;
    Ok(())
}
