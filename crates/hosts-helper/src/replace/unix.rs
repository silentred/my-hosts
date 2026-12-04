use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use hosts_core::{AppError, digest};

use crate::{
    protocol::{MAX_REQUEST_BYTES, Request, validate_request},
    replace::io_error,
};

static UNIQUE: AtomicU64 = AtomicU64::new(0);

pub fn replace_target(target: &Path, request: &Request) -> Result<(), AppError> {
    validate_request(request)?;
    let parent = target
        .parent()
        .ok_or_else(|| AppError::new("unsafe_target", "hosts target has no parent"))?;
    let _replacement_lock = acquire_replacement_lock(parent)?;
    let mut original = open_target(target)?;
    let metadata = original
        .metadata()
        .map_err(|error| io_error("unsafe_target", "cannot inspect hosts target", error))?;
    validate_target_metadata(&metadata)?;
    validate_mutable(&original)?;

    let mut original_bytes = Vec::new();
    Read::by_ref(&mut original)
        .take((MAX_REQUEST_BYTES + 1) as u64)
        .read_to_end(&mut original_bytes)
        .map_err(|error| io_error("hosts_read_failed", "cannot read hosts target", error))?;
    if original_bytes.len() > MAX_REQUEST_BYTES {
        return Err(AppError::new(
            "hosts_too_large",
            "hosts target exceeds the 8 MiB limit",
        ));
    }
    if digest(&original_bytes) != request.expected_digest {
        return Err(AppError::new(
            "digest_conflict",
            "hosts target changed before replacement",
        ));
    }
    if digest(request.content.as_bytes()) != request.target_digest {
        return Err(AppError::new(
            "digest_mismatch",
            "target digest does not match request content",
        ));
    }

    let stage_path = sibling_path(parent, ".hosts-manager-stage");
    let backup_path = parent.join(".hosts-manager.backup");
    let pending_backup_path = parent.join(".hosts-manager.backup.next");
    reconcile_pending_backup(parent, &pending_backup_path, &backup_path)?;
    let mut stage = CleanupFile::new(&stage_path, create_private(&stage_path)?);
    let mut pending_backup = match create_private(&pending_backup_path) {
        Ok(file) => file,
        Err(error) => {
            return Err(error);
        }
    };

    let before_replace = (|| {
        pending_backup
            .write_all(&original_bytes)
            .map_err(|error| io_error("backup_failed", "cannot write recovery backup", error))?;
        pending_backup
            .sync_all()
            .map_err(|error| io_error("backup_failed", "cannot flush recovery backup", error))?;

        stage
            .write_all(request.content.as_bytes())
            .map_err(|error| io_error("replace_failed", "cannot write staged hosts", error))?;
        stage
            .sync_all()
            .map_err(|error| io_error("replace_failed", "cannot flush staged hosts", error))?;
        copy_metadata(&original, &stage, &metadata)?;
        stage
            .sync_all()
            .map_err(|error| io_error("replace_failed", "cannot flush staged metadata", error))?;

        verify_unchanged(target, &metadata, &request.expected_digest)?;
        sync_directory(parent)?;
        Ok::<(), AppError>(())
    })();
    if let Err(error) = before_replace {
        let _ = fs::remove_file(&pending_backup_path);
        return Err(error);
    }

    fs::rename(&stage_path, target).map_err(|error| {
        AppError::new(
            "replace_uncertain",
            format!(
                "cannot atomically replace hosts; pending backup retained at {}: {error}",
                pending_backup_path.display()
            ),
        )
    })?;
    if let Err(error) = sync_directory(parent) {
        return Err(AppError::new(
            "replace_uncertain",
            format!(
                "hosts was replaced but directory flush failed; pending backup retained at {}: {error}",
                pending_backup_path.display()
            ),
        ));
    }
    let readback = read_target(target).map_err(|error| {
        AppError::new(
            "replace_uncertain",
            format!(
                "hosts was replaced but readback failed; pending backup retained at {}: {error}",
                pending_backup_path.display()
            ),
        )
    })?;
    if digest(&readback) != request.target_digest {
        return Err(AppError::new(
            "replace_uncertain",
            format!(
                "hosts readback did not match; pending backup retained at {}",
                pending_backup_path.display()
            ),
        ));
    }

    fs::rename(&pending_backup_path, &backup_path).map_err(|error| {
        AppError::new(
            "replace_uncertain",
            format!(
                "hosts was replaced but backup rotation failed from {} to {}: {error}",
                pending_backup_path.display(),
                backup_path.display()
            ),
        )
    })?;
    sync_directory(parent)?;
    Ok(())
}

struct CleanupFile {
    path: PathBuf,
    file: File,
}

impl CleanupFile {
    fn new(path: &Path, file: File) -> Self {
        Self {
            path: path.to_owned(),
            file,
        }
    }
}

impl std::ops::Deref for CleanupFile {
    type Target = File;

    fn deref(&self) -> &Self::Target {
        &self.file
    }
}

impl std::ops::DerefMut for CleanupFile {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.file
    }
}

impl Drop for CleanupFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn acquire_replacement_lock(parent: &Path) -> Result<File, AppError> {
    let path = parent.join(".hosts-manager.lock");
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&path)
                .map_err(|open_error| {
                    io_error(
                        "unsafe_lock",
                        "cannot safely open replacement lock",
                        open_error,
                    )
                })?;
            validate_private_helper_file(&file, "replacement lock")?;
            file
        }
        Err(error) => {
            return Err(io_error(
                "replace_failed",
                "cannot create replacement lock",
                error,
            ));
        }
    };
    file.lock().map_err(|error| {
        io_error(
            "replace_failed",
            "cannot acquire hosts replacement lock",
            error,
        )
    })?;
    Ok(file)
}

fn reconcile_pending_backup(parent: &Path, pending: &Path, backup: &Path) -> Result<(), AppError> {
    if !pending
        .try_exists()
        .map_err(|error| io_error("backup_failed", "cannot inspect pending backup", error))?
    {
        return Ok(());
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(pending)
        .map_err(|error| io_error("backup_failed", "cannot safely open pending backup", error))?;
    validate_private_helper_file(&file, "pending backup")?;
    fs::rename(pending, backup)
        .map_err(|error| io_error("backup_failed", "cannot reconcile pending backup", error))?;
    sync_directory(parent)
}

fn validate_private_helper_file(file: &File, name: &str) -> Result<(), AppError> {
    let metadata = file
        .metadata()
        .map_err(|error| io_error("unsafe_backup", &format!("cannot inspect {name}"), error))?;
    if !metadata.is_file()
        || metadata.nlink() != 1
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o077 != 0
    {
        return Err(AppError::new(
            "unsafe_backup",
            format!("{name} is not a private, singly-linked regular file"),
        ));
    }
    Ok(())
}

fn open_target(path: &Path) -> Result<File, AppError> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| io_error("unsafe_target", "cannot safely open hosts target", error))
}

fn read_target(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    read_open_file(&mut file)
}

fn read_open_file(file: &mut File) -> std::io::Result<Vec<u8>> {
    file.rewind()?;
    let mut bytes = Vec::new();
    Read::by_ref(file)
        .take((MAX_REQUEST_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err(std::io::Error::other(
            "hosts target exceeds the 8 MiB limit",
        ));
    }
    Ok(bytes)
}

fn validate_target_metadata(metadata: &fs::Metadata) -> Result<(), AppError> {
    if !metadata.is_file() || metadata.nlink() != 1 || metadata.uid() != unsafe { libc::geteuid() }
    {
        return Err(AppError::new(
            "unsafe_target",
            "hosts target must be an elevated-user-owned, singly-linked regular file",
        ));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn validate_mutable(file: &File) -> Result<(), AppError> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstat(file.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
        return Err(io_error(
            "unsafe_target",
            "cannot inspect hosts flags",
            std::io::Error::last_os_error(),
        ));
    }
    let flags = unsafe { stat.assume_init() }.st_flags;
    if flags & (libc::UF_IMMUTABLE | libc::UF_APPEND | libc::SF_IMMUTABLE | libc::SF_APPEND) != 0 {
        return Err(AppError::new(
            "immutable_target",
            "hosts target is immutable or append-only",
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn validate_mutable(file: &File) -> Result<(), AppError> {
    const FS_IOC_GETFLAGS: libc::c_ulong = 0x8008_6601;
    const FS_IMMUTABLE_FL: libc::c_long = 0x10;
    const FS_APPEND_FL: libc::c_long = 0x20;
    let mut flags: libc::c_long = 0;
    if unsafe { libc::ioctl(file.as_raw_fd(), FS_IOC_GETFLAGS, &mut flags) } != 0 {
        return Err(io_error(
            "unsafe_target",
            "cannot inspect hosts filesystem flags",
            std::io::Error::last_os_error(),
        ));
    }
    if flags & (FS_IMMUTABLE_FL | FS_APPEND_FL) != 0 {
        return Err(AppError::new(
            "immutable_target",
            "hosts target is immutable or append-only",
        ));
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn validate_mutable(_file: &File) -> Result<(), AppError> {
    Ok(())
}

fn create_private(path: &Path) -> Result<File, AppError> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|error| {
            io_error(
                "replace_failed",
                &format!("cannot exclusively create {}", path.display()),
                error,
            )
        })
}

fn sibling_path(parent: &Path, prefix: &str) -> PathBuf {
    parent.join(format!(
        "{prefix}-{}-{}",
        std::process::id(),
        UNIQUE.fetch_add(1, Ordering::Relaxed)
    ))
}

fn verify_unchanged(
    target: &Path,
    initial: &fs::Metadata,
    expected_digest: &str,
) -> Result<(), AppError> {
    let mut current = open_target(target)?;
    let metadata = current
        .metadata()
        .map_err(|error| io_error("unsafe_target", "cannot reinspect hosts target", error))?;
    validate_target_metadata(&metadata)?;
    if metadata.dev() != initial.dev() || metadata.ino() != initial.ino() {
        return Err(AppError::new(
            "digest_conflict",
            "hosts target identity changed before replacement",
        ));
    }
    let bytes = read_open_file(&mut current)
        .map_err(|error| io_error("hosts_read_failed", "cannot reread hosts target", error))?;
    if digest(&bytes) != expected_digest {
        return Err(AppError::new(
            "digest_conflict",
            "hosts target changed before replacement",
        ));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn copy_metadata(
    source: &File,
    destination: &File,
    _metadata: &fs::Metadata,
) -> Result<(), AppError> {
    const COPYFILE_METADATA: u32 = (1 << 0) | (1 << 1) | (1 << 2);
    unsafe extern "C" {
        fn fcopyfile(
            from: libc::c_int,
            to: libc::c_int,
            state: *mut libc::c_void,
            flags: u32,
        ) -> libc::c_int;
    }
    if unsafe {
        fcopyfile(
            source.as_raw_fd(),
            destination.as_raw_fd(),
            std::ptr::null_mut(),
            COPYFILE_METADATA,
        )
    } != 0
    {
        return Err(io_error(
            "metadata_failed",
            "cannot preserve hosts ownership, mode, ACL, and xattrs",
            std::io::Error::last_os_error(),
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn copy_metadata(
    source: &File,
    destination: &File,
    metadata: &fs::Metadata,
) -> Result<(), AppError> {
    if unsafe { libc::fchown(destination.as_raw_fd(), metadata.uid(), metadata.gid()) } != 0
        || unsafe { libc::fchmod(destination.as_raw_fd(), metadata.mode()) } != 0
    {
        return Err(io_error(
            "metadata_failed",
            "cannot preserve hosts ownership and mode",
            std::io::Error::last_os_error(),
        ));
    }
    copy_linux_xattrs(source.as_raw_fd(), destination.as_raw_fd())
}

#[cfg(target_os = "linux")]
fn copy_linux_xattrs(source: libc::c_int, destination: libc::c_int) -> Result<(), AppError> {
    use std::ffi::CString;
    let length = unsafe { libc::flistxattr(source, std::ptr::null_mut(), 0) };
    if length < 0 {
        return Err(io_error(
            "metadata_failed",
            "cannot list hosts ACL/xattrs",
            std::io::Error::last_os_error(),
        ));
    }
    let mut names = vec![0u8; length as usize];
    if length > 0 && unsafe { libc::flistxattr(source, names.as_mut_ptr().cast(), names.len()) } < 0
    {
        return Err(io_error(
            "metadata_failed",
            "cannot list hosts ACL/xattrs",
            std::io::Error::last_os_error(),
        ));
    }
    for raw_name in names
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
    {
        let name = CString::new(raw_name)
            .map_err(|_| AppError::new("metadata_failed", "invalid xattr name"))?;
        let value_length =
            unsafe { libc::fgetxattr(source, name.as_ptr(), std::ptr::null_mut(), 0) };
        if value_length < 0 {
            return Err(io_error(
                "metadata_failed",
                "cannot read hosts ACL/xattr",
                std::io::Error::last_os_error(),
            ));
        }
        let mut value = vec![0u8; value_length as usize];
        if value_length > 0
            && unsafe {
                libc::fgetxattr(
                    source,
                    name.as_ptr(),
                    value.as_mut_ptr().cast(),
                    value.len(),
                )
            } < 0
        {
            return Err(io_error(
                "metadata_failed",
                "cannot read hosts ACL/xattr",
                std::io::Error::last_os_error(),
            ));
        }
        if unsafe {
            libc::fsetxattr(
                destination,
                name.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
            )
        } != 0
        {
            return Err(io_error(
                "metadata_failed",
                "cannot preserve hosts ACL/xattr",
                std::io::Error::last_os_error(),
            ));
        }
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn copy_metadata(
    _source: &File,
    destination: &File,
    metadata: &fs::Metadata,
) -> Result<(), AppError> {
    use std::os::unix::fs::PermissionsExt;
    destination
        .set_permissions(fs::Permissions::from_mode(metadata.mode()))
        .map_err(|error| io_error("metadata_failed", "cannot preserve hosts mode", error))
}

fn sync_directory(path: &Path) -> Result<(), AppError> {
    File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| io_error("replace_failed", "cannot flush hosts directory", error))
}
