pub mod protocol;
pub mod replace;
#[cfg(windows)]
pub mod windows_security;

use std::path::PathBuf;

use hosts_core::AppError;

pub fn production_hosts_path() -> Result<PathBuf, AppError> {
    #[cfg(target_os = "windows")]
    {
        replace::windows_hosts_path()
    }
    #[cfg(target_os = "macos")]
    {
        let etc = std::fs::canonicalize("/etc").map_err(|error| {
            AppError::new("hosts_path_error", format!("cannot resolve /etc: {error}"))
        })?;
        Ok(etc.join("hosts"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Ok(PathBuf::from("/etc/hosts"))
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        Err(AppError::new(
            "unsupported_platform",
            "system hosts path is unsupported on this platform",
        ))
    }
}
