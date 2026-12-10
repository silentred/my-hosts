use std::{ffi::OsString, path::Path};

use hosts_core::AppError;

pub fn helper_arguments(helper: &Path, request: &Path) -> Vec<OsString> {
    vec![
        helper.as_os_str().to_owned(),
        OsString::from("--privileged-session"),
        OsString::from("--bootstrap"),
        request.as_os_str().to_owned(),
    ]
}

pub fn classify_pkexec_failure(code: Option<i32>, details: &[u8]) -> AppError {
    match code {
        Some(126) => AppError::new(
            "authorization_cancelled",
            "polkit authentication was dismissed",
        ),
        Some(127) => AppError::new(
            "authorization_failed",
            "polkit could not obtain authorization; verify that an authentication agent is available",
        ),
        Some(code) => crate::decode_helper_error(details, code as u32),
        None => AppError::new(
            "helper_failed",
            "privileged hosts helper terminated without an exit status",
        ),
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn authorize(helper: &Path, request: &Path) -> Result<(), AppError> {
    let output = std::process::Command::new("pkexec")
        .args(helper_arguments(helper, request))
        .output()
        .map_err(|error| {
            let code = if error.kind() == std::io::ErrorKind::NotFound {
                "authorization_unavailable"
            } else {
                "authorization_failed"
            };
            AppError::new(code, format!("cannot launch pkexec: {error}"))
        })?;
    if output.status.success() {
        return Ok(());
    }
    let mut details = output.stderr;
    details.extend_from_slice(&output.stdout);
    Err(classify_pkexec_failure(output.status.code(), &details))
}
