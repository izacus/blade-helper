use rhelper_core::ipc::{bind_listener, handle_connection, is_authorized_client_exe, send_request};
use rhelper_core::{Request, Response};
use std::path::Path;
use std::thread;

#[test]
fn test_ipc_roundtrip_ping() {
    let ep = format!("rhelper-test-{}.sock", std::process::id());
    let listener = bind_listener(&ep).unwrap();

    let server = thread::spawn(move || {
        let conn = listener.accept().unwrap();
        #[cfg(windows)]
        {
            let peer = rhelper_core::ipc::peer_executable_path(&conn).unwrap();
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
        let daemon = Path::new(r"C:\Program Files\RHelper\rhelper-daemon.exe");
        assert!(is_authorized_client_exe(
            daemon,
            Path::new(r"C:\Program Files\RHelper\rhelper-win.exe")
        ));
        assert!(is_authorized_client_exe(
            daemon,
            Path::new(r"c:\program files\rhelper\RHelper-Win.EXE")
        ));
        assert!(is_authorized_client_exe(
            daemon,
            Path::new(r"\\?\C:\Program Files\RHelper\rhelper-win.exe")
        ));
        assert!(is_authorized_client_exe(
            daemon,
            Path::new(r"C:\Program Files\RHelper\rhelper-daemon.exe")
        ));
        // Wrong directory
        assert!(!is_authorized_client_exe(
            daemon,
            Path::new(r"C:\Temp\rhelper-win.exe")
        ));
        // Unrelated executables
        assert!(!is_authorized_client_exe(
            daemon,
            Path::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
        ));
        assert!(!is_authorized_client_exe(
            daemon,
            Path::new(r"C:\Program Files\RHelper\evil.exe")
        ));
    }

    #[cfg(not(windows))]
    {
        let daemon = Path::new("/usr/bin/rhelper-daemon");
        assert!(is_authorized_client_exe(
            daemon,
            Path::new("/usr/bin/rhelper-win")
        ));
        assert!(is_authorized_client_exe(
            daemon,
            Path::new("/usr/bin/rhelper-daemon")
        ));
        assert!(!is_authorized_client_exe(
            daemon,
            Path::new("/tmp/rhelper-win")
        ));
        assert!(!is_authorized_client_exe(
            daemon,
            Path::new("/usr/bin/python3")
        ));
    }
}
