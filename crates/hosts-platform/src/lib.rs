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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HelperPathPolicyFacts {
    pub regular_file: bool,
    pub final_symlink: bool,
    pub privileged_owner: bool,
    pub writable_by_unprivileged: bool,
    pub ancestors_privileged: bool,
    pub ancestors_writable_by_unprivileged: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoredHelperIdentity {
    pub first: u64,
    pub second: u64,
}

pub fn validate_helper_path_policy(facts: HelperPathPolicyFacts) -> Result<(), AppError> {
    if facts.regular_file
        && !facts.final_symlink
        && facts.privileged_owner
        && !facts.writable_by_unprivileged
        && facts.ancestors_privileged
        && !facts.ancestors_writable_by_unprivileged
    {
        Ok(())
    } else {
        Err(AppError::new(
            "unsafe_helper",
            "helper must be a privileged-owner regular file under privileged, non-user-writable ancestors",
        ))
    }
}

pub fn validate_helper_identity(
    expected: StoredHelperIdentity,
    actual: StoredHelperIdentity,
) -> Result<(), AppError> {
    if expected == actual {
        Ok(())
    } else {
        Err(AppError::new(
            "helper_changed",
            "installed helper identity changed before authorization",
        ))
    }
}

pub fn decode_helper_error(output: &[u8], exit_code: u32) -> AppError {
    hosts_helper::protocol::helper_error_from_output(output, exit_code)
}

pub struct SystemHosts {
    helper_path: PathBuf,
    helper_identity: StoredHelperIdentity,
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
        let helper_identity = inspect_installed_helper(&helper_path)?;
        Ok(Self {
            helper_path,
            helper_identity,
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
        secure_created_file(&path, &file)?;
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
        let current_identity = inspect_installed_helper(&self.helper_path)?;
        validate_helper_identity(self.helper_identity, current_identity)?;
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
fn inspect_installed_helper(path: &Path) -> Result<StoredHelperIdentity, AppError> {
    use std::os::unix::fs::MetadataExt;

    let file = hosts_core::macos_security::open_nofollow(path, false, false).map_err(|error| {
        AppError::new(
            "unsafe_helper",
            format!("cannot safely open installed helper: {error}"),
        )
    })?;
    let metadata = file.metadata().map_err(|error| {
        AppError::new(
            "unsafe_helper",
            format!("cannot inspect installed helper: {error}"),
        )
    })?;
    let mut ancestors_privileged = true;
    let mut ancestors_writable = false;
    let mut ancestor = path.parent();
    while let Some(directory) = ancestor {
        let ancestor_file = hosts_core::macos_security::open_nofollow(directory, true, false)
            .map_err(|error| {
                AppError::new(
                    "unsafe_helper",
                    format!(
                        "cannot safely open helper ancestor {}: {error}",
                        directory.display()
                    ),
                )
            })?;
        let ancestor_metadata = ancestor_file.metadata().map_err(|error| {
            AppError::new(
                "unsafe_helper",
                format!(
                    "cannot inspect helper ancestor {}: {error}",
                    directory.display()
                ),
            )
        })?;
        hosts_core::macos_security::verify_no_mutating_allow(&ancestor_file).map_err(|error| {
            AppError::new(
                "unsafe_helper",
                format!(
                    "helper ancestor {} has a mutating extended ACL: {error}",
                    directory.display()
                ),
            )
        })?;
        ancestors_privileged &= ancestor_metadata.is_dir() && ancestor_metadata.uid() == 0;
        ancestors_writable |= ancestor_metadata.mode() & 0o022 != 0;
        ancestor = directory.parent();
    }
    hosts_core::macos_security::verify_no_mutating_allow(&file).map_err(|error| {
        AppError::new(
            "unsafe_helper",
            format!("installed helper has a mutating extended ACL: {error}"),
        )
    })?;
    validate_helper_path_policy(HelperPathPolicyFacts {
        regular_file: metadata.is_file() && metadata.nlink() == 1 && metadata.mode() & 0o111 != 0,
        final_symlink: false,
        privileged_owner: metadata.uid() == 0,
        writable_by_unprivileged: metadata.mode() & 0o022 != 0,
        ancestors_privileged,
        ancestors_writable_by_unprivileged: ancestors_writable,
    })?;
    Ok(StoredHelperIdentity {
        first: metadata.dev(),
        second: metadata.ino(),
    })
}

#[cfg(all(unix, not(target_os = "macos")))]
fn inspect_installed_helper(path: &Path) -> Result<StoredHelperIdentity, AppError> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| {
            AppError::new(
                "unsafe_helper",
                format!("cannot safely open installed helper: {error}"),
            )
        })?;
    let metadata = file.metadata().map_err(|error| {
        AppError::new(
            "unsafe_helper",
            format!("cannot inspect installed helper: {error}"),
        )
    })?;
    let mut ancestors_privileged = true;
    let mut ancestors_writable = false;
    let mut ancestor = path.parent();
    while let Some(directory) = ancestor {
        let ancestor_metadata = fs::symlink_metadata(directory).map_err(|error| {
            AppError::new(
                "unsafe_helper",
                format!(
                    "cannot inspect helper ancestor {}: {error}",
                    directory.display()
                ),
            )
        })?;
        ancestors_privileged &= ancestor_metadata.is_dir()
            && !ancestor_metadata.file_type().is_symlink()
            && ancestor_metadata.uid() == 0;
        ancestors_writable |= ancestor_metadata.mode() & 0o022 != 0;
        ancestor = directory.parent();
    }
    validate_helper_path_policy(HelperPathPolicyFacts {
        regular_file: metadata.is_file() && metadata.nlink() == 1 && metadata.mode() & 0o111 != 0,
        final_symlink: metadata.file_type().is_symlink(),
        privileged_owner: metadata.uid() == 0,
        writable_by_unprivileged: metadata.mode() & 0o022 != 0,
        ancestors_privileged,
        ancestors_writable_by_unprivileged: ancestors_writable,
    })?;
    Ok(StoredHelperIdentity {
        first: metadata.dev(),
        second: metadata.ino(),
    })
}

#[cfg(windows)]
fn inspect_installed_helper(path: &Path) -> Result<StoredHelperIdentity, AppError> {
    windows::inspect_installed_helper(path)
}

#[cfg(not(any(unix, windows)))]
fn inspect_installed_helper(_path: &Path) -> Result<StoredHelperIdentity, AppError> {
    Err(AppError::new(
        "unsupported_platform",
        "installed helper validation is unsupported on this platform",
    ))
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

#[cfg(target_os = "macos")]
fn set_private_directory(path: &Path) -> Result<(), AppError> {
    let directory =
        hosts_core::macos_security::open_nofollow(path, true, false).map_err(|error| {
            AppError::new(
                "request_create_failed",
                format!("cannot open private request directory: {error}"),
            )
        })?;
    hosts_core::macos_security::normalize_owner_only(&directory, true).map_err(|error| {
        AppError::new(
            "request_create_failed",
            format!("cannot secure request directory: {error}"),
        )
    })
}

#[cfg(all(unix, not(target_os = "macos")))]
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
    hosts_helper::windows_security::secure_request_path(path, true)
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

#[cfg(target_os = "macos")]
fn secure_created_file(_path: &Path, file: &fs::File) -> Result<(), AppError> {
    hosts_core::macos_security::normalize_owner_only(file, false).map_err(|error| {
        AppError::new(
            "request_create_failed",
            format!("cannot secure request file: {error}"),
        )
    })
}

#[cfg(windows)]
fn secure_created_file(path: &Path, _file: &fs::File) -> Result<(), AppError> {
    hosts_helper::windows_security::secure_request_path(path, false)
}

#[cfg(not(any(target_os = "macos", windows)))]
fn secure_created_file(_path: &Path, _file: &fs::File) -> Result<(), AppError> {
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
mod macos_request_tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn request_directory_and_file_drop_inherited_extended_acl() {
        let parent = tempfile::tempdir().unwrap();
        let status = Command::new("/bin/chmod")
            .args(["+a", "everyone allow write,file_inherit,directory_inherit"])
            .arg(parent.path())
            .status()
            .unwrap();
        assert!(status.success());
        let directory = parent.path().join("request");
        fs::create_dir(&directory).unwrap();
        set_private_directory(&directory).unwrap();

        let path = directory.join("request.json");
        let mut options = fs::OpenOptions::new();
        options.write(true).read(true).create_new(true);
        set_private_file_options(&mut options);
        let file = options.open(&path).unwrap();
        secure_created_file(&path, &file).unwrap();

        let directory = hosts_core::macos_security::open_nofollow(&directory, true, false).unwrap();
        hosts_core::macos_security::verify_owner_only(&directory, true).unwrap();
        hosts_core::macos_security::verify_owner_only(&file, false).unwrap();
    }
}
