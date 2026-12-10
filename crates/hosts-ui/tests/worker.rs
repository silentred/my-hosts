use std::{
    sync::{Arc, Condvar, Mutex, mpsc},
    time::{Duration, Instant},
};

use hosts_core::{AppError, Change, CommandEnvelope, HostsAccess, Store, digest};
use hosts_ui::{Request, Worker};

#[derive(Clone)]
struct MemoryHosts {
    state: Arc<Mutex<State>>,
}

struct State {
    bytes: Vec<u8>,
    events: Vec<String>,
    fail_read_at: Option<usize>,
    fail_apply: bool,
}

impl MemoryHosts {
    fn new(content: &str) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                bytes: content.as_bytes().to_vec(),
                events: Vec::new(),
                fail_read_at: None,
                fail_apply: false,
            })),
        }
    }

    fn cancel_next_apply(&self) {
        self.state.lock().unwrap().fail_apply = true;
    }

    fn fail_read_after(&self, successful_reads: usize) {
        let mut state = self.state.lock().unwrap();
        let reads = state.events.iter().filter(|event| *event == "read").count();
        state.fail_read_at = Some(reads + successful_reads + 1);
    }

    fn events(&self) -> Vec<String> {
        self.state.lock().unwrap().events.clone()
    }
}

impl HostsAccess for MemoryHosts {
    fn read(&self) -> Result<Vec<u8>, AppError> {
        let mut state = self.state.lock().unwrap();
        state.events.push("read".into());
        let reads = state.events.iter().filter(|event| *event == "read").count();
        if state.fail_read_at == Some(reads) {
            state.fail_read_at = None;
            return Err(AppError::new("hosts_read_failed", "injected read failure"));
        }
        Ok(state.bytes.clone())
    }

    fn apply(&self, expected_digest: &str, content: &str) -> Result<(), AppError> {
        let mut state = self.state.lock().unwrap();
        state.events.push("apply".into());
        if digest(&state.bytes) != expected_digest {
            return Err(AppError::new("hosts_changed", "stale bytes"));
        }
        if std::mem::take(&mut state.fail_apply) {
            return Err(AppError::new(
                "authorization_cancelled",
                "authorization cancelled",
            ));
        }
        state.bytes = content.as_bytes().to_vec();
        Ok(())
    }
}

fn command(revision: u64, change: Change) -> CommandEnvelope {
    CommandEnvelope {
        expected_revision: revision,
        confirm_empty: false,
        change,
    }
}

#[test]
fn initialization_runs_in_background_and_emits_initial_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let hosts = MemoryHosts::new("127.0.0.1 localhost\n");

    let worker = Worker::spawn(store, hosts.clone());
    let initialized = worker.recv_timeout(Duration::from_secs(2)).unwrap();

    assert_eq!(initialized.id, Worker::<MemoryHosts>::INITIALIZE_ID);
    assert_eq!(initialized.result.unwrap().config.revision, 0);
    assert_eq!(hosts.events(), vec!["read", "read"]);
    worker.stop().unwrap();
}

#[test]
fn initializer_opens_store_on_worker_thread() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().to_path_buf();
    let hosts = MemoryHosts::new("127.0.0.1 localhost\n");
    let (thread_tx, thread_rx) = mpsc::channel();
    let caller_thread = std::thread::current().id();

    let worker = Worker::<MemoryHosts>::spawn_with(move || {
        thread_tx.send(std::thread::current().id()).unwrap();
        Ok((Store::open(directory)?, hosts))
    });
    let initialized = worker.recv_timeout(Duration::from_secs(2)).unwrap();

    assert!(initialized.result.is_ok());
    assert_ne!(thread_rx.recv().unwrap(), caller_thread);
    worker.stop().unwrap();
}

#[test]
fn initialization_failure_is_returned_as_typed_response() {
    let worker = Worker::<MemoryHosts>::spawn_with(|| {
        Err(AppError::new(
            "store_open_failed",
            "injected initialization failure",
        ))
    });

    let response = worker.recv_timeout(Duration::from_secs(2)).unwrap();

    assert_eq!(response.id, Worker::<MemoryHosts>::INITIALIZE_ID);
    assert_eq!(response.result.unwrap_err().code, "store_open_failed");
    assert!(response.observed.is_none());
    worker.stop().unwrap();
}

#[test]
fn service_open_failure_is_returned_as_initialization_response() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let hosts = MemoryHosts::new("127.0.0.1 localhost\n");
    hosts.fail_read_after(0);

    let worker = Worker::spawn(store, hosts);
    let response = worker.recv_timeout(Duration::from_secs(2)).unwrap();

    assert_eq!(response.id, Worker::<MemoryHosts>::INITIALIZE_ID);
    assert_eq!(response.result.unwrap_err().code, "hosts_read_failed");
    assert!(response.observed.is_none());
    worker.stop().unwrap();
}

#[test]
fn initial_snapshot_failure_is_returned_as_initialization_response() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let hosts = MemoryHosts::new("127.0.0.1 localhost\n");
    hosts.fail_read_after(1);

    let worker = Worker::spawn(store, hosts);
    let response = worker.recv_timeout(Duration::from_secs(2)).unwrap();

    assert_eq!(response.id, Worker::<MemoryHosts>::INITIALIZE_ID);
    assert_eq!(response.result.unwrap_err().code, "hosts_read_failed");
    assert!(response.observed.is_none());
    worker.stop().unwrap();
}

#[test]
fn empty_response_queue_and_timeout_are_distinct_from_disconnect() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let worker = Worker::spawn(store, MemoryHosts::new("127.0.0.1 localhost\n"));
    worker.recv_timeout(Duration::from_secs(2)).unwrap();

    assert_eq!(worker.try_recv().unwrap(), None);
    assert_eq!(
        worker
            .recv_timeout(Duration::from_millis(10))
            .unwrap_err()
            .code,
        "worker_timeout"
    );

    worker.stop().unwrap();
}

#[test]
fn exited_worker_reports_disconnect_and_rejects_new_requests() {
    let worker = Worker::<MemoryHosts>::spawn_with(|| {
        Err(AppError::new("store_open_failed", "injected failure"))
    });
    worker.recv_timeout(Duration::from_secs(2)).unwrap();

    assert_eq!(
        worker
            .recv_timeout(Duration::from_secs(2))
            .unwrap_err()
            .code,
        "worker_stopped"
    );
    assert_eq!(worker.try_recv().unwrap_err().code, "worker_stopped");
    let deadline = Instant::now() + Duration::from_secs(2);
    let send_error = loop {
        match worker.send(Request::Refresh { id: 1 }) {
            Ok(()) if Instant::now() < deadline => std::thread::yield_now(),
            Ok(()) => panic!("worker request channel remained connected after thread exit"),
            Err(error) => break error,
        }
    };
    assert_eq!(send_error.code, "worker_stopped");
    worker.stop().unwrap();
}

#[test]
fn worker_thread_panic_is_reported_when_joined() {
    let worker = Worker::<MemoryHosts>::spawn_with(|| panic!("injected worker panic"));

    assert_eq!(worker.stop().unwrap_err().code, "worker_panicked");
}

#[derive(Clone)]
struct BlockingHosts {
    gate: Arc<(Mutex<bool>, Condvar)>,
    entered: mpsc::Sender<()>,
}

impl HostsAccess for BlockingHosts {
    fn read(&self) -> Result<Vec<u8>, AppError> {
        self.entered.send(()).unwrap();
        let (lock, ready) = &*self.gate;
        let mut released = lock.lock().unwrap();
        while !*released {
            released = ready.wait(released).unwrap();
        }
        Ok(b"127.0.0.1 localhost\n".to_vec())
    }

    fn apply(&self, _expected_digest: &str, _content: &str) -> Result<(), AppError> {
        Ok(())
    }
}

#[test]
fn dropping_worker_only_signals_stop_and_never_waits_for_blocked_io() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (entered_tx, entered_rx) = mpsc::channel();
    let worker = Worker::spawn(
        store,
        BlockingHosts {
            gate: gate.clone(),
            entered: entered_tx,
        },
    );
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

    let (dropped_tx, dropped_rx) = mpsc::channel();
    let dropper = std::thread::spawn(move || {
        drop(worker);
        dropped_tx.send(()).unwrap();
    });
    dropped_rx.recv_timeout(Duration::from_secs(2)).unwrap();

    let (lock, ready) = &*gate;
    *lock.lock().unwrap() = true;
    ready.notify_all();
    dropper.join().unwrap();
}

#[test]
fn worker_serializes_requests_and_echoes_request_ids() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let hosts = MemoryHosts::new("127.0.0.1 localhost\n");
    let worker = Worker::spawn(store, hosts);
    worker.recv_timeout(Duration::from_secs(2)).unwrap();

    worker.send(Request::Refresh { id: 41 }).unwrap();
    worker
        .send(Request::Change {
            id: 42,
            command: command(
                0,
                Change::Create {
                    name: "Work".into(),
                },
            ),
        })
        .unwrap();

    let first = worker.recv_timeout(Duration::from_secs(2)).unwrap();
    let second = worker.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(first.id, 41);
    assert_eq!(first.result.unwrap().config.revision, 0);
    assert_eq!(second.id, 42);
    assert_eq!(second.result.unwrap().config.revision, 1);
    worker.stop().unwrap();
}

#[test]
fn refresh_failure_preserves_the_request_id_and_has_no_observed_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let hosts = MemoryHosts::new("127.0.0.1 localhost\n");
    let worker = Worker::spawn(store, hosts.clone());
    worker.recv_timeout(Duration::from_secs(2)).unwrap();
    hosts.fail_read_after(0);

    worker.send(Request::Refresh { id: 73 }).unwrap();
    let response = worker.recv_timeout(Duration::from_secs(2)).unwrap();

    assert_eq!(response.id, 73);
    assert_eq!(response.result.unwrap_err().code, "hosts_read_failed");
    assert!(response.observed.is_none());
    worker.stop().unwrap();
}

#[test]
fn change_error_is_not_masked_and_includes_fresh_observed_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let hosts = MemoryHosts::new("127.0.0.1 localhost\n");
    let worker = Worker::spawn(store, hosts.clone());
    worker.recv_timeout(Duration::from_secs(2)).unwrap();
    hosts.cancel_next_apply();

    worker
        .send(Request::Change {
            id: 7,
            command: command(
                0,
                Change::Save {
                    id: "local".into(),
                    content: "127.0.0.1 localhost\n127.0.0.2 added.test\n".into(),
                },
            ),
        })
        .unwrap();
    let response = worker.recv_timeout(Duration::from_secs(2)).unwrap();

    assert_eq!(response.id, 7);
    assert_eq!(response.result.unwrap_err().code, "authorization_cancelled");
    assert_eq!(response.observed.unwrap().config.revision, 0);
    worker.stop().unwrap();
}

#[test]
fn refresh_failure_after_change_failure_does_not_mask_original_error() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let hosts = MemoryHosts::new("127.0.0.1 localhost\n");
    let worker = Worker::spawn(store, hosts.clone());
    worker.recv_timeout(Duration::from_secs(2)).unwrap();
    hosts.fail_read_after(1);

    worker
        .send(Request::Change {
            id: 8,
            command: command(
                0,
                Change::Delete {
                    id: "missing".into(),
                },
            ),
        })
        .unwrap();
    let response = worker.recv_timeout(Duration::from_secs(2)).unwrap();

    assert_eq!(response.result.unwrap_err().code, "record_set_not_found");
    assert!(response.observed.is_none());
    worker.stop().unwrap();
}

#[test]
fn stop_shuts_down_cleanly_without_real_hosts_or_display() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let worker = Worker::spawn(store, MemoryHosts::new("# test\n"));
    worker.recv_timeout(Duration::from_secs(2)).unwrap();

    worker.stop().unwrap();
}
