use std::{
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    thread::{self, JoinHandle},
    time::Duration,
};

use hosts_core::{AppError, CommandEnvelope, HostsAccess, Service, Snapshot, Store};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Refresh { id: u64 },
    Change { id: u64, command: CommandEnvelope },
    Stop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub id: u64,
    pub result: Result<Snapshot, AppError>,
    pub observed: Option<Snapshot>,
}

pub struct Worker<H: HostsAccess + Send + 'static> {
    requests: Sender<Request>,
    responses: Receiver<Response>,
    thread: Option<JoinHandle<()>>,
    marker: std::marker::PhantomData<H>,
}

impl<H: HostsAccess + Send + 'static> Worker<H> {
    pub const INITIALIZE_ID: u64 = 0;

    pub fn spawn(store: Store, hosts: H) -> Self {
        Self::spawn_with(move || Ok((store, hosts)))
    }

    pub fn spawn_with<F>(initialize: F) -> Self
    where
        F: FnOnce() -> Result<(Store, H), AppError> + Send + 'static,
    {
        let (request_tx, request_rx) = mpsc::channel();
        let (response_tx, response_rx) = mpsc::channel();
        let thread = thread::spawn(move || run(initialize, request_rx, response_tx));
        Self {
            requests: request_tx,
            responses: response_rx,
            thread: Some(thread),
            marker: std::marker::PhantomData,
        }
    }

    pub fn send(&self, request: Request) -> Result<(), AppError> {
        self.requests.send(request).map_err(|_| {
            AppError::new(
                "worker_stopped",
                "the background hosts service is not running",
            )
        })
    }

    pub fn recv(&self) -> Result<Response, AppError> {
        self.responses.recv().map_err(|_| {
            AppError::new(
                "worker_stopped",
                "the background hosts service stopped before responding",
            )
        })
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<Response, AppError> {
        self.responses
            .recv_timeout(timeout)
            .map_err(|error| match error {
                RecvTimeoutError::Timeout => AppError::new(
                    "worker_timeout",
                    "timed out waiting for the background service",
                ),
                RecvTimeoutError::Disconnected => AppError::new(
                    "worker_stopped",
                    "the background hosts service stopped before responding",
                ),
            })
    }

    pub fn try_recv(&self) -> Result<Option<Response>, AppError> {
        match self.responses.try_recv() {
            Ok(response) => Ok(Some(response)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(AppError::new(
                "worker_stopped",
                "the background hosts service stopped before responding",
            )),
        }
    }

    pub fn stop(mut self) -> Result<(), AppError> {
        let _ = self.requests.send(Request::Stop);
        self.join()
    }

    fn join(&mut self) -> Result<(), AppError> {
        let Some(thread) = self.thread.take() else {
            return Ok(());
        };
        thread
            .join()
            .map_err(|_| AppError::new("worker_panicked", "the background hosts service panicked"))
    }
}

impl<H: HostsAccess + Send + 'static> Drop for Worker<H> {
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Stop);
    }
}

fn run<H, F>(initialize: F, requests: Receiver<Request>, responses: Sender<Response>)
where
    H: HostsAccess + Send + 'static,
    F: FnOnce() -> Result<(Store, H), AppError>,
{
    let (store, hosts) = match initialize() {
        Ok(parts) => parts,
        Err(error) => {
            let _ = responses.send(Response {
                id: Worker::<H>::INITIALIZE_ID,
                result: Err(error),
                observed: None,
            });
            return;
        }
    };
    let mut service = match Service::open(store, hosts) {
        Ok(mut service) => match service.snapshot() {
            Ok(snapshot) => {
                if responses
                    .send(Response {
                        id: Worker::<H>::INITIALIZE_ID,
                        result: Ok(snapshot),
                        observed: None,
                    })
                    .is_err()
                {
                    return;
                }
                service
            }
            Err(error) => {
                let _ = responses.send(Response {
                    id: Worker::<H>::INITIALIZE_ID,
                    result: Err(error),
                    observed: None,
                });
                return;
            }
        },
        Err(error) => {
            let _ = responses.send(Response {
                id: Worker::<H>::INITIALIZE_ID,
                result: Err(error),
                observed: None,
            });
            return;
        }
    };

    while let Ok(request) = requests.recv() {
        let response = match request {
            Request::Refresh { id } => Response {
                id,
                result: service.snapshot(),
                observed: None,
            },
            Request::Change { id, command } => match service.change(command) {
                Ok(snapshot) => Response {
                    id,
                    result: Ok(snapshot),
                    observed: None,
                },
                Err(error) => Response {
                    id,
                    result: Err(error),
                    observed: service.snapshot().ok(),
                },
            },
            Request::Stop => break,
        };
        if responses.send(response).is_err() {
            break;
        }
    }
}
