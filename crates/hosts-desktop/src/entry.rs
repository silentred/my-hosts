use hosts_core::AppError;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Gui,
    CheckAuthorization,
    VerifyInstallation(PathBuf),
    Privileged(PathBuf),
}

pub(crate) fn mode(args: Vec<OsString>) -> Result<Mode, AppError> {
    if args.is_empty() {
        return Ok(Mode::Gui);
    }
    if args.len() == 1 && args[0] == "--check-authorization" {
        return Ok(Mode::CheckAuthorization);
    }
    if args.len() == 2 && args[0] == "--verify-installation" {
        let path = PathBuf::from(&args[1]);
        if path.is_absolute() {
            return Ok(Mode::VerifyInstallation(path));
        }
    }
    if args.len() == 3 && args[0] == "--privileged-session" && args[1] == "--bootstrap" {
        let path = PathBuf::from(&args[2]);
        if path.is_absolute() {
            return Ok(Mode::Privileged(path));
        }
    }
    Err(AppError::new(
        "invalid_arguments",
        "invalid internal session arguments",
    ))
}

pub(crate) fn run_privileged(bootstrap: &Path) -> Result<(), AppError> {
    let installed = crate::paths::installed_application_path()
        .map_err(|error| AppError::new("invalid_installation", error.to_string()))?;
    let actual = std::env::current_exe()
        .map_err(|error| AppError::new("invalid_installation", error.to_string()))?;
    let expected = hosts_platform::validate_installed_application(&installed)?;
    let running = hosts_platform::validate_installed_application(&actual)?;
    hosts_platform::validate_helper_identity(expected, running)?;
    hosts_helper::session::run_session(bootstrap)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn internal_mode_is_strict_and_never_falls_through_to_gui() {
        assert_eq!(mode(vec![]).unwrap(), Mode::Gui);
        assert_eq!(
            mode(vec!["--check-authorization".into()]).unwrap(),
            Mode::CheckAuthorization
        );
        let installed = std::env::temp_dir().join("My Hosts").join("my-hosts.exe");
        assert_eq!(
            mode(vec![
                "--verify-installation".into(),
                installed.clone().into()
            ])
            .unwrap(),
            Mode::VerifyInstallation(installed)
        );
        for args in [
            vec!["--check-authorization", "extra"],
            vec!["--verify-installation"],
            vec!["--verify-installation", "extra"],
            vec!["--privileged-session"],
            vec!["apply-hosts", "--request", "/tmp/a"],
            vec!["--privileged-session", "--bootstrap", "relative"],
            vec!["--privileged-session", "--bootstrap", "/tmp/a", "extra"],
        ] {
            assert!(mode(args.into_iter().map(OsString::from).collect()).is_err());
        }
        let path = std::env::temp_dir().join("bootstrap.json");
        assert_eq!(
            mode(vec![
                "--privileged-session".into(),
                "--bootstrap".into(),
                path.clone().into_os_string()
            ])
            .unwrap(),
            Mode::Privileged(path)
        );
    }
}
