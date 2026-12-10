use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    time::{Duration, Instant},
};

#[cfg(unix)]
use std::fs::File;

use hosts_core::AppError;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    production_hosts_path,
    protocol::{Request, read_private_bytes, validate_request},
    replace::replace_target,
};

const VERSION: u32 = 1;
const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Bootstrap {
    pub version: u32,
    pub port: u16,
    pub server_token: String,
    pub client_token: String,
}

impl Bootstrap {
    pub fn new(port: u16) -> Result<Self, AppError> {
        if port == 0 {
            return Err(AppError::new(
                "invalid_bootstrap",
                "session port must not be zero",
            ));
        }
        let mut tokens = [0u8; 64];
        fill_random(&mut tokens)?;
        Ok(Self {
            version: VERSION,
            port,
            server_token: encode_hex(&tokens[..32]),
            client_token: encode_hex(&tokens[32..]),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Message {
    Ping,
    Apply { request: Request },
    Shutdown,
}

pub type Reply = Result<(), AppError>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Authentication {
    authenticate: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ready {
    ready: bool,
}

pub fn read_frame<T: DeserializeOwned>(stream: &mut TcpStream) -> Result<T, AppError> {
    let timeout = stream
        .read_timeout()
        .map_err(|error| session_io_error("inspect session read timeout", error))?;
    let deadline = timeout.map(|timeout| Instant::now() + timeout);
    let result = read_frame_before(stream, deadline);
    let restored = stream
        .set_read_timeout(timeout)
        .map_err(|error| session_io_error("restore session read timeout", error));
    match (result, restored) {
        (Err(error), _) | (Ok(_), Err(error)) => Err(error),
        (Ok(value), Ok(())) => Ok(value),
    }
}

fn read_frame_before<T: DeserializeOwned>(
    stream: &mut TcpStream,
    deadline: Option<Instant>,
) -> Result<T, AppError> {
    let mut prefix = [0u8; 4];
    read_prefix(stream, &mut prefix, deadline)?;
    let length = u32::from_be_bytes(prefix) as usize;
    if length > MAX_FRAME_BYTES {
        return Err(AppError::new(
            "session_frame_too_large",
            "session frame exceeds the 8 MiB limit",
        ));
    }
    let mut bytes = vec![0u8; length];
    read_exact_before(stream, &mut bytes, deadline)?;
    serde_json::from_slice(&bytes).map_err(|error| {
        AppError::new(
            "session_protocol_error",
            format!("invalid session frame: {error}"),
        )
    })
}

pub fn write_frame<T: Serialize>(stream: &mut TcpStream, value: &T) -> Result<(), AppError> {
    let bytes = serde_json::to_vec(value).map_err(|error| {
        AppError::new(
            "session_protocol_error",
            format!("cannot encode session frame: {error}"),
        )
    })?;
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(AppError::new(
            "session_frame_too_large",
            "session frame exceeds the 8 MiB limit",
        ));
    }
    let length = u32::try_from(bytes.len()).map_err(|_| {
        AppError::new(
            "session_frame_too_large",
            "session frame exceeds the 8 MiB limit",
        )
    })?;
    let timeout = stream
        .write_timeout()
        .map_err(|error| session_io_error("inspect session write timeout", error))?;
    let deadline = timeout.map(|timeout| Instant::now() + timeout);
    let result = write_all_before(stream, &length.to_be_bytes(), deadline)
        .and_then(|()| write_all_before(stream, &bytes, deadline))
        .and_then(|()| {
            apply_write_deadline(stream, deadline)?;
            stream
                .flush()
                .map_err(|error| session_io_error("flush session frame", error))
        });
    let restored = stream
        .set_write_timeout(timeout)
        .map_err(|error| session_io_error("restore session write timeout", error));
    result.and(restored)
}

pub fn authenticate_client(stream: &mut TcpStream, bootstrap: &Bootstrap) -> Result<(), AppError> {
    validate_bootstrap(bootstrap)?;
    let deadline = client_authentication_deadline(stream)?;
    set_deadline_timeouts(stream, deadline)?;
    let authentication: Authentication = read_frame(stream)?;
    if !constant_time_eq(
        authentication.authenticate.as_bytes(),
        bootstrap.server_token.as_bytes(),
    ) {
        return Err(AppError::new(
            "session_auth_failed",
            "privileged session returned an invalid server token",
        ));
    }
    set_deadline_timeouts(stream, deadline)?;
    write_frame(
        stream,
        &Authentication {
            authenticate: bootstrap.client_token.clone(),
        },
    )?;
    set_deadline_timeouts(stream, deadline)?;
    let ready: Ready = read_frame(stream)?;
    if !ready.ready {
        return Err(AppError::new(
            "session_auth_failed",
            "privileged session did not become ready",
        ));
    }
    set_timeouts(stream, IDLE_TIMEOUT, WRITE_TIMEOUT)
}

pub fn serve(
    bootstrap: &Bootstrap,
    mut apply: impl FnMut(Request) -> Result<(), AppError>,
) -> Result<(), AppError> {
    validate_bootstrap(bootstrap)?;
    let address = SocketAddr::from(([127, 0, 0, 1], bootstrap.port));
    let mut stream = TcpStream::connect_timeout(&address, STARTUP_TIMEOUT)
        .map_err(|error| session_io_error("connect privileged session", error))?;
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    set_deadline_timeouts(&stream, deadline)?;
    write_frame(
        &mut stream,
        &Authentication {
            authenticate: bootstrap.server_token.clone(),
        },
    )?;
    set_deadline_timeouts(&stream, deadline)?;
    let authentication: Authentication = read_frame(&mut stream)?;
    if !constant_time_eq(
        authentication.authenticate.as_bytes(),
        bootstrap.client_token.as_bytes(),
    ) {
        return Err(AppError::new(
            "session_auth_failed",
            "session client returned an invalid client token",
        ));
    }
    set_deadline_timeouts(&stream, deadline)?;
    write_frame(&mut stream, &Ready { ready: true })?;
    set_timeouts(&stream, IDLE_TIMEOUT, WRITE_TIMEOUT)?;

    loop {
        let message = match read_frame(&mut stream) {
            Ok(message) => message,
            Err(error) if error.code == "session_eof" => return Ok(()),
            Err(error) => return Err(error),
        };
        match message {
            Message::Ping => write_frame(&mut stream, &Reply::Ok(()))?,
            Message::Apply { request } => {
                let reply = validate_request(&request).and_then(|()| apply(request));
                write_frame(&mut stream, &reply)?;
            }
            Message::Shutdown => return Ok(()),
        }
    }
}

pub fn run_session(path: &Path) -> Result<(), AppError> {
    ensure_elevated()?;
    let bytes = read_private_bytes(path)?;
    let bootstrap: Bootstrap = serde_json::from_slice(&bytes).map_err(|error| {
        AppError::new(
            "invalid_bootstrap",
            format!("invalid session bootstrap JSON: {error}"),
        )
    })?;
    validate_bootstrap(&bootstrap)?;
    let target = production_hosts_path()?;
    serve(&bootstrap, |request| replace_target(&target, &request))
}

fn validate_bootstrap(bootstrap: &Bootstrap) -> Result<(), AppError> {
    if bootstrap.version != VERSION
        || bootstrap.port == 0
        || !valid_token(&bootstrap.server_token)
        || !valid_token(&bootstrap.client_token)
        || constant_time_eq(
            bootstrap.server_token.as_bytes(),
            bootstrap.client_token.as_bytes(),
        )
    {
        Err(AppError::new(
            "invalid_bootstrap",
            "session bootstrap has an invalid version, port, or token",
        ))
    } else {
        Ok(())
    }
}

fn valid_token(token: &str) -> bool {
    token.len() == 64
        && token
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let mut difference = left.len() ^ right.len();
    for (index, expected) in right.iter().enumerate() {
        difference |= usize::from(left.get(index).copied().unwrap_or(0) ^ expected);
    }
    difference == 0
}

fn read_prefix(
    stream: &mut TcpStream,
    prefix: &mut [u8; 4],
    deadline: Option<Instant>,
) -> Result<(), AppError> {
    let mut read = 0;
    while read < prefix.len() {
        apply_read_deadline(stream, deadline)?;
        match stream.read(&mut prefix[read..]) {
            Ok(0) if read == 0 => {
                return Err(AppError::new("session_eof", "session peer disconnected"));
            }
            Ok(0) => {
                return Err(AppError::new(
                    "session_protocol_error",
                    "session frame length prefix was truncated",
                ));
            }
            Ok(count) => read += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(session_io_error("read session frame", error)),
        }
    }
    Ok(())
}

fn read_exact_before(
    stream: &mut TcpStream,
    bytes: &mut [u8],
    deadline: Option<Instant>,
) -> Result<(), AppError> {
    let mut read = 0;
    while read < bytes.len() {
        apply_read_deadline(stream, deadline)?;
        match stream.read(&mut bytes[read..]) {
            Ok(0) => {
                return Err(AppError::new(
                    "session_protocol_error",
                    "session frame body was truncated",
                ));
            }
            Ok(count) => read += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(session_io_error("read session frame", error)),
        }
    }
    Ok(())
}

fn write_all_before(
    stream: &mut TcpStream,
    bytes: &[u8],
    deadline: Option<Instant>,
) -> Result<(), AppError> {
    let mut written = 0;
    while written < bytes.len() {
        apply_write_deadline(stream, deadline)?;
        match stream.write(&bytes[written..]) {
            Ok(0) => {
                return Err(AppError::new(
                    "session_io_failed",
                    "cannot write session frame: connection made no progress",
                ));
            }
            Ok(count) => written += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(session_io_error("write session frame", error)),
        }
    }
    Ok(())
}

fn apply_read_deadline(stream: &TcpStream, deadline: Option<Instant>) -> Result<(), AppError> {
    if let Some(deadline) = deadline {
        stream
            .set_read_timeout(Some(time_remaining(deadline)?))
            .map_err(|error| session_io_error("configure session read deadline", error))?;
    }
    Ok(())
}

fn apply_write_deadline(stream: &TcpStream, deadline: Option<Instant>) -> Result<(), AppError> {
    if let Some(deadline) = deadline {
        stream
            .set_write_timeout(Some(time_remaining(deadline)?))
            .map_err(|error| session_io_error("configure session write deadline", error))?;
    }
    Ok(())
}

fn time_remaining(deadline: Instant) -> Result<Duration, AppError> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|remaining| !remaining.is_zero())
        .ok_or_else(|| AppError::new("session_timeout", "session frame deadline expired"))
}

fn set_timeouts(stream: &TcpStream, read: Duration, write: Duration) -> Result<(), AppError> {
    stream
        .set_read_timeout(Some(read))
        .and_then(|()| stream.set_write_timeout(Some(write)))
        .map_err(|error| session_io_error("configure session timeouts", error))
}

fn set_deadline_timeouts(stream: &TcpStream, deadline: Instant) -> Result<(), AppError> {
    let remaining = time_remaining(deadline)?;
    set_timeouts(stream, remaining, remaining)
}

fn client_authentication_deadline(stream: &TcpStream) -> Result<Instant, AppError> {
    let read = stream
        .read_timeout()
        .map_err(|error| session_io_error("inspect session read timeout", error))?;
    let write = stream
        .write_timeout()
        .map_err(|error| session_io_error("inspect session write timeout", error))?;
    let timeout = [read, write]
        .into_iter()
        .flatten()
        .fold(STARTUP_TIMEOUT, Duration::min);
    Ok(Instant::now() + timeout)
}

fn session_io_error(action: &str, error: io::Error) -> AppError {
    let code = if matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ) {
        "session_timeout"
    } else {
        "session_io_failed"
    };
    AppError::new(code, format!("cannot {action}: {error}"))
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(HEX[usize::from(byte >> 4)] as char);
        encoded.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    encoded
}

#[cfg(unix)]
fn fill_random(bytes: &mut [u8]) -> Result<(), AppError> {
    File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(bytes))
        .map_err(|error| {
            AppError::new(
                "random_failed",
                format!("cannot read OS randomness: {error}"),
            )
        })
}

#[cfg(windows)]
fn fill_random(bytes: &mut [u8]) -> Result<(), AppError> {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };

    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(AppError::new(
            "random_failed",
            format!("BCryptGenRandom failed with status {status}"),
        ))
    }
}

#[cfg(unix)]
fn ensure_elevated() -> Result<(), AppError> {
    if unsafe { libc::geteuid() } == 0 {
        Ok(())
    } else {
        Err(AppError::new(
            "not_elevated",
            "privileged session must run as root",
        ))
    }
}

#[cfg(windows)]
fn ensure_elevated() -> Result<(), AppError> {
    use std::{mem::size_of, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    let mut token = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(AppError::new(
            "elevation_check_failed",
            "cannot open the current process token",
        ));
    }
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut returned = 0;
    let result = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    };
    unsafe { CloseHandle(token) };
    if result == 0 {
        Err(AppError::new(
            "elevation_check_failed",
            "cannot inspect the current process token",
        ))
    } else if elevation.TokenIsElevated == 0 {
        Err(AppError::new(
            "not_elevated",
            "privileged session requires an elevated process token",
        ))
    } else {
        Ok(())
    }
}
