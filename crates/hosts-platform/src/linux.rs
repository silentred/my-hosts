use std::{ffi::OsString, path::Path};

#[cfg(target_os = "linux")]
use hosts_core::AppError;

pub fn helper_arguments(helper: &Path, request: &Path) -> Vec<OsString> {
    vec![
        helper.as_os_str().to_owned(),
        OsString::from("apply-hosts"),
        OsString::from("--request"),
        request.as_os_str().to_owned(),
    ]
}

#[cfg(target_os = "linux")]
pub(crate) fn authorize(helper: &Path, request: &Path) -> Result<(), AppError> {
    let status = std::process::Command::new("pkexec")
        .args(helper_arguments(helper, request))
        .status()
        .map_err(|error| {
            let code = if error.kind() == std::io::ErrorKind::NotFound {
                "authorization_unavailable"
            } else {
                "authorization_failed"
            };
            AppError::new(code, format!("cannot launch pkexec: {error}"))
        })?;
    if status.success() {
        return Ok(());
    }
    match status.code() {
        Some(126) => Err(AppError::new(
            "authorization_denied",
            "pkexec refused to run the hosts helper",
        )),
        Some(127) => Err(AppError::new(
            "authorization_cancelled",
            "polkit authentication was cancelled or no authentication agent was available",
        )),
        code => Err(AppError::new(
            "helper_failed",
            format!("privileged hosts helper exited with status {code:?}"),
        )),
    }
}
