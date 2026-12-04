use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use hosts_core::{AppError, HostsAccess, digest};
use hosts_helper::{production_hosts_path, protocol::Request};

pub mod linux;
pub mod macos;
pub mod windows;

pub struct SystemHosts {
    helper_path: PathBuf,
    target_path: PathBuf,
}

impl SystemHosts {
    pub fn new(helper_path: PathBuf) -> Result<Self, AppError> {
        if !helper_path.is_absolute() {
            return Err(AppError::new(
                "invalid_helper",
                "helper path must be absolute",
            ));
        }
        let metadata = fs::symlink_metadata(&helper_path).map_err(|error| {
            AppError::new(
                "invalid_helper",
                format!("cannot inspect helper executable: {error}"),
            )
        })?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(AppError::new(
                "invalid_helper",
                "helper must be a regular, non-symlink file",
            ));
        }
        let helper_path = fs::canonicalize(helper_path).map_err(|error| {
            AppError::new(
                "invalid_helper",
                format!("cannot resolve helper executable: {error}"),
            )
        })?;
        Ok(Self {
            helper_path,
            target_path: production_hosts_path()?,
        })
    }

    fn create_request(
        &self,
        expected_digest: &str,
        content: &str,
    ) -> Result<(tempfile::TempDir, PathBuf), AppError> {
        let directory = tempfile::Builder::new()
            .prefix("hosts-manager-request-")
            .tempdir()
            .map_err(|error| {
                AppError::new(
                    "request_create_failed",
                    format!("cannot create private request directory: {error}"),
                )
            })?;
        set_private_directory(directory.path())?;
        let path = directory.path().join("request.json");
        let request = Request {
            version: 1,
            expected_digest: expected_digest.to_owned(),
            target_digest: digest(content.as_bytes()),
            content: content.to_owned(),
        };
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        set_private_file_options(&mut options);
        let mut file = options.open(&path).map_err(|error| {
            AppError::new(
                "request_create_failed",
                format!("cannot create request file: {error}"),
            )
        })?;
        secure_created_file(&path)?;
        let bytes = serde_json::to_vec(&request).map_err(|error| {
            AppError::new(
                "request_create_failed",
                format!("cannot encode helper request: {error}"),
            )
        })?;
        file.write_all(&bytes)
            .and_then(|()| file.sync_all())
            .map_err(|error| {
                AppError::new(
                    "request_create_failed",
                    format!("cannot durably write helper request: {error}"),
                )
            })?;
        Ok((directory, path))
    }
}

impl HostsAccess for SystemHosts {
    fn read(&self) -> Result<Vec<u8>, AppError> {
        fs::read(&self.target_path).map_err(|error| {
            AppError::new(
                "hosts_read_failed",
                format!("cannot read system hosts file: {error}"),
            )
        })
    }

    fn apply(&self, expected_digest: &str, content: &str) -> Result<(), AppError> {
        let (_request_directory, request_path) = self.create_request(expected_digest, content)?;
        authorize(&self.helper_path, &request_path)?;
        let actual = self.read()?;
        if digest(&actual) != digest(content.as_bytes()) {
            return Err(AppError::new(
                "apply_readback_mismatch",
                "helper exited but system hosts readback does not match",
            ));
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn authorize(helper: &Path, request: &Path) -> Result<(), AppError> {
    macos::authorize(helper, request)
}

#[cfg(target_os = "linux")]
fn authorize(helper: &Path, request: &Path) -> Result<(), AppError> {
    linux::authorize(helper, request)
}

#[cfg(target_os = "windows")]
fn authorize(helper: &Path, request: &Path) -> Result<(), AppError> {
    windows::authorize(helper, request)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn authorize(_helper: &Path, _request: &Path) -> Result<(), AppError> {
    Err(AppError::new(
        "unsupported_platform",
        "system hosts authorization is unsupported on this platform",
    ))
}

#[cfg(unix)]
fn set_private_directory(path: &Path) -> Result<(), AppError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|error| {
        AppError::new(
            "request_create_failed",
            format!("cannot secure request directory: {error}"),
        )
    })
}

#[cfg(windows)]
fn set_private_directory(path: &Path) -> Result<(), AppError> {
    hosts_core::secure_current_user_path(path, true)
}

#[cfg(not(any(unix, windows)))]
fn set_private_directory(_path: &Path) -> Result<(), AppError> {
    Err(AppError::new(
        "unsupported_platform",
        "private request permissions are unsupported on this platform",
    ))
}

#[cfg(unix)]
fn set_private_file_options(options: &mut fs::OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
}

#[cfg(not(unix))]
fn set_private_file_options(_options: &mut fs::OpenOptions) {}

#[cfg(windows)]
fn secure_created_file(path: &Path) -> Result<(), AppError> {
    hosts_core::secure_current_user_path(path, false)
}

#[cfg(not(windows))]
fn secure_created_file(_path: &Path) -> Result<(), AppError> {
    Ok(())
}
