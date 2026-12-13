#![cfg(feature = "client")]
// Offline checks with a disposable local fixture. No user configuration.
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    process::{Command, Output},
    thread,
    time::{Duration, Instant},
};

fn cli() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_clock"));
    c.env("CLOCK_TOKEN", "test-only")
        .env("CLOCK_SERVER", "invalid")
        .env("PATH", "");
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        c.env_remove(key).env_remove(key.to_lowercase());
    }
    c
}

fn response(code: &str, body: &str) -> Output {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    thread::scope(|scope| {
        let task = scope.spawn(move || {
            let start = Instant::now();
            let mut socket = loop {
                if let Ok((socket, _)) = listener.accept() {
                    break socket;
                }
                assert!(start.elapsed() < Duration::from_secs(5));
                thread::sleep(Duration::from_millis(5));
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut lines = BufReader::new(&socket).lines().map(Result::unwrap);
            assert_eq!(lines.next().unwrap(), "GET /alarms HTTP/1.1");
            let headers = lines
                .take_while(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
                .to_ascii_lowercase();
            assert!(headers.contains("authorization: bearer test-only"));
            write!(
                socket,
                "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let out = cli().env("CLOCK_SERVER", url).arg("list").output().unwrap();
        task.join().unwrap();
        out
    })
}

#[test]
fn help_precedes_configuration_and_device_access() {
    for args in [
        vec!["--help"],
        vec!["--adb", "add", "--help"],
        vec!["delete", "--help"],
    ] {
        assert!(cli().args(args).output().unwrap().status.success());
    }
    assert_eq!(cli().arg("typo").output().unwrap().status.code(), Some(2));
}

#[test]
fn server_errors_and_malformed_successes_do_not_masquerade_as_empty_lists() {
    let good = response("200 OK", r#"{"alarms":[]}"#);
    assert!(good.status.success());
    assert_eq!(good.stdout, b"no alarms\n");
    for body in ["{}", "not json", r#"{"alarms":[{"id":"x"}]}"#] {
        let bad = response("200 OK", body);
        assert_eq!(bad.status.code(), Some(1));
        assert!(bad.stdout.is_empty());
    }
    let bad = response("401 Unauthorized", r#"{"error":"unauthorized"}"#);
    assert_eq!(bad.stderr, b"unauthorized\n");
}
