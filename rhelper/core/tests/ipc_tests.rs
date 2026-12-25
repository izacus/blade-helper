use rhelper_core::ipc::{bind_listener, handle_connection, send_request};
use rhelper_core::{Request, Response};
use std::thread;

#[test]
fn test_ipc_roundtrip_ping() {
    let ep = format!("rhelper-test-{}.sock", std::process::id());
    let listener = bind_listener(&ep).unwrap();

    let server = thread::spawn(move || {
        let conn = listener.accept().unwrap();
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
