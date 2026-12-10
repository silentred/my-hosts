use hosts_core::AppError;
use hosts_helper::{
    protocol::Request,
    session::{Bootstrap, Message, Reply, authenticate_client, read_frame, write_frame},
};
use std::{
    fs,
    io::{self, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

const STARTUP_TIMEOUT: Duration = Duration::from_secs(120);
const HEARTBEAT: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_secs(30);

struct Operation {
    message: Message,
    reply: Sender<Reply>,
}

pub(crate) struct SessionClient {
    requests: Option<Sender<Operation>>,
    connection: TcpStream,
    alive: Arc<AtomicBool>,
}

fn lost(detail: impl std::fmt::Display) -> AppError {
    AppError::new(
        "session_lost",
        format!("privileged session ended; write was not retried: {detail}"),
    )
}

impl SessionClient {
    pub(crate) fn start(application: PathBuf) -> Result<Self, AppError> {
        Self::start_with(application, super::authorize)
    }

    fn start_with<F>(application: PathBuf, authorize: F) -> Result<Self, AppError>
    where
        F: FnOnce(&Path, &Path) -> Result<(), AppError> + Send + 'static,
    {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(lost)?;
        let bootstrap = Bootstrap::new(listener.local_addr().map_err(lost)?.port())?;
        let (directory, path) = create_bootstrap(&bootstrap)?;
        let (launch_tx, launch_rx) = mpsc::channel();
        thread::spawn(move || {
            let result = authorize(&application, &path);
            let _ = launch_tx.send(result);
        });
        let stream = accept_authenticated(&listener, &bootstrap, &launch_rx)?;
        // Only the unprivileged creator removes its own private startup directory.
        drop(directory);
        Self::from_stream(stream)
    }

    fn from_stream(stream: TcpStream) -> Result<Self, AppError> {
        stream.set_read_timeout(Some(IO_TIMEOUT)).map_err(lost)?;
        stream.set_write_timeout(Some(IO_TIMEOUT)).map_err(lost)?;
        let connection = stream.try_clone().map_err(lost)?;
        let (requests, receiver) = mpsc::channel();
        let alive = Arc::new(AtomicBool::new(true));
        let worker_alive = alive.clone();
        thread::spawn(move || {
            transport(stream, receiver);
            worker_alive.store(false, Ordering::Release);
        });
        Ok(Self {
            requests: Some(requests),
            connection,
            alive,
        })
    }

    pub(crate) fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    pub(crate) fn apply(&self, request: Request) -> Reply {
        self.request(Message::Apply { request })
    }

    pub(crate) fn ping(&self) -> Reply {
        self.request(Message::Ping)
    }

    fn request(&self, message: Message) -> Reply {
        let (reply, response) = mpsc::channel();
        self.requests
            .as_ref()
            .ok_or_else(|| lost("closed"))?
            .send(Operation { message, reply })
            .map_err(lost)?;
        response.recv_timeout(IO_TIMEOUT * 3).map_err(lost)?
    }
}

impl Drop for SessionClient {
    fn drop(&mut self) {
        self.requests.take();
        // Also wakes an in-flight read immediately. EOF closes the privileged process.
        let _ = self.connection.shutdown(Shutdown::Both);
    }
}

fn exchange(stream: &mut TcpStream, message: &Message) -> Result<Reply, AppError> {
    write_frame(stream, message).map_err(lost)?;
    read_frame(stream).map_err(lost)
}

fn transport(mut stream: TcpStream, receiver: Receiver<Operation>) {
    loop {
        match receiver.recv_timeout(HEARTBEAT) {
            Ok(apply) => match exchange(&mut stream, &apply.message) {
                Ok(result) => {
                    let _ = apply.reply.send(result);
                }
                Err(error) => {
                    let _ = apply.reply.send(Err(error));
                    break;
                }
            },
            Err(RecvTimeoutError::Timeout) => {
                if !matches!(exchange(&mut stream, &Message::Ping), Ok(Ok(()))) {
                    break;
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = write_frame(&mut stream, &Message::Shutdown);
                break;
            }
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

fn accept_authenticated(
    listener: &TcpListener,
    bootstrap: &Bootstrap,
    launch: &Receiver<Result<(), AppError>>,
) -> Result<TcpStream, AppError> {
    listener.set_nonblocking(true).map_err(lost)?;
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    let in_flight = Arc::new(AtomicUsize::new(0));
    let (authenticated_tx, authenticated_rx) = mpsc::sync_channel(1);
    loop {
        if let Ok(stream) = authenticated_rx.try_recv() {
            return Ok(stream);
        }
        if let Ok(result) = launch.try_recv() {
            return Err(result
                .err()
                .unwrap_or_else(|| lost("elevated process exited during startup")));
        }
        if Instant::now() >= deadline {
            return Err(AppError::new(
                "authorization_timeout",
                "timed out waiting for privileged session; retry to authorize",
            ));
        }
        if in_flight.load(Ordering::Acquire) >= 16 {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        match listener.accept() {
            Ok((mut stream, peer)) => {
                if !peer.ip().is_loopback() {
                    continue;
                }
                // On macOS accepted sockets inherit the listener's nonblocking flag.
                // Framed authentication uses blocking I/O with explicit deadlines.
                stream.set_nonblocking(false).map_err(lost)?;
                stream
                    .set_read_timeout(Some(Duration::from_millis(250)))
                    .map_err(lost)?;
                stream
                    .set_write_timeout(Some(Duration::from_millis(250)))
                    .map_err(lost)?;
                let bootstrap = bootstrap.clone();
                let authenticated = authenticated_tx.clone();
                let in_flight = in_flight.clone();
                in_flight.fetch_add(1, Ordering::AcqRel);
                thread::spawn(move || {
                    if authenticate_client(&mut stream, &bootstrap).is_ok() {
                        let _ = authenticated.try_send(stream);
                    }
                    in_flight.fetch_sub(1, Ordering::AcqRel);
                });
                // A stalled local peer cannot serialize all genuine handshakes.
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20))
            }
            Err(error) => return Err(lost(error)),
        }
    }
}

fn create_bootstrap(bootstrap: &Bootstrap) -> Result<(tempfile::TempDir, PathBuf), AppError> {
    let directory = tempfile::Builder::new()
        .prefix("my-hosts-session-")
        .tempdir()
        .map_err(lost)?;
    super::set_private_directory(directory.path())?;
    let path = directory.path().join("bootstrap.json");
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    super::set_private_file_options(&mut options);
    let mut file = options.open(&path).map_err(lost)?;
    super::secure_created_file(&path, &file)?;
    let bytes = serde_json::to_vec(bootstrap).map_err(lost)?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(lost)?;
    Ok((directory, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    fn request(content: &str) -> Request {
        Request {
            version: 1,
            expected_digest: hosts_core::digest(b""),
            target_digest: hosts_core::digest(content.as_bytes()),
            content: content.into(),
        }
    }

    #[test]
    fn diagnostic_pings_reuse_session_without_requesting_a_write() {
        let client = SessionClient::start_with(PathBuf::from("/unused"), |_, path| {
            let bootstrap: Bootstrap = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            hosts_helper::session::serve(&bootstrap, |_| {
                panic!("diagnostic must never apply hosts")
            })
        })
        .unwrap();
        client.ping().unwrap();
        client.ping().unwrap();
    }

    #[test]
    fn multiple_writes_share_one_launch_and_drop_ends_server() {
        let launches = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let launch_count = launches.clone();
        let apply_count = calls.clone();
        let (done_tx, done_rx) = mpsc::channel();
        let client = SessionClient::start_with(PathBuf::from("/unused"), move |_, path| {
            launch_count.fetch_add(1, Ordering::SeqCst);
            let bootstrap: Bootstrap = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            let result = hosts_helper::session::serve(&bootstrap, |_| {
                apply_count.fetch_add(1, Ordering::SeqCst);
                Ok(())
            });
            done_tx.send(()).unwrap();
            result
        })
        .unwrap();
        client.apply(request("127.0.0.1 a.test\n")).unwrap();
        client.apply(request("127.0.0.2 b.test\n")).unwrap();
        assert_eq!(launches.load(Ordering::SeqCst), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        drop(client);
        done_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    }

    #[test]
    fn cancelled_authorization_preserves_error_without_waiting_for_deadline() {
        let error = match SessionClient::start_with(PathBuf::from("/unused"), |_, _| {
            Err(AppError::new("authorization_cancelled", "cancelled"))
        }) {
            Ok(_) => panic!("unexpected session"),
            Err(error) => error,
        };
        assert_eq!(error.code, "authorization_cancelled");
    }

    #[test]
    fn stalled_unauthenticated_peer_does_not_block_the_real_session() {
        let client = SessionClient::start_with(PathBuf::from("/unused"), |_, path| {
            let bootstrap: Bootstrap = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            let _stalled = TcpStream::connect((Ipv4Addr::LOCALHOST, bootstrap.port)).unwrap();
            hosts_helper::session::serve(&bootstrap, |_| Ok(()))
        })
        .unwrap();
        client.apply(request("127.0.0.1 real.test\n")).unwrap();
    }

    #[test]
    fn lost_write_response_is_reported_without_replaying() {
        let writes = Arc::new(AtomicUsize::new(0));
        let server_writes = writes.clone();
        let client = SessionClient::start_with(PathBuf::from("/unused"), move |_, path| {
            let bootstrap: Bootstrap = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, bootstrap.port)).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            write_frame(
                &mut stream,
                &serde_json::json!({"authenticate": bootstrap.server_token}),
            )
            .unwrap();
            let auth: serde_json::Value = read_frame(&mut stream).unwrap();
            assert_eq!(auth["authenticate"], bootstrap.client_token);
            write_frame(&mut stream, &serde_json::json!({"ready": true})).unwrap();
            assert!(matches!(
                read_frame::<Message>(&mut stream).unwrap(),
                Message::Apply { .. }
            ));
            server_writes.fetch_add(1, Ordering::SeqCst);
            // Simulate a successful write followed by connection loss before its reply.
            drop(stream);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            client
                .apply(request("127.0.0.1 a.test\n"))
                .unwrap_err()
                .code,
            "session_lost"
        );
        assert_eq!(writes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn application_error_keeps_authorized_connection_for_next_write() {
        let client = SessionClient::start_with(PathBuf::from("/unused"), |_, path| {
            let bootstrap: Bootstrap = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            let mut count = 0;
            hosts_helper::session::serve(&bootstrap, |_| {
                count += 1;
                if count == 1 {
                    Err(AppError::new("digest_conflict", "changed"))
                } else {
                    Ok(())
                }
            })
        })
        .unwrap();
        assert_eq!(
            client
                .apply(request("127.0.0.1 a.test\n"))
                .unwrap_err()
                .code,
            "digest_conflict"
        );
        client.apply(request("127.0.0.2 b.test\n")).unwrap();
    }
}
