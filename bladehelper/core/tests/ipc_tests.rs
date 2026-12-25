use bladehelper_core::ipc::{
    bind_listener, handle_connection, is_authorized_client_exe, is_client_disconnect, send_request,
    IpcError,
};
use bladehelper_core::{Request, Response};
use std::path::Path;
use std::thread;

#[test]
fn test_ipc_roundtrip_ping() {
    let ep = format!("bladehelper-test-{}.sock", std::process::id());
    let listener = bind_listener(&ep).unwrap();

    let server = thread::spawn(move || {
        let conn = listener.accept().unwrap();
        #[cfg(windows)]
        {
            let peer = bladehelper_core::ipc::peer_executable_path(&conn).unwrap();
            let current = std::env::current_exe().unwrap();
            assert!(
                peer.to_string_lossy()
                    .eq_ignore_ascii_case(&current.to_string_lossy()),
                "expected peer {:?} to match current exe {:?}",
                peer,
                current
            );
        }
        handle_connection(conn, |req| match req {
            Request::Ping => Response::Pong,
            _ => Response::Error {
                message: "unexpected".to_string(),
            },
        })
        .unwrap();
    });

    let resp = send_request(&ep, &Request::Ping).unwrap();
    assert_eq!(resp, Response::Pong);
    server.join().unwrap();
}

#[test]
fn test_is_authorized_client_exe() {
    #[cfg(windows)]
    {
        let daemon = Path::new(r"C:\Program Files\BladeHelper\bladehelper-daemon.exe");
        assert!(is_authorized_client_exe(
            daemon,
            Path::new(r"C:\Program Files\BladeHelper\bladehelper-win.exe")
        ));
        assert!(is_authorized_client_exe(
            daemon,
            Path::new(r"c:\program files\bladehelper\BladeHelper-Win.EXE")
        ));
        assert!(is_authorized_client_exe(
            daemon,
            Path::new(r"\\?\C:\Program Files\BladeHelper\bladehelper-win.exe")
        ));
        assert!(is_authorized_client_exe(
            daemon,
            Path::new(r"C:\Program Files\BladeHelper\bladehelper-daemon.exe")
        ));
        // Wrong directory
        assert!(!is_authorized_client_exe(
            daemon,
            Path::new(r"C:\Temp\bladehelper-win.exe")
        ));
        // Unrelated executables
        assert!(!is_authorized_client_exe(
            daemon,
            Path::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
        ));
        assert!(!is_authorized_client_exe(
            daemon,
            Path::new(r"C:\Program Files\BladeHelper\evil.exe")
        ));
    }

    #[cfg(not(windows))]
    {
        let daemon = Path::new("/usr/bin/bladehelper-daemon");
        assert!(is_authorized_client_exe(
            daemon,
            Path::new("/usr/bin/bladehelper-win")
        ));
        assert!(is_authorized_client_exe(
            daemon,
            Path::new("/usr/bin/bladehelper-daemon")
        ));
        assert!(!is_authorized_client_exe(
            daemon,
            Path::new("/tmp/bladehelper-win")
        ));
        assert!(!is_authorized_client_exe(
            daemon,
            Path::new("/usr/bin/python3")
        ));
    }
}

#[test]
fn test_is_client_disconnect() {
    let broken = IpcError::Io(std::io::Error::new(
        std::io::ErrorKind::BrokenPipe,
        "broken pipe",
    ));
    assert!(is_client_disconnect(&broken));

    let reset = IpcError::Io(std::io::Error::new(
        std::io::ErrorKind::ConnectionReset,
        "reset",
    ));
    assert!(is_client_disconnect(&reset));

    let perm = IpcError::Io(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "denied",
    ));
    assert!(!is_client_disconnect(&perm));

    #[cfg(windows)]
    {
        let pipe_closing = IpcError::Io(std::io::Error::from_raw_os_error(232));
        assert!(is_client_disconnect(&pipe_closing));
        let broken_pipe = IpcError::Io(std::io::Error::from_raw_os_error(109));
        assert!(is_client_disconnect(&broken_pipe));
        let access_denied = IpcError::Io(std::io::Error::from_raw_os_error(5));
        assert!(!is_client_disconnect(&access_denied));
    }
}
