use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    io, mem,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
    ptr,
};

use hosts_core::AppError;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

use crate::protocol::{WindowsRequestPolicyFacts, validate_windows_request_policy};

const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_USER_CLASS: u32 = 1;
const SE_FILE_OBJECT: u32 = 1;
const OWNER_SECURITY_INFORMATION: u32 = 0x0000_0001;
const DACL_SECURITY_INFORMATION: u32 = 0x0000_0004;
const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;
const SE_DACL_PROTECTED: u16 = 0x1000;
const FILE_ALL_ACCESS: u32 = 0x001f_01ff;
const FILE_GENERIC_READ: u32 = 0x0012_0089;
const FILE_GENERIC_EXECUTE: u32 = 0x0012_00a0;
const READ_CONTROL: u32 = 0x0002_0000;
const FILE_WRITE_MASK: u32 =
    0x4000_0000 | 0x0000_0002 | 0x0000_0004 | 0x0000_0040 | 0x0001_0000 | 0x0004_0000 | 0x0008_0000;
const SET_ACCESS: u32 = 2;
const SUB_CONTAINERS_AND_OBJECTS_INHERIT: u32 = 0x3;
const TRUSTEE_IS_SID: u32 = 0;
const TRUSTEE_IS_USER: u32 = 1;
const TRUSTEE_IS_GROUP: u32 = 2;
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
const WIN_LOCAL_SYSTEM_SID: u32 = 22;
const WIN_BUILTIN_ADMINISTRATORS_SID: u32 = 26;
const SECURITY_MAX_SID_SIZE: usize = 68;

type Handle = *mut c_void;
type Sid = c_void;

#[repr(C)]
struct SidAndAttributes {
    sid: *mut Sid,
    _attributes: u32,
}

#[repr(C)]
struct TokenUser {
    user: SidAndAttributes,
}

#[repr(C)]
struct Trustee {
    multiple_trustee: *mut Trustee,
    multiple_trustee_operation: u32,
    trustee_form: u32,
    trustee_type: u32,
    trustee_value: *mut c_void,
}

#[repr(C)]
struct ExplicitAccess {
    access_permissions: u32,
    access_mode: u32,
    inheritance: u32,
    trustee: Trustee,
}

#[repr(C)]
struct Acl {
    _acl_revision: u8,
    _sbz1: u8,
    _acl_size: u16,
    ace_count: u16,
    _sbz2: u16,
}

#[repr(C)]
struct AceHeader {
    ace_type: u8,
    _ace_flags: u8,
    _ace_size: u16,
}

#[repr(C)]
struct AccessAllowedAce {
    header: AceHeader,
    mask: u32,
    sid_start: u32,
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
    fn GetTokenInformation(
        token: Handle,
        class: u32,
        information: *mut c_void,
        length: u32,
        required: *mut u32,
    ) -> i32;
    fn SetEntriesInAclW(
        count: u32,
        entries: *mut ExplicitAccess,
        old_acl: *mut Acl,
        new_acl: *mut *mut Acl,
    ) -> u32;
    fn SetNamedSecurityInfoW(
        name: *mut u16,
        object_type: u32,
        information: u32,
        owner: *mut Sid,
        group: *mut Sid,
        dacl: *mut Acl,
        sacl: *mut Acl,
    ) -> u32;
    fn GetSecurityInfo(
        handle: Handle,
        object_type: u32,
        information: u32,
        owner: *mut *mut Sid,
        group: *mut *mut Sid,
        dacl: *mut *mut Acl,
        sacl: *mut *mut Acl,
        descriptor: *mut *mut c_void,
    ) -> u32;
    fn GetSecurityDescriptorControl(
        descriptor: *mut c_void,
        control: *mut u16,
        revision: *mut u32,
    ) -> i32;
    fn GetAce(acl: *mut Acl, index: u32, ace: *mut *mut c_void) -> i32;
    fn EqualSid(first: *mut Sid, second: *mut Sid) -> i32;
    fn CreateWellKnownSid(kind: u32, domain: *mut Sid, sid: *mut Sid, size: *mut u32) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
    fn LocalFree(memory: *mut c_void) -> *mut c_void;
}

struct OwnedHandle(Handle);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

struct LocalAllocation(*mut c_void);
impl Drop for LocalAllocation {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { LocalFree(self.0) };
        }
    }
}

pub fn secure_request_path(path: &Path, directory: bool) -> Result<(), AppError> {
    with_current_user_sid(|owner| {
        let mut administrators = well_known_sid(WIN_BUILTIN_ADMINISTRATORS_SID)?;
        let inheritance = if directory {
            SUB_CONTAINERS_AND_OBJECTS_INHERIT
        } else {
            0
        };
        let mut entries = [
            explicit_access(owner, FILE_ALL_ACCESS, inheritance, TRUSTEE_IS_USER),
            explicit_access(
                administrators.as_mut_ptr().cast(),
                FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
                inheritance,
                TRUSTEE_IS_GROUP,
            ),
        ];
        let mut acl = ptr::null_mut();
        status_result(unsafe {
            SetEntriesInAclW(2, entries.as_mut_ptr(), ptr::null_mut(), &mut acl)
        })?;
        let _acl = LocalAllocation(acl.cast());
        let mut path = wide_path(path)?;
        status_result(unsafe {
            SetNamedSecurityInfoW(
                path.as_mut_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION
                    | DACL_SECURITY_INFORMATION
                    | PROTECTED_DACL_SECURITY_INFORMATION,
                owner,
                ptr::null_mut(),
                acl,
                ptr::null_mut(),
            )
        })
    })
    .map_err(|error| {
        AppError::new(
            "request_create_failed",
            format!("cannot secure Windows request path: {error}"),
        )
    })
}

pub fn secure_privileged_path(path: &Path) -> Result<(), AppError> {
    with_current_user_sid(|owner| {
        let mut administrators = well_known_sid(WIN_BUILTIN_ADMINISTRATORS_SID)?;
        let mut system = well_known_sid(WIN_LOCAL_SYSTEM_SID)?;
        let mut entries = [
            explicit_access(
                administrators.as_mut_ptr().cast(),
                FILE_ALL_ACCESS,
                0,
                TRUSTEE_IS_GROUP,
            ),
            explicit_access(
                system.as_mut_ptr().cast(),
                FILE_ALL_ACCESS,
                0,
                TRUSTEE_IS_USER,
            ),
        ];
        let mut acl = ptr::null_mut();
        status_result(unsafe {
            SetEntriesInAclW(2, entries.as_mut_ptr(), ptr::null_mut(), &mut acl)
        })?;
        let _acl = LocalAllocation(acl.cast());
        let mut path = wide_path(path)?;
        status_result(unsafe {
            SetNamedSecurityInfoW(
                path.as_mut_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION
                    | DACL_SECURITY_INFORMATION
                    | PROTECTED_DACL_SECURITY_INFORMATION,
                owner,
                ptr::null_mut(),
                acl,
                ptr::null_mut(),
            )
        })
    })
    .map_err(|error| {
        AppError::new(
            "replace_failed",
            format!("cannot secure privileged helper state: {error}"),
        )
    })
}

pub fn validate_privileged_file(file: &File) -> Result<(), AppError> {
    let facts = descriptor(file).map_err(|error| AppError::new("unsafe_lock", error.message))?;
    if facts.protected && !facts.unprivileged_can_write {
        Ok(())
    } else {
        Err(AppError::new(
            "unsafe_lock",
            "privileged helper state is not protected from unprivileged writes",
        ))
    }
}

pub fn validate_request_file(file: &File, parent: &Path) -> Result<(), AppError> {
    let parent_file = OpenOptions::new()
        .read(true)
        .access_mode(FILE_READ_ATTRIBUTES | READ_CONTROL)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(parent)
        .map_err(|error| {
            AppError::new(
                "unsafe_request",
                format!("cannot safely open request directory: {error}"),
            )
        })?;
    let file_descriptor = descriptor(file)?;
    let parent_descriptor = descriptor(&parent_file)?;
    if unsafe { EqualSid(file_descriptor.owner, parent_descriptor.owner) } == 0 {
        return Err(AppError::new(
            "unsafe_request",
            "request owner does not match request-directory owner",
        ));
    }
    let information = handle_file_information(file).map_err(|error| {
        AppError::new(
            "unsafe_request",
            format!("cannot inspect request handle identity: {error}"),
        )
    })?;
    validate_windows_request_policy(WindowsRequestPolicyFacts {
        file_owner_matches_directory_owner: true,
        owner_can_write: file_descriptor.owner_can_write && parent_descriptor.owner_can_write,
        administrators_can_read: file_descriptor.administrators_can_read
            && parent_descriptor.administrators_can_read,
        non_owner_can_write: file_descriptor.non_owner_can_write
            || parent_descriptor.non_owner_can_write,
        dacl_is_protected: file_descriptor.protected
            && parent_descriptor.protected
            && information.nNumberOfLinks == 1,
    })
}

pub fn validate_installed_helper(path: &Path) -> Result<(u64, u64), AppError> {
    let file = OpenOptions::new()
        .read(true)
        .access_mode(FILE_READ_ATTRIBUTES | READ_CONTROL)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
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
    let descriptor =
        descriptor(&file).map_err(|error| AppError::new("unsafe_helper", error.message))?;
    let mut administrators = well_known_sid(WIN_BUILTIN_ADMINISTRATORS_SID)
        .map_err(|error| AppError::new("unsafe_helper", error.to_string()))?;
    let mut system = well_known_sid(WIN_LOCAL_SYSTEM_SID)
        .map_err(|error| AppError::new("unsafe_helper", error.to_string()))?;
    let privileged_owner = unsafe {
        EqualSid(descriptor.owner, administrators.as_mut_ptr().cast()) != 0
            || EqualSid(descriptor.owner, system.as_mut_ptr().cast()) != 0
    };
    if !metadata.is_file()
        || metadata.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        || !privileged_owner
        || descriptor.unprivileged_can_write
        || !descriptor.protected
    {
        return Err(AppError::new(
            "unsafe_helper",
            "installed helper must be Administrators/System-owned with a protected non-user-writable DACL",
        ));
    }
    let mut ancestor = path.parent();
    while let Some(directory) = ancestor {
        let directory_file = OpenOptions::new()
            .read(true)
            .access_mode(FILE_READ_ATTRIBUTES | READ_CONTROL)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(directory)
            .map_err(|error| {
                AppError::new(
                    "unsafe_helper",
                    format!(
                        "cannot inspect helper ancestor {}: {error}",
                        directory.display()
                    ),
                )
            })?;
        let ancestor_metadata = directory_file.metadata().map_err(|error| {
            AppError::new(
                "unsafe_helper",
                format!(
                    "cannot inspect helper ancestor {}: {error}",
                    directory.display()
                ),
            )
        })?;
        let ancestor_descriptor = descriptor(&directory_file)
            .map_err(|error| AppError::new("unsafe_helper", error.message))?;
        if !ancestor_metadata.is_dir()
            || ancestor_metadata.file_attributes()
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                != 0
            || ancestor_descriptor.unprivileged_can_write
        {
            return Err(AppError::new(
                "unsafe_helper",
                format!(
                    "helper ancestor {} is user-writable or a reparse point",
                    directory.display()
                ),
            ));
        }
        ancestor = directory.parent();
    }
    let information = handle_file_information(&file).map_err(|error| {
        AppError::new(
            "unsafe_helper",
            format!("cannot inspect helper identity: {error}"),
        )
    })?;
    if information.nNumberOfLinks != 1 {
        return Err(AppError::new(
            "unsafe_helper",
            "installed helper must not be hardlinked",
        ));
    }
    Ok((
        information.dwVolumeSerialNumber as u64,
        ((information.nFileIndexHigh as u64) << 32) | information.nFileIndexLow as u64,
    ))
}

struct DescriptorFacts {
    _allocation: LocalAllocation,
    owner: *mut Sid,
    owner_can_write: bool,
    administrators_can_read: bool,
    non_owner_can_write: bool,
    unprivileged_can_write: bool,
    protected: bool,
}

fn descriptor(file: &File) -> Result<DescriptorFacts, AppError> {
    let mut owner = ptr::null_mut();
    let mut dacl = ptr::null_mut();
    let mut descriptor = ptr::null_mut();
    status_result(unsafe {
        GetSecurityInfo(
            file.as_raw_handle().cast(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            &mut dacl,
            ptr::null_mut(),
            &mut descriptor,
        )
    })
    .map_err(|error| {
        AppError::new(
            "unsafe_request",
            format!("cannot inspect request ACL: {error}"),
        )
    })?;
    let allocation = LocalAllocation(descriptor);
    if owner.is_null() || dacl.is_null() {
        return Err(AppError::new(
            "unsafe_request",
            "request owner or DACL is missing",
        ));
    }
    let mut administrators = well_known_sid(WIN_BUILTIN_ADMINISTRATORS_SID)
        .map_err(|error| AppError::new("unsafe_request", error.to_string()))?;
    let mut owner_can_write = false;
    let mut administrators_can_read = false;
    let mut non_owner_can_write = false;
    let mut unprivileged_can_write = false;
    let mut system = well_known_sid(WIN_LOCAL_SYSTEM_SID)
        .map_err(|error| AppError::new("unsafe_request", error.to_string()))?;
    for index in 0..unsafe { (*dacl).ace_count } {
        let mut ace = ptr::null_mut();
        if unsafe { GetAce(dacl, index as u32, &mut ace) } == 0 || ace.is_null() {
            return Err(AppError::new(
                "unsafe_request",
                "request DACL contains an invalid ACE",
            ));
        }
        let ace = unsafe { &*ace.cast::<AccessAllowedAce>() };
        if ace.header.ace_type != ACCESS_ALLOWED_ACE_TYPE {
            continue;
        }
        let sid = ptr::addr_of!(ace.sid_start).cast_mut().cast::<Sid>();
        if unsafe { EqualSid(sid, owner) } != 0 {
            owner_can_write |= ace.mask & FILE_WRITE_MASK != 0;
        } else if unsafe { EqualSid(sid, administrators.as_mut_ptr().cast()) } != 0 {
            administrators_can_read |= ace.mask & FILE_GENERIC_READ == FILE_GENERIC_READ;
            non_owner_can_write |= ace.mask & FILE_WRITE_MASK != 0;
        } else if unsafe { EqualSid(sid, system.as_mut_ptr().cast()) } != 0 {
            non_owner_can_write |= ace.mask & FILE_WRITE_MASK != 0;
        } else {
            non_owner_can_write |= ace.mask & FILE_WRITE_MASK != 0;
            unprivileged_can_write |= ace.mask & FILE_WRITE_MASK != 0;
        }
    }
    let mut control = 0;
    let mut revision = 0;
    if unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) } == 0 {
        return Err(AppError::new(
            "unsafe_request",
            format!(
                "cannot inspect request DACL control: {}",
                io::Error::last_os_error()
            ),
        ));
    }
    Ok(DescriptorFacts {
        _allocation: allocation,
        owner,
        owner_can_write,
        administrators_can_read,
        non_owner_can_write,
        unprivileged_can_write,
        protected: control & SE_DACL_PROTECTED != 0,
    })
}

fn explicit_access(
    sid: *mut Sid,
    permissions: u32,
    inheritance: u32,
    trustee_type: u32,
) -> ExplicitAccess {
    ExplicitAccess {
        access_permissions: permissions,
        access_mode: SET_ACCESS,
        inheritance,
        trustee: Trustee {
            multiple_trustee: ptr::null_mut(),
            multiple_trustee_operation: 0,
            trustee_form: TRUSTEE_IS_SID,
            trustee_type,
            trustee_value: sid.cast(),
        },
    }
}

fn handle_file_information(
    file: &File,
) -> io::Result<windows_sys::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION> {
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };

    let mut information = unsafe { mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle().cast(), &mut information) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(information)
    }
}

fn with_current_user_sid<T>(action: impl FnOnce(*mut Sid) -> io::Result<T>) -> io::Result<T> {
    let mut token = ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _token = OwnedHandle(token);
    let mut required = 0;
    unsafe { GetTokenInformation(token, TOKEN_USER_CLASS, ptr::null_mut(), 0, &mut required) };
    let word_size = mem::size_of::<usize>();
    let mut storage = vec![0usize; (required as usize).div_ceil(word_size)];
    if required < mem::size_of::<TokenUser>() as u32
        || unsafe {
            GetTokenInformation(
                token,
                TOKEN_USER_CLASS,
                storage.as_mut_ptr().cast(),
                required,
                &mut required,
            )
        } == 0
    {
        return Err(io::Error::last_os_error());
    }
    action(unsafe { (*storage.as_ptr().cast::<TokenUser>()).user.sid })
}

fn well_known_sid(kind: u32) -> io::Result<Vec<u8>> {
    let mut sid = vec![0u8; SECURITY_MAX_SID_SIZE];
    let mut size = sid.len() as u32;
    if unsafe { CreateWellKnownSid(kind, ptr::null_mut(), sid.as_mut_ptr().cast(), &mut size) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    sid.truncate(size as usize);
    Ok(sid)
}

fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains NUL",
        ));
    }
    wide.push(0);
    Ok(wide)
}

fn status_result(status: u32) -> io::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}
