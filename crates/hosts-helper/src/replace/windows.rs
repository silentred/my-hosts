use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};

use hosts_core::{AppError, digest};
use windows_sys::Win32::{
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        GetFileInformationByHandle, ReplaceFileW,
    },
    System::SystemInformation::GetSystemDirectoryW,
};

use crate::{
    protocol::{Request, validate_request},
    replace::io_error,
};

pub fn windows_hosts_path() -> Result<PathBuf, AppError> {
    let mut buffer = vec![0u16; 260];
    loop {
        let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
        if length == 0 {
            return Err(io_error(
                "hosts_path_error",
                "cannot resolve Windows system directory",
                std::io::Error::last_os_error(),
            ));
        }
        if (length as usize) < buffer.len() {
            buffer.truncate(length as usize);
            let mut path = PathBuf::from(String::from_utf16(&buffer).map_err(|_| {
                AppError::new(
                    "hosts_path_error",
                    "Windows system directory is not valid UTF-16",
                )
            })?);
            path.push("drivers");
            path.push("etc");
            path.push("hosts");
            return Ok(path);
        }
        buffer.resize(length as usize + 1, 0);
    }
}

pub fn replace_target(target: &Path, request: &Request) -> Result<(), AppError> {
    validate_request(request)?;
    let parent = target
        .parent()
        .ok_or_else(|| AppError::new("unsafe_target", "hosts target has no parent"))?;
    let _replacement_lock = acquire_replacement_lock(parent)?;
    let (mut original_file, original_identity) = open_target(target)?;
    let original = read_open_file(&mut original_file)?;
    if digest(&original) != request.expected_digest {
        return Err(AppError::new(
            "digest_conflict",
            "hosts target changed before replacement",
        ));
    }

    let unique = format!("{}-{}", std::process::id(), request.target_digest);
    let stage = parent.join(format!(".hosts-manager-stage-{unique}"));
    let backup = parent.join(".hosts-manager.backup");
    let pending_backup = parent.join(".hosts-manager.backup.next");
    reconcile_pending_backup(&pending_backup, &backup)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&stage)
        .map_err(|error| {
            io_error(
                "replace_failed",
                "cannot exclusively create staged hosts",
                error,
            )
        })?;
    let stage_guard = CleanupPath(stage.clone());
    file.write_all(request.content.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| io_error("replace_failed", "cannot flush staged hosts", error))?;
    drop(file);
    let (mut verified_file, verified_identity) = open_target(target)?;
    if verified_identity != original_identity
        || digest(&read_open_file(&mut verified_file)?) != request.expected_digest
    {
        return Err(AppError::new(
            "digest_conflict",
            "hosts target identity or content changed before replacement",
        ));
    }

    let target_wide = wide(target);
    let stage_wide = wide(&stage);
    let pending_backup_wide = wide(&pending_backup);
    if unsafe {
        ReplaceFileW(
            target_wide.as_ptr(),
            stage_wide.as_ptr(),
            pending_backup_wide.as_ptr(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(AppError::new(
            "replace_uncertain",
            format!(
                "ReplaceFileW failed; recovery backup may remain at {}: {}",
                pending_backup.display(),
                std::io::Error::last_os_error()
            ),
        ));
    }
    drop(verified_file);
    drop(stage_guard);
    let (mut actual_file, _) = open_target(target).map_err(|error| {
        AppError::new(
            "replace_uncertain",
            format!(
                "hosts was replaced but readback open failed; pending backup retained at {}: {error}",
                pending_backup.display()
            ),
        )
    })?;
    let actual = read_open_file(&mut actual_file).map_err(|error| {
        AppError::new(
            "replace_uncertain",
            format!(
                "hosts was replaced but readback failed; pending backup retained at {}: {error}",
                pending_backup.display()
            ),
        )
    })?;
    if digest(&actual) != request.target_digest {
        return Err(AppError::new(
            "replace_uncertain",
            format!(
                "hosts readback did not match; backup retained at {}",
                pending_backup.display()
            ),
        ));
    }
    rotate_backup(&pending_backup, &backup)?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TargetIdentity {
    volume: u32,
    index: u64,
}

struct CleanupPath(PathBuf);

impl Drop for CleanupPath {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn open_target(path: &Path) -> Result<(File, TargetIdentity), AppError> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|error| io_error("unsafe_target", "cannot safely open hosts target", error))?;
    let metadata = file
        .metadata()
        .map_err(|error| io_error("unsafe_target", "cannot inspect hosts target", error))?;
    let information = file_information(&file)?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || information.nNumberOfLinks != 1
    {
        return Err(AppError::new(
            "unsafe_target",
            "hosts target must be a non-reparse, singly-linked regular file",
        ));
    }
    if metadata.file_attributes() & FILE_ATTRIBUTE_READONLY != 0 {
        return Err(AppError::new(
            "immutable_target",
            "hosts target is read-only",
        ));
    }
    Ok((
        file,
        TargetIdentity {
            volume: information.dwVolumeSerialNumber,
            index: ((information.nFileIndexHigh as u64) << 32) | information.nFileIndexLow as u64,
        },
    ))
}

fn file_information(file: &File) -> Result<BY_HANDLE_FILE_INFORMATION, AppError> {
    let mut information = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle().cast(), &mut information) } == 0 {
        return Err(io_error(
            "unsafe_target",
            "cannot inspect hosts handle identity",
            std::io::Error::last_os_error(),
        ));
    }
    Ok(information)
}

fn read_open_file(file: &mut File) -> Result<Vec<u8>, AppError> {
    let bytes = file
        .rewind()
        .and_then(|()| {
            let mut bytes = Vec::new();
            file.take((crate::protocol::MAX_REQUEST_BYTES + 1) as u64)
                .read_to_end(&mut bytes)?;
            Ok(bytes)
        })
        .map_err(|error| io_error("hosts_read_failed", "cannot read hosts target", error))?;
    if bytes.len() > crate::protocol::MAX_REQUEST_BYTES {
        Err(AppError::new(
            "hosts_too_large",
            "hosts target exceeds the 8 MiB limit",
        ))
    } else {
        Ok(bytes)
    }
}

fn acquire_replacement_lock(parent: &Path) -> Result<File, AppError> {
    let path = parent.join(".hosts-manager.lock");
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(file) => {
            crate::windows_security::secure_privileged_path(&path)?;
            file
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .map_err(|open_error| {
                io_error(
                    "unsafe_lock",
                    "cannot safely open replacement lock",
                    open_error,
                )
            })?,
        Err(error) => {
            return Err(io_error(
                "replace_failed",
                "cannot create replacement lock",
                error,
            ));
        }
    };
    crate::windows_security::validate_privileged_file(&file)?;
    file.lock()
        .map_err(|error| io_error("replace_failed", "cannot acquire replacement lock", error))?;
    Ok(file)
}

fn reconcile_pending_backup(pending: &Path, backup: &Path) -> Result<(), AppError> {
    if pending
        .try_exists()
        .map_err(|error| io_error("backup_failed", "cannot inspect pending backup", error))?
    {
        rotate_backup(pending, backup)?;
    }
    Ok(())
}

fn rotate_backup(pending: &Path, backup: &Path) -> Result<(), AppError> {
    if backup
        .try_exists()
        .map_err(|error| io_error("backup_failed", "cannot inspect backup", error))?
    {
        let backup_wide = wide(backup);
        let pending_wide = wide(pending);
        if unsafe {
            ReplaceFileW(
                backup_wide.as_ptr(),
                pending_wide.as_ptr(),
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(io_error(
                "replace_uncertain",
                "cannot rotate recovery backup",
                std::io::Error::last_os_error(),
            ));
        }
    } else {
        fs::rename(pending, backup).map_err(|error| {
            io_error("replace_uncertain", "cannot install recovery backup", error)
        })?;
    }
    Ok(())
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}
