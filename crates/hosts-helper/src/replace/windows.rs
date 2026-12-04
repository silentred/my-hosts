use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

use hosts_core::{AppError, digest};
use windows_sys::Win32::{
    Storage::FileSystem::{FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT, ReplaceFileW},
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
    let metadata = fs::symlink_metadata(target)
        .map_err(|error| io_error("unsafe_target", "cannot inspect hosts target", error))?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || metadata.number_of_links().unwrap_or(0) != 1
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
    let original = fs::read(target)
        .map_err(|error| io_error("hosts_read_failed", "cannot read hosts target", error))?;
    if digest(&original) != request.expected_digest {
        return Err(AppError::new(
            "digest_conflict",
            "hosts target changed before replacement",
        ));
    }

    let parent = target
        .parent()
        .ok_or_else(|| AppError::new("unsafe_target", "hosts target has no parent"))?;
    let unique = format!("{}-{}", std::process::id(), request.target_digest);
    let stage = parent.join(format!(".hosts-manager-stage-{unique}"));
    let backup = parent.join(".hosts-manager.backup");
    if backup
        .try_exists()
        .map_err(|error| io_error("replace_failed", "cannot inspect recovery backup", error))?
    {
        return Err(AppError::new(
            "recovery_required",
            format!("a prior recovery backup remains at {}", backup.display()),
        ));
    }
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
    file.write_all(request.content.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| io_error("replace_failed", "cannot flush staged hosts", error))?;
    drop(file);
    if digest(
        &fs::read(target)
            .map_err(|error| io_error("hosts_read_failed", "cannot reread hosts target", error))?,
    ) != request.expected_digest
    {
        let _ = fs::remove_file(&stage);
        return Err(AppError::new(
            "digest_conflict",
            "hosts target changed before replacement",
        ));
    }

    let target_wide = wide(target);
    let stage_wide = wide(&stage);
    let backup_wide = wide(&backup);
    if unsafe {
        ReplaceFileW(
            target_wide.as_ptr(),
            stage_wide.as_ptr(),
            backup_wide.as_ptr(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        let _ = fs::remove_file(&stage);
        return Err(AppError::new(
            "replace_uncertain",
            format!(
                "ReplaceFileW failed; recovery backup may remain at {}: {}",
                backup.display(),
                std::io::Error::last_os_error()
            ),
        ));
    }
    let actual = fs::read(target).map_err(|error| {
        AppError::new(
            "replace_uncertain",
            format!(
                "hosts was replaced but readback failed; backup retained at {}: {error}",
                backup.display()
            ),
        )
    })?;
    if digest(&actual) != request.target_digest {
        return Err(AppError::new(
            "replace_uncertain",
            format!(
                "hosts readback did not match; backup retained at {}",
                backup.display()
            ),
        ));
    }
    fs::remove_file(&backup).map_err(|error| {
        AppError::new(
            "replace_uncertain",
            format!(
                "hosts was replaced but backup cleanup failed at {}: {error}",
                backup.display()
            ),
        )
    })?;
    Ok(())
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}
