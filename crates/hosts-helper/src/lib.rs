pub mod protocol;
pub mod replace;
pub mod session;
#[cfg(windows)]
pub mod windows_security;

use std::{path::PathBuf, process::ExitCode};

use hosts_core::AppError;

pub fn report_error(error: &AppError) -> ExitCode {
    let report = protocol::HelperResult {
        code: error.code.clone(),
        message: error.message.clone(),
    };
    match serde_json::to_string(&report) {
        Ok(encoded) => eprintln!("{encoded}"),
        Err(_) => eprintln!(r#"{{"code":"helper_failed","message":"cannot encode helper error"}}"#),
    }
    ExitCode::from(protocol::helper_exit_code(&error.code))
}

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
