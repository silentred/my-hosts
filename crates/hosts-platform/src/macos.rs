pub const APPLICATION_EXECUTABLE: &str = "/Applications/My Hosts.app/Contents/MacOS/my-hosts";

#[cfg(target_os = "macos")]
use hosts_core::AppError;
#[cfg(target_os = "macos")]
use std::path::Path;

// The packaged GUI carries the worker bytes. No executable in the drag-installed
// bundle or in the user's temporary directory is launched with administrator rights.
#[cfg(all(target_os = "macos", feature = "macos-bundle"))]
const SESSION_BINARY: &[u8] = include_bytes!(env!("MY_HOSTS_SESSION_BINARY"));

#[cfg(all(target_os = "macos", not(feature = "macos-bundle")))]
pub(crate) fn authorize(_: &Path, _: &Path) -> Result<(), AppError> {
    Err(AppError::new(
        "invalid_installation",
        "install My Hosts from the disk image to update system hosts",
    ))
}

#[cfg(all(target_os = "macos", any(feature = "macos-bundle", test)))]
const STAGE_SESSION: &str = include_str!("macos_session.sh");

#[cfg(all(target_os = "macos", any(feature = "macos-bundle", test)))]
const AUTHORIZE_SESSION: &str = r#"on run argv
    set commandLine to "/usr/bin/env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin /bin/sh -c"
    repeat with argument in argv
        set commandLine to commandLine & " " & quoted form of (contents of argument)
    end repeat
    do shell script commandLine with administrator privileges
end run"#;

#[cfg(all(target_os = "macos", feature = "macos-bundle"))]
pub(crate) fn authorize(_: &Path, request: &Path) -> Result<(), AppError> {
    use std::{fs::OpenOptions, io::Write, os::unix::fs::OpenOptionsExt, process::Command};
    let source = request.with_file_name("session-image");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&source)
        .map_err(|e| AppError::new("request_create_failed", e.to_string()))?;
    file.write_all(SESSION_BINARY)
        .map_err(|e| AppError::new("request_create_failed", e.to_string()))?;
    drop(file);

    let output = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            AUTHORIZE_SESSION,
            "--",
            STAGE_SESSION,
            "my-hosts-session",
        ])
        .arg(&source)
        .arg(request)
        .arg(hosts_core::digest(SESSION_BINARY))
        .arg(SESSION_BINARY.len().to_string())
        .arg(unsafe { libc::getuid() }.to_string())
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

#[cfg(all(target_os = "macos", any(feature = "macos-bundle", test)))]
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
    fn launcher_verifies_private_copy_and_cleans_it_up() {
        exercise_staging(false);
    }

    #[test]
    #[ignore = "native AppleScript smoke; requires permission for osascript to launch shell commands"]
    fn native_apple_script_stages_without_requesting_admin_rights() {
        exercise_staging(true);
    }

    fn exercise_staging(use_apple_script: bool) {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("worker's image");
        let marker = dir.path().join("会话 ' marker");
        let original = b"#!/bin/sh\nprintf '%s' \"$0\" > \"$1\"\n";
        std::fs::write(&image, original).unwrap();
        let script = AUTHORIZE_SESSION.replace(" with administrator privileges", "");
        let run = || {
            let mut command = if use_apple_script {
                let mut command = std::process::Command::new("/usr/bin/osascript");
                command.args(["-e", &script, "--"]);
                command
            } else {
                let mut command = std::process::Command::new("/bin/sh");
                command.arg("-c");
                command
            };
            command
                .args([STAGE_SESSION, "my-hosts-session"])
                .arg(&image)
                .arg(&marker)
                .arg(hosts_core::digest(original))
                .arg(original.len().to_string())
                .arg(unsafe { libc::getuid() }.to_string())
                .output()
                .unwrap()
        };
        let result = run();
        assert!(
            result.status.success(),
            "{}: {}",
            result.status,
            String::from_utf8_lossy(&result.stderr)
        );
        let copy = std::fs::read_to_string(&marker).unwrap();
        assert!(copy.starts_with("/private/tmp/com.my-hosts.session."));
        assert!(!Path::new(&copy).parent().unwrap().exists());
        std::fs::remove_file(&marker).unwrap();
        std::fs::write(image.as_path(), b"#!/bin/sh\ntouch \"$1\"\n").unwrap();
        let result = run();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("helper_changed"));
        assert!(!marker.exists());
    }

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
