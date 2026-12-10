use std::{
    fs,
    io::Write,
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use hosts_core::{AppError, digest};
use hosts_helper::{
    protocol::Request,
    replace::replace_target,
    session::{self, Bootstrap, Message, Reply},
};

fn bootstrap(port: u16) -> Bootstrap {
    Bootstrap {
        version: 1,
        port,
        server_token: "11".repeat(32),
        client_token: "22".repeat(32),
    }
}

fn request(expected: &[u8], content: &str) -> Request {
    Request {
        version: 1,
        expected_digest: digest(expected),
        target_digest: digest(content.as_bytes()),
        content: content.to_owned(),
    }
}

fn start_server<F>(
    apply: F,
) -> (
    TcpListener,
    Bootstrap,
    thread::JoinHandle<Result<(), AppError>>,
)
where
    F: FnMut(Request) -> Result<(), AppError> + Send + 'static,
{
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let bootstrap = bootstrap(listener.local_addr().unwrap().port());
    let child_bootstrap = bootstrap.clone();
    let child = thread::spawn(move || session::serve(&child_bootstrap, apply));
    (listener, bootstrap, child)
}

fn accept_authenticated(listener: &TcpListener, bootstrap: &Bootstrap) -> TcpStream {
    let (mut stream, _) = listener.accept().unwrap();
    session::authenticate_client(&mut stream, bootstrap).unwrap();
    stream
}

#[test]
fn reuses_one_authenticated_connection_for_multiple_applies() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("hosts");
    fs::write(&target, b"before\n").unwrap();
    let child_target = target.clone();
    let (listener, bootstrap, child) =
        start_server(move |request| replace_target(&child_target, &request));
    let mut stream = accept_authenticated(&listener, &bootstrap);

    let first = "127.0.0.1 first.test\n";
    let second = "127.0.0.1 second.test\n";
    for (expected, content) in [(b"before\n".as_slice(), first), (first.as_bytes(), second)] {
        session::write_frame(
            &mut stream,
            &Message::Apply {
                request: request(expected, content),
            },
        )
        .unwrap();
        let reply: Reply = session::read_frame(&mut stream).unwrap();
        reply.unwrap();
    }
    session::write_frame(&mut stream, &Message::Shutdown).unwrap();
    child.join().unwrap().unwrap();

    assert_eq!(fs::read_to_string(target).unwrap(), second);
}

#[test]
fn rejects_a_peer_with_the_wrong_server_token() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let bootstrap = bootstrap(listener.local_addr().unwrap().port());
    let peer = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        session::write_frame(&mut stream, &serde_json::json!({"authenticate":"wrong"})).unwrap();
    });
    let mut stream = TcpStream::connect(("127.0.0.1", bootstrap.port)).unwrap();

    assert_eq!(
        session::authenticate_client(&mut stream, &bootstrap)
            .unwrap_err()
            .code,
        "session_auth_failed"
    );
    peer.join().unwrap();
}

#[test]
fn client_authentication_honors_a_shorter_caller_timeout() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let bootstrap = bootstrap(listener.local_addr().unwrap().port());
    let peer = thread::spawn(move || {
        let (_stream, _) = listener.accept().unwrap();
        thread::sleep(Duration::from_secs(1));
    });
    let mut stream = TcpStream::connect(("127.0.0.1", bootstrap.port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    let started = Instant::now();

    assert_eq!(
        session::authenticate_client(&mut stream, &bootstrap)
            .unwrap_err()
            .code,
        "session_timeout"
    );
    assert!(started.elapsed() < Duration::from_millis(500));
    peer.join().unwrap();
}

#[test]
fn rejects_invalid_requests_before_calling_apply() {
    let calls = Arc::new(Mutex::new(0));
    let child_calls = Arc::clone(&calls);
    let (listener, bootstrap, child) = start_server(move |_| {
        *child_calls.lock().unwrap() += 1;
        Ok(())
    });
    let mut stream = accept_authenticated(&listener, &bootstrap);
    let mut invalid = request(b"before\n", "127.0.0.1 valid.test\n");
    invalid.target_digest = "0".repeat(64);
    session::write_frame(&mut stream, &Message::Apply { request: invalid }).unwrap();

    let reply: Reply = session::read_frame(&mut stream).unwrap();
    assert_eq!(reply.unwrap_err().code, "digest_mismatch");
    session::write_frame(&mut stream, &Message::Shutdown).unwrap();
    child.join().unwrap().unwrap();
    assert_eq!(*calls.lock().unwrap(), 0);
}

#[test]
fn malformed_message_fails_closed_and_disconnect_exits_cleanly() {
    let (listener, bootstrap, child) = start_server(|_| Ok(()));
    let mut stream = accept_authenticated(&listener, &bootstrap);
    stream.write_all(&1u32.to_be_bytes()).unwrap();
    stream.write_all(b"{").unwrap();

    assert_eq!(
        child.join().unwrap().unwrap_err().code,
        "session_protocol_error"
    );

    let (listener, bootstrap, child) = start_server(|_| Ok(()));
    drop(accept_authenticated(&listener, &bootstrap));
    child.join().unwrap().unwrap();
}

#[test]
fn rejects_frames_larger_than_eight_mib() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let writer = thread::spawn(move || {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .write_all(&(8 * 1024 * 1024 + 1u32).to_be_bytes())
            .unwrap();
    });
    let (mut stream, _) = listener.accept().unwrap();

    let error = session::read_frame::<serde_json::Value>(&mut stream).unwrap_err();
    assert_eq!(error.code, "session_frame_too_large");
    writer.join().unwrap();
}

#[test]
fn bootstrap_tokens_are_independent_lowercase_256_bit_hex() {
    let first = Bootstrap::new(1234).unwrap();
    let second = Bootstrap::new(1234).unwrap();

    for token in [&first.server_token, &first.client_token] {
        assert_eq!(token.len(), 64);
        assert!(
            token
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        );
    }
    assert_ne!(first.server_token, first.client_token);
    assert_ne!(first.server_token, second.server_token);
}
