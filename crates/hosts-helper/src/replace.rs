use hosts_core::AppError;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::replace_target;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{replace_target, windows_hosts_path};

fn io_error(code: &str, action: &str, error: std::io::Error) -> AppError {
    AppError::new(code, format!("{action}: {error}"))
}
