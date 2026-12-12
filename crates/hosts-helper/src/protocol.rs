use std::{
    fs::{File, OpenOptions},
    io::{Read, Take},
    path::Path,
};

use hosts_core::{AppError, RecordSet, digest, parse};
use serde::{Deserialize, Serialize};

pub const MAX_REQUEST_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub version: u32,
    pub expected_digest: String,
    pub target_digest: String,
    pub content: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowsRequestPolicyFacts {
    pub file_owner_matches_directory_owner: bool,
    pub owner_can_write: bool,
    pub administrators_can_read: bool,
    pub non_owner_can_write: bool,
    pub dacl_is_protected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowsAcePrincipal {
    Owner,
    Administrators,
    System,
    TrustedInstaller,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowsAceKind {
    AccessAllowed,
    AccessDenied,
    UnsupportedAccessGranting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowsAceFacts {
    pub principal: WindowsAcePrincipal,
    pub access_mask: u32,
    pub kind: WindowsAceKind,
    pub inherit_only: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowsAclClassification {
    pub owner_can_write: bool,
    pub administrators_can_read: bool,
    pub non_owner_can_write: bool,
    pub unprivileged_can_write: bool,
    pub unprivileged_can_replace_child: bool,
}

pub fn classify_windows_aces(
    aces: &[WindowsAceFacts],
) -> Result<WindowsAclClassification, AppError> {
    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_GENERIC_READ: u32 = 0x0012_0089;

    let mut classification = WindowsAclClassification::default();
    for ace in aces {
        if ace.inherit_only {
            continue;
        }
        match ace.kind {
            WindowsAceKind::AccessDenied => continue,
            WindowsAceKind::UnsupportedAccessGranting => {
                return Err(AppError::new(
                    "unsafe_request",
                    "request DACL contains an unsupported access-granting ACE",
                ));
            }
            WindowsAceKind::AccessAllowed => {}
        }
        let can_write = windows_mask_allows_mutation(ace.access_mask);
        match ace.principal {
            WindowsAcePrincipal::Owner => classification.owner_can_write |= can_write,
            WindowsAcePrincipal::Administrators => {
                classification.administrators_can_read |= ace.access_mask & GENERIC_READ != 0
                    || ace.access_mask & FILE_GENERIC_READ == FILE_GENERIC_READ
                    || ace.access_mask & 0x1000_0000 != 0;
                classification.non_owner_can_write |= can_write;
            }
            WindowsAcePrincipal::System | WindowsAcePrincipal::TrustedInstaller => {
                classification.non_owner_can_write |= can_write;
            }
            WindowsAcePrincipal::Other => {
                classification.non_owner_can_write |= can_write;
                classification.unprivileged_can_write |= can_write;
                classification.unprivileged_can_replace_child |=
                    windows_mask_allows_child_replacement(ace.access_mask);
            }
        }
    }
    Ok(classification)
}

fn windows_mask_allows_child_replacement(mask: u32) -> bool {
    mask & (WINDOWS_MUTATION_RIGHTS & !(0x0000_0002 | 0x0000_0004)) != 0
}

fn windows_mask_allows_mutation(mask: u32) -> bool {
    mask & WINDOWS_MUTATION_RIGHTS != 0
}

const WINDOWS_MUTATION_RIGHTS: u32 = 0x1000_0000 // GENERIC_ALL
    | 0x4000_0000 // GENERIC_WRITE
    | 0x0000_0002 // FILE_WRITE_DATA or FILE_ADD_FILE
    | 0x0000_0004 // FILE_APPEND_DATA or FILE_ADD_SUBDIRECTORY
    | 0x0000_0010 // FILE_WRITE_EA
    | 0x0000_0040 // FILE_DELETE_CHILD
    | 0x0000_0100 // FILE_WRITE_ATTRIBUTES
    | 0x0001_0000 // DELETE
    | 0x0004_0000 // WRITE_DAC
    | 0x0008_0000; // WRITE_OWNER

pub fn validate_windows_request_parent(
    is_directory: bool,
    is_reparse_point: bool,
) -> Result<(), AppError> {
    if is_directory && !is_reparse_point {
        Ok(())
    } else {
        Err(AppError::new(
            "unsafe_request",
            "request parent must be an opened non-reparse directory",
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelperResult {
    pub code: String,
    pub message: String,
}

pub fn validate_windows_request_policy(facts: WindowsRequestPolicyFacts) -> Result<(), AppError> {
    if facts.file_owner_matches_directory_owner
        && facts.owner_can_write
        && facts.administrators_can_read
        && !facts.non_owner_can_write
        && facts.dacl_is_protected
    {
        Ok(())
    } else {
        Err(AppError::new(
            "unsafe_request",
            "request ACL must be protected, owner-writable, Administrators-readable, and deny writes to other identities",
        ))
    }
}

pub fn helper_exit_code(code: &str) -> u8 {
    match code {
        "digest_conflict" => 20,
        "recovery_required" => 21,
        "invalid_request" => 22,
        "invalid_request_path" => 23,
        "request_too_large" => 24,
        "unsafe_request" => 25,
        "unsafe_target" => 26,
        "invalid_hosts" => 27,
        "digest_mismatch" => 28,
        "replace_uncertain" => 29,
        "metadata_failed" => 30,
        "immutable_target" => 31,
        "hosts_read_failed" => 32,
        "hosts_too_large" => 33,
        "backup_failed" => 34,
        "replace_failed" => 35,
        "request_read_failed" => 36,
        "hosts_path_error" => 37,
        "unsafe_lock" => 38,
        "unsafe_backup" => 39,
        "invalid_arguments" => 40,
        "invalid_bootstrap" => 42,
        "not_elevated" => 43,
        "invalid_installation" => 44,
        "unsafe_helper" => 45,
        "helper_changed" => 46,
        "helper_not_installed" => 47,
        "random_failed" => 48,
        "session_auth_failed" => 49,
        "session_timeout" => 50,
        "elevation_check_failed" => 51,
        "session_protocol_error" => 52,
        "session_frame_too_large" => 53,
        "session_io_failed" => 54,
        _ => 41,
    }
}

pub fn helper_error_from_exit_code(exit_code: u32) -> AppError {
    let (code, message) = match exit_code {
        20 => ("digest_conflict", "hosts target changed before replacement"),
        21 => ("recovery_required", "hosts backup recovery is required"),
        22 => ("invalid_request", "helper rejected the request"),
        23 => ("invalid_request_path", "helper rejected the request path"),
        24 => ("request_too_large", "helper request is too large"),
        25 => ("unsafe_request", "helper rejected an unsafe request"),
        26 => ("unsafe_target", "helper rejected an unsafe hosts target"),
        27 => ("invalid_hosts", "helper rejected hosts content"),
        28 => (
            "digest_mismatch",
            "helper request digest does not match content",
        ),
        29 => (
            "replace_uncertain",
            "hosts replacement outcome is uncertain",
        ),
        30 => ("metadata_failed", "hosts metadata preservation failed"),
        31 => ("immutable_target", "hosts target is immutable"),
        32 => (
            "hosts_read_failed",
            "helper could not read the hosts target",
        ),
        33 => ("hosts_too_large", "hosts target is too large"),
        34 => ("backup_failed", "hosts recovery backup failed"),
        35 => ("replace_failed", "hosts replacement failed"),
        36 => ("request_read_failed", "helper could not read the request"),
        37 => (
            "hosts_path_error",
            "helper could not resolve the hosts path",
        ),
        38 => ("unsafe_lock", "helper rejected an unsafe replacement lock"),
        39 => ("unsafe_backup", "helper rejected an unsafe recovery backup"),
        40 => ("invalid_arguments", "helper rejected its command arguments"),
        42 => ("invalid_bootstrap", "helper rejected the session bootstrap"),
        43 => ("not_elevated", "helper process is not elevated"),
        44 => (
            "invalid_installation",
            "application installation is invalid",
        ),
        45 => ("unsafe_helper", "application executable is not protected"),
        46 => ("helper_changed", "application executable identity changed"),
        47 => (
            "helper_not_installed",
            "protected application is not installed",
        ),
        48 => ("random_failed", "secure random generation failed"),
        49 => (
            "session_auth_failed",
            "privileged session authentication failed",
        ),
        50 => ("session_timeout", "privileged session timed out"),
        51 => ("elevation_check_failed", "process elevation check failed"),
        52 => (
            "session_protocol_error",
            "privileged session protocol failed",
        ),
        53 => (
            "session_frame_too_large",
            "privileged session frame is too large",
        ),
        54 => ("session_io_failed", "privileged session I/O failed"),
        _ => ("helper_failed", "privileged hosts helper failed"),
    };
    AppError::new(code, format!("{message} (exit status {exit_code})"))
}

pub fn helper_error_from_output(output: &[u8], exit_code: u32) -> AppError {
    try_helper_error_from_output(output).unwrap_or_else(|| helper_error_from_exit_code(exit_code))
}

pub fn try_helper_error_from_output(output: &[u8]) -> Option<AppError> {
    for start in output
        .iter()
        .enumerate()
        .filter_map(|(index, byte)| (*byte == b'{').then_some(index))
        .rev()
    {
        if let Some(relative_end) = output[start..].iter().rposition(|byte| *byte == b'}') {
            let end = start + relative_end + 1;
            if let Ok(result) = serde_json::from_slice::<HelperResult>(&output[start..end]) {
                return Some(AppError::new(result.code, result.message));
            }
        }
    }
    None
}

pub fn read_request(path: &Path) -> Result<Request, AppError> {
    let bytes = read_private_bytes(path)?;
    let request: Request = serde_json::from_slice(&bytes).map_err(|error| {
        AppError::new("invalid_request", format!("invalid request JSON: {error}"))
    })?;
    validate_request(&request)?;
    Ok(request)
}

pub(crate) fn read_private_bytes(path: &Path) -> Result<Vec<u8>, AppError> {
    if !path.is_absolute() {
        return Err(AppError::new(
            "invalid_request_path",
            "request path must be absolute",
        ));
    }
    let file = open_request(path)?;
    validate_request_file(path, &file)?;

    let mut bytes = Vec::new();
    let mut bounded: Take<File> = file.take((MAX_REQUEST_BYTES + 1) as u64);
    bounded.read_to_end(&mut bytes).map_err(|error| {
        AppError::new(
            "request_read_failed",
            format!("cannot read request: {error}"),
        )
    })?;
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err(AppError::new(
            "request_too_large",
            "request exceeds the 8 MiB limit",
        ));
    }

    Ok(bytes)
}

pub(crate) fn validate_request(request: &Request) -> Result<(), AppError> {
    if request.version != 1 {
        return Err(AppError::new(
            "invalid_request",
            "unsupported request version",
        ));
    }
    for (name, value) in [
        ("expectedDigest", &request.expected_digest),
        ("targetDigest", &request.target_digest),
    ] {
        if value.len() != 64
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(AppError::new(
                "invalid_request",
                format!("{name} must be a lowercase SHA-256 digest"),
            ));
        }
    }
    if digest(request.content.as_bytes()) != request.target_digest {
        return Err(AppError::new(
            "digest_mismatch",
            "target digest does not match request content",
        ));
    }
    let set = RecordSet {
        id: "helper-request".to_owned(),
        name: "helper request".to_owned(),
        content: request.content.clone(),
        enabled: true,
    };
    parse(&set).map_err(|diagnostics| {
        AppError::with_diagnostics(
            "invalid_hosts",
            "request contains invalid hosts data",
            diagnostics,
        )
    })?;
    Ok(())
}

#[cfg(unix)]
fn open_request(path: &Path) -> Result<File, AppError> {
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| {
            AppError::new(
                "unsafe_request",
                format!("cannot safely open request: {error}"),
            )
        })
}

#[cfg(windows)]
fn open_request(path: &Path) -> Result<File, AppError> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
    };

    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|error| {
            AppError::new(
                "unsafe_request",
                format!("cannot safely open request: {error}"),
            )
        })
}

#[cfg(target_os = "macos")]
fn validate_request_file(path: &Path, file: &File) -> Result<(), AppError> {
    use std::os::unix::fs::MetadataExt;

    let metadata = file.metadata().map_err(|error| {
        AppError::new("unsafe_request", format!("cannot inspect request: {error}"))
    })?;
    let parent = path
        .parent()
        .ok_or_else(|| AppError::new("invalid_request_path", "request has no parent directory"))?;
    let parent_file =
        hosts_core::macos_security::open_nofollow(parent, true, false).map_err(|error| {
            AppError::new(
                "unsafe_request",
                format!("cannot safely open request directory: {error}"),
            )
        })?;
    let parent_metadata = parent_file.metadata().map_err(|error| {
        AppError::new(
            "unsafe_request",
            format!("cannot inspect request directory: {error}"),
        )
    })?;
    if !metadata.is_file() || metadata.nlink() != 1 || metadata.uid() != parent_metadata.uid() {
        return Err(AppError::new(
            "unsafe_request",
            "request must be a bounded, singly-linked regular file owned with its directory",
        ));
    }
    if metadata.len() > MAX_REQUEST_BYTES as u64 {
        return Err(AppError::new(
            "request_too_large",
            "request exceeds the 8 MiB limit",
        ));
    }
    hosts_core::macos_security::verify_owner_only(file, false).map_err(|error| {
        AppError::new(
            "unsafe_request",
            format!("request file is not owner-only: {error}"),
        )
    })?;
    hosts_core::macos_security::verify_owner_only(&parent_file, true).map_err(|error| {
        AppError::new(
            "unsafe_request",
            format!("request directory is not owner-only: {error}"),
        )
    })
}

#[cfg(all(unix, not(target_os = "macos")))]
fn validate_request_file(path: &Path, file: &File) -> Result<(), AppError> {
    use std::os::unix::fs::MetadataExt;

    let metadata = file.metadata().map_err(|error| {
        AppError::new("unsafe_request", format!("cannot inspect request: {error}"))
    })?;
    let parent = path
        .parent()
        .ok_or_else(|| AppError::new("invalid_request_path", "request has no parent directory"))?;
    let parent_metadata = std::fs::symlink_metadata(parent).map_err(|error| {
        AppError::new(
            "unsafe_request",
            format!("cannot inspect request directory: {error}"),
        )
    })?;
    if !metadata.is_file()
        || metadata.nlink() != 1
        || metadata.mode() & 0o077 != 0
        || !parent_metadata.is_dir()
        || parent_metadata.mode() & 0o077 != 0
        || metadata.uid() != parent_metadata.uid()
    {
        return Err(AppError::new(
            "unsafe_request",
            "request must be a private, singly-linked regular file in its owner's private directory",
        ));
    }
    if metadata.len() > MAX_REQUEST_BYTES as u64 {
        return Err(AppError::new(
            "request_too_large",
            "request exceeds the 8 MiB limit",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn validate_request_file(path: &Path, file: &File) -> Result<(), AppError> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    let metadata = file.metadata().map_err(|error| {
        AppError::new("unsafe_request", format!("cannot inspect request: {error}"))
    })?;
    let parent = path
        .parent()
        .ok_or_else(|| AppError::new("invalid_request_path", "request has no parent directory"))?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || metadata.len() > MAX_REQUEST_BYTES as u64
    {
        return Err(AppError::new(
            "unsafe_request",
            "request is not a bounded regular file",
        ));
    }
    crate::windows_security::validate_request_file(file, parent)?;
    Ok(())
}
