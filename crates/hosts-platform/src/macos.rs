use std::{ffi::OsString, path::Path};

#[cfg(target_os = "macos")]
use hosts_core::AppError;

const SCRIPT: &str = "on run argv\n    set helperPath to item 1 of argv\n    set requestPath to item 2 of argv\n    do shell script (quoted form of helperPath & \" --privileged-session --bootstrap \" & quoted form of requestPath) with administrator privileges\nend run";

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
    Err(classify_osascript_failure(&output))
}

#[cfg(target_os = "macos")]
fn classify_osascript_failure(output: &std::process::Output) -> AppError {
    let mut details = output.stderr.clone();
    details.extend_from_slice(&output.stdout);
    if let Some(error) = hosts_helper::protocol::try_helper_error_from_output(&details) {
        return error;
    }
    let detail = [
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout),
    ]
    .iter()
    .map(|text| text.trim())
    .filter(|text| !text.is_empty())
    .collect::<Vec<_>>()
    .join("\n");
    let lower = detail.to_ascii_lowercase();
    if lower.contains("cancel") || lower.contains("-128") {
        AppError::new(
            "authorization_cancelled",
            "macOS administrator authorization was cancelled",
        )
    } else {
        AppError::new(
            "authorization_failed",
            format!(
                "macOS authorization process failed ({}): {}",
                output.status,
                if detail.is_empty() {
                    "no diagnostic output"
                } else {
                    &detail
                }
            ),
        )
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::{
        os::unix::process::ExitStatusExt,
        process::{ExitStatus, Output},
    };

    #[test]
    fn silent_signal_termination_reports_process_status_not_denied_credentials() {
        let error = classify_osascript_failure(&Output {
            status: ExitStatus::from_raw(9),
            stdout: vec![],
            stderr: vec![],
        });
        assert_eq!(error.code, "authorization_failed");
        assert!(error.message.contains("SIGKILL"));
        assert!(error.message.contains("no diagnostic output"));
    }

    #[test]
    fn stdout_only_diagnostic_is_not_lost() {
        let error = classify_osascript_failure(&Output {
            status: ExitStatus::from_raw(256),
            stdout: b"native startup failed".to_vec(),
            stderr: vec![],
        });
        assert!(error.message.contains("native startup failed"));
    }
}
