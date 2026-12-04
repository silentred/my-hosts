use std::{ffi::OsString, path::Path};

#[cfg(target_os = "macos")]
use hosts_core::AppError;

const SCRIPT: &str = "on run argv\n    set helperPath to item 1 of argv\n    set requestPath to item 2 of argv\n    do shell script (quoted form of helperPath & \" apply-hosts --request \" & quoted form of requestPath) with administrator privileges\nend run";

pub fn authorization_script() -> &'static str {
    SCRIPT
}

pub fn osascript_arguments(helper: &Path, request: &Path) -> Vec<OsString> {
    vec![
        OsString::from("-e"),
        OsString::from(SCRIPT),
        OsString::from("--"),
        helper.as_os_str().to_owned(),
        request.as_os_str().to_owned(),
    ]
}

#[cfg(target_os = "macos")]
pub(crate) fn authorize(helper: &Path, request: &Path) -> Result<(), AppError> {
    let output = std::process::Command::new("/usr/bin/osascript")
        .args(osascript_arguments(helper, request))
        .output()
        .map_err(|error| {
            AppError::new(
                "authorization_unavailable",
                format!("cannot launch macOS authorization: {error}"),
            )
        })?;
    if output.status.success() {
        return Ok(());
    }
    let mut details = output.stderr.clone();
    details.extend_from_slice(&output.stdout);
    if let Some(error) = hosts_helper::protocol::try_helper_error_from_output(&details) {
        return Err(error);
    }
    let detail = String::from_utf8_lossy(&output.stderr);
    let lower = detail.to_ascii_lowercase();
    if lower.contains("cancel") || lower.contains("-128") {
        Err(AppError::new(
            "authorization_cancelled",
            "macOS administrator authorization was cancelled",
        ))
    } else {
        Err(AppError::new(
            "authorization_denied",
            format!(
                "macOS administrator authorization failed: {}",
                detail.trim()
            ),
        ))
    }
}
