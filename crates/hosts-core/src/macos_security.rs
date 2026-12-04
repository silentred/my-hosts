use std::{
    ffi::c_void,
    fs::{File, OpenOptions, Permissions},
    io,
    os::{
        fd::AsRawFd,
        raw::c_int,
        unix::fs::{OpenOptionsExt, PermissionsExt},
    },
    path::Path,
    ptr,
};

type Acl = *mut c_void;
type AclEntry = *mut c_void;
type AclFlagset = *mut c_void;
type FileSec = *mut c_void;

const ACL_TYPE_EXTENDED: c_int = 0x0000_0100;
const ACL_FIRST_ENTRY: c_int = 0;
const ACL_NEXT_ENTRY: c_int = -1;
const ACL_EXTENDED_ALLOW: c_int = 1;
const ACL_EXTENDED_DENY: c_int = 2;
const ACL_ENTRY_ONLY_INHERIT: c_int = 1 << 8;
const FILESEC_ACL: c_int = 5;
const MUTATION_PERMISSIONS: u64 = (1 << 2) // write data / add file
    | (1 << 4) // delete
    | (1 << 5) // append data / add subdirectory
    | (1 << 6) // delete child
    | (1 << 8) // write attributes
    | (1 << 10) // write extended attributes
    | (1 << 12) // write security
    | (1 << 13); // change owner
const KNOWN_PERMISSIONS: u64 = (1 << 1)
    | (1 << 2)
    | (1 << 3)
    | (1 << 4)
    | (1 << 5)
    | (1 << 6)
    | (1 << 7)
    | (1 << 8)
    | (1 << 9)
    | (1 << 10)
    | (1 << 11)
    | (1 << 12)
    | (1 << 13)
    | (1 << 20);

unsafe extern "C" {
    fn acl_free(object: *mut c_void) -> c_int;
    fn acl_get_fd_np(fd: c_int, acl_type: c_int) -> Acl;
    fn acl_get_entry(acl: Acl, entry_id: c_int, entry: *mut AclEntry) -> c_int;
    fn acl_get_tag_type(entry: AclEntry, tag: *mut c_int) -> c_int;
    fn acl_get_flagset_np(object: *mut c_void, flags: *mut AclFlagset) -> c_int;
    fn acl_get_flag_np(flags: AclFlagset, flag: c_int) -> c_int;
    fn acl_get_permset_mask_np(entry: AclEntry, mask: *mut u64) -> c_int;
    fn filesec_init() -> FileSec;
    fn filesec_free(filesec: FileSec);
    fn filesec_set_property(filesec: FileSec, property: c_int, value: *const c_void) -> c_int;
    fn fchmodx_np(fd: c_int, filesec: FileSec) -> c_int;
}

struct OwnedAcl(Acl);

impl Drop for OwnedAcl {
    fn drop(&mut self) {
        // SAFETY: the pointer was returned by an ACL allocation API and is freed once here.
        unsafe { acl_free(self.0) };
    }
}

struct OwnedFileSec(FileSec);

impl Drop for OwnedFileSec {
    fn drop(&mut self) {
        // SAFETY: the pointer was returned by filesec_init and is freed once here.
        unsafe { filesec_free(self.0) };
    }
}

pub fn open_nofollow(path: &Path, directory: bool, write: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(write);
    let mut flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    if directory {
        flags |= libc::O_DIRECTORY;
    }
    options.custom_flags(flags).open(path)
}

pub fn normalize_owner_only(file: &File, directory: bool) -> io::Result<()> {
    let mode = if directory { 0o700 } else { 0o600 };
    file.set_permissions(Permissions::from_mode(mode))?;
    let filesec = new_filesec()?;
    // sys/fcntl.h defines FILESEC_ACL with _FILESEC_REMOVE_ACL ((void *)1).
    let remove_acl = ptr::dangling::<c_void>();
    // SAFETY: filesec is live and the property/value constants are defined by the local macOS SDK.
    if unsafe { filesec_set_property(filesec.0, FILESEC_ACL, remove_acl) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fd and filesec are live; fchmodx_np applies the descriptor-bound filesec policy.
    if unsafe { fchmodx_np(file.as_raw_fd(), filesec.0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    verify_owner_only(file, directory)
}

pub fn verify_owner_only(file: &File, directory: bool) -> io::Result<()> {
    let expected = if directory { 0o700 } else { 0o600 };
    let metadata = file.metadata()?;
    if metadata.permissions().mode() & 0o7777 != expected {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "path mode is not owner-only",
        ));
    }
    let Some(acl) = get_acl(file)? else {
        return Ok(());
    };
    if first_entry(acl.0)?.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "path has an extended ACL",
        ));
    }
    Ok(())
}

pub fn verify_no_mutating_allow(file: &File) -> io::Result<()> {
    let Some(acl) = get_acl(file)? else {
        return Ok(());
    };
    let Some(mut entry) = first_entry(acl.0)? else {
        return Ok(());
    };
    loop {
        inspect_entry(entry)?;
        match next_entry(acl.0)? {
            Some(next) => entry = next,
            None => return Ok(()),
        }
    }
}

fn inspect_entry(entry: AclEntry) -> io::Result<()> {
    let mut flags = ptr::null_mut();
    // SAFETY: entry came from acl_get_entry and flags is an out pointer.
    if unsafe { acl_get_flagset_np(entry, &mut flags) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: flags came from acl_get_flagset_np.
    let only_inherit = unsafe { acl_get_flag_np(flags, ACL_ENTRY_ONLY_INHERIT) };
    if only_inherit < 0 {
        return Err(io::Error::last_os_error());
    }
    if only_inherit == 1 {
        return Ok(());
    }

    let mut tag = 0;
    // SAFETY: entry is valid and tag is an out pointer.
    if unsafe { acl_get_tag_type(entry, &mut tag) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if tag == ACL_EXTENDED_DENY {
        return Ok(());
    }
    if tag != ACL_EXTENDED_ALLOW {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported ACL entry tag",
        ));
    }

    let mut mask = 0;
    // SAFETY: entry is valid and mask is an out pointer matching acl_permset_mask_t.
    if unsafe { acl_get_permset_mask_np(entry, &mut mask) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if mask & !KNOWN_PERMISSIONS != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "extended ACL grants unknown permissions",
        ));
    }
    if mask & MUTATION_PERMISSIONS != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "extended ACL grants mutation access",
        ));
    }
    Ok(())
}

fn get_acl(file: &File) -> io::Result<Option<OwnedAcl>> {
    // SAFETY: fd is live and ACL_TYPE_EXTENDED is defined by macOS sys/acl.h.
    let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ENOENT) {
            Ok(None)
        } else {
            Err(error)
        }
    } else {
        Ok(Some(OwnedAcl(acl)))
    }
}

fn new_filesec() -> io::Result<OwnedFileSec> {
    // SAFETY: filesec_init has no preconditions.
    let filesec = unsafe { filesec_init() };
    if filesec.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(OwnedFileSec(filesec))
    }
}

fn first_entry(acl: Acl) -> io::Result<Option<AclEntry>> {
    get_entry(acl, ACL_FIRST_ENTRY)
}

fn next_entry(acl: Acl) -> io::Result<Option<AclEntry>> {
    get_entry(acl, ACL_NEXT_ENTRY)
}

fn get_entry(acl: Acl, which: c_int) -> io::Result<Option<AclEntry>> {
    let mut entry = ptr::null_mut();
    // SAFETY: acl is live and entry is an out pointer. macOS documents -1/EINVAL at exhaustion.
    match unsafe { acl_get_entry(acl, which, &mut entry) } {
        0 => Ok(Some(entry)),
        -1 if io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL) => Ok(None),
        -1 => Err(io::Error::last_os_error()),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unexpected acl_get_entry result",
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, process::Command};

    use super::*;

    fn add_acl(path: &Path, entry: &str) {
        let status = Command::new("/bin/chmod")
            .args(["+a", entry])
            .arg(path)
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn inherited_write_acl_is_removed_and_verified_through_child_descriptor() {
        let temp = tempfile::tempdir().unwrap();
        add_acl(
            temp.path(),
            "everyone allow write,file_inherit,directory_inherit",
        );
        let child = temp.path().join("private");
        fs::create_dir(&child).unwrap();
        let file = open_nofollow(&child, true, false).unwrap();
        assert!(verify_no_mutating_allow(&file).is_err());

        normalize_owner_only(&file, true).unwrap();

        verify_owner_only(&file, true).unwrap();
        verify_no_mutating_allow(&file).unwrap();
    }

    #[test]
    fn current_object_mutating_allow_is_rejected_but_deny_is_not_a_grant() {
        let temp = tempfile::NamedTempFile::new().unwrap();
        add_acl(temp.path(), "everyone allow write");
        assert!(verify_no_mutating_allow(temp.as_file()).is_err());

        normalize_owner_only(temp.as_file(), false).unwrap();
        add_acl(temp.path(), "everyone deny write");
        verify_no_mutating_allow(temp.as_file()).unwrap();
    }

    #[test]
    fn only_inherit_mutating_allow_is_not_applied_to_current_directory() {
        let temp = tempfile::tempdir().unwrap();
        add_acl(
            temp.path(),
            "everyone allow add_file,file_inherit,only_inherit",
        );

        let directory = open_nofollow(temp.path(), true, false).unwrap();
        verify_no_mutating_allow(&directory).unwrap();
    }
}
