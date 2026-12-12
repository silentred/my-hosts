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

use crate::protocol::{
    WindowsAceFacts, WindowsAceKind, WindowsAcePrincipal, WindowsRequestPolicyFacts,
    classify_windows_aces, validate_windows_request_parent, validate_windows_request_policy,
};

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
const SET_ACCESS: u32 = 2;
const SUB_CONTAINERS_AND_OBJECTS_INHERIT: u32 = 0x3;
const TRUSTEE_IS_SID: u32 = 0;
const TRUSTEE_IS_USER: u32 = 1;
const TRUSTEE_IS_GROUP: u32 = 2;
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
const ACCESS_DENIED_ACE_TYPE: u8 = 1;
#[cfg(test)]
const ACCESS_ALLOWED_OBJECT_ACE_TYPE: u8 = 5;
const ACCESS_DENIED_OBJECT_ACE_TYPE: u8 = 6;
#[cfg(test)]
const ACCESS_ALLOWED_CALLBACK_ACE_TYPE: u8 = 9;
const ACCESS_DENIED_CALLBACK_ACE_TYPE: u8 = 10;
#[cfg(test)]
const ACCESS_ALLOWED_CALLBACK_OBJECT_ACE_TYPE: u8 = 11;
const ACCESS_DENIED_CALLBACK_OBJECT_ACE_TYPE: u8 = 12;
const INHERIT_ONLY_ACE: u8 = 0x08;
const WIN_LOCAL_SYSTEM_SID: u32 = 22;
const WIN_BUILTIN_ADMINISTRATORS_SID: u32 = 26;
#[cfg(test)]
const WIN_AUTHENTICATED_USER_SID: u32 = 17;
#[cfg(test)]
const WIN_BUILTIN_USERS_SID: u32 = 27;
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
    ace_flags: u8,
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
    fn LookupAccountNameW(
        system_name: *const u16,
        account_name: *const u16,
        sid: *mut Sid,
        sid_size: *mut u32,
        domain_name: *mut u16,
        domain_size: *mut u32,
        sid_use: *mut u32,
    ) -> i32;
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

struct ResolvedSid(Vec<usize>);

impl ResolvedSid {
    fn as_mut_ptr(&mut self) -> *mut Sid {
        self.0.as_mut_ptr().cast()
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
    let parent_metadata = parent_file.metadata().map_err(|error| {
        AppError::new(
            "unsafe_request",
            format!("cannot inspect opened request directory: {error}"),
        )
    })?;
    validate_windows_request_parent(
        parent_metadata.is_dir(),
        parent_metadata.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0,
    )?;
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
        .map_err(|error| installed_helper_open_error(path, &error))?;
    let metadata = file.metadata().map_err(|error| {
        AppError::new(
            "unsafe_helper",
            format!("cannot inspect installed helper: {error}"),
        )
    })?;
    let file_descriptor =
        descriptor(&file).map_err(|error| AppError::new("unsafe_helper", error.message))?;
    if !metadata.is_file()
        || metadata.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        || !file_descriptor.privileged_owner
        || file_descriptor.unprivileged_can_write
        || !file_descriptor.protected
    {
        return Err(AppError::new(
            "unsafe_helper",
            "installed helper must be Administrators, SYSTEM, or OS-resolved TrustedInstaller-owned with a protected non-user-writable DACL",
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
        let volume_root = directory.parent().is_none();
        if !ancestor_metadata.is_dir()
            || ancestor_metadata.file_attributes()
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                != 0
            || !ancestor_descriptor.privileged_owner
            || if volume_root {
                ancestor_descriptor.unprivileged_can_replace_child
            } else {
                ancestor_descriptor.unprivileged_can_write
            }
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

fn installed_helper_open_error(path: &Path, error: &io::Error) -> AppError {
    if error.kind() == io::ErrorKind::NotFound {
        AppError::new(
            "helper_not_installed",
            format!(
                "the protected application is not installed at {}; install My Hosts in Program Files before enabling a record set",
                path.display()
            ),
        )
    } else {
        AppError::new(
            "unsafe_helper",
            format!("cannot safely open installed helper: {error}"),
        )
    }
}

struct DescriptorFacts {
    _allocation: LocalAllocation,
    owner: *mut Sid,
    privileged_owner: bool,
    owner_can_write: bool,
    administrators_can_read: bool,
    non_owner_can_write: bool,
    unprivileged_can_write: bool,
    unprivileged_can_replace_child: bool,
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
    let mut system = well_known_sid(WIN_LOCAL_SYSTEM_SID)
        .map_err(|error| AppError::new("unsafe_request", error.to_string()))?;
    let mut trusted_installer = trusted_installer_sid()
        .map_err(|error| AppError::new("unsafe_request", error.to_string()))?;
    let mut ace_facts = Vec::with_capacity(unsafe { (*dacl).ace_count } as usize);
    for index in 0..unsafe { (*dacl).ace_count } {
        let mut ace = ptr::null_mut();
        if unsafe { GetAce(dacl, index as u32, &mut ace) } == 0 || ace.is_null() {
            return Err(AppError::new(
                "unsafe_request",
                "request DACL contains an invalid ACE",
            ));
        }
        ace_facts.push(ace_facts_from_raw(
            ace,
            owner,
            administrators.as_mut_ptr().cast(),
            system.as_mut_ptr().cast(),
            trusted_installer.as_mut_ptr(),
        ));
    }
    let classification = classify_windows_aces(&ace_facts)?;
    let privileged_owner = unsafe {
        EqualSid(owner, administrators.as_mut_ptr().cast()) != 0
            || EqualSid(owner, system.as_mut_ptr().cast()) != 0
            || EqualSid(owner, trusted_installer.as_mut_ptr()) != 0
    };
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
        privileged_owner,
        owner_can_write: classification.owner_can_write,
        administrators_can_read: classification.administrators_can_read,
        non_owner_can_write: classification.non_owner_can_write,
        unprivileged_can_write: classification.unprivileged_can_write,
        unprivileged_can_replace_child: classification.unprivileged_can_replace_child,
        protected: control & SE_DACL_PROTECTED != 0,
    })
}

fn ace_facts_from_raw(
    ace: *mut c_void,
    owner: *mut Sid,
    administrators: *mut Sid,
    system: *mut Sid,
    trusted_installer: *mut Sid,
) -> WindowsAceFacts {
    let header = unsafe { &*ace.cast::<AceHeader>() };
    let inherit_only = header.ace_flags & INHERIT_ONLY_ACE != 0;
    let kind = match header.ace_type {
        ACCESS_ALLOWED_ACE_TYPE => WindowsAceKind::AccessAllowed,
        ACCESS_DENIED_ACE_TYPE
        | ACCESS_DENIED_OBJECT_ACE_TYPE
        | ACCESS_DENIED_CALLBACK_ACE_TYPE
        | ACCESS_DENIED_CALLBACK_OBJECT_ACE_TYPE => WindowsAceKind::AccessDenied,
        _ => WindowsAceKind::UnsupportedAccessGranting,
    };
    if kind != WindowsAceKind::AccessAllowed {
        return WindowsAceFacts {
            principal: WindowsAcePrincipal::Other,
            access_mask: 0,
            kind,
            inherit_only,
        };
    }

    let ace = unsafe { &*ace.cast::<AccessAllowedAce>() };
    let sid = ptr::addr_of!(ace.sid_start).cast_mut().cast::<Sid>();
    let principal = if unsafe { EqualSid(sid, owner) } != 0 {
        WindowsAcePrincipal::Owner
    } else if unsafe { EqualSid(sid, administrators) } != 0 {
        WindowsAcePrincipal::Administrators
    } else if unsafe { EqualSid(sid, system) } != 0 {
        WindowsAcePrincipal::System
    } else if unsafe { EqualSid(sid, trusted_installer) } != 0 {
        WindowsAcePrincipal::TrustedInstaller
    } else {
        WindowsAcePrincipal::Other
    };
    WindowsAceFacts {
        principal,
        access_mask: ace.mask,
        kind,
        inherit_only,
    }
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

fn trusted_installer_sid() -> io::Result<ResolvedSid> {
    let account: Vec<u16> = "NT SERVICE\\TrustedInstaller"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut sid_size = 0;
    let mut domain_size = 0;
    let mut sid_use = 0;
    unsafe {
        LookupAccountNameW(
            ptr::null(),
            account.as_ptr(),
            ptr::null_mut(),
            &mut sid_size,
            ptr::null_mut(),
            &mut domain_size,
            &mut sid_use,
        )
    };
    if sid_size == 0 {
        Err(io::Error::last_os_error())
    } else {
        let word_size = mem::size_of::<usize>();
        let mut sid = vec![0usize; (sid_size as usize).div_ceil(word_size)];
        let mut domain = vec![0u16; domain_size.max(1) as usize];
        if unsafe {
            LookupAccountNameW(
                ptr::null(),
                account.as_ptr(),
                sid.as_mut_ptr().cast(),
                &mut sid_size,
                domain.as_mut_ptr(),
                &mut domain_size,
                &mut sid_use,
            )
        } == 0
        {
            Err(io::Error::last_os_error())
        } else {
            Ok(ResolvedSid(sid))
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    const GENERIC_ALL: u32 = 0x1000_0000;

    #[test]
    fn real_dacl_classifies_users_and_authenticated_users_generic_all_as_writable() {
        for sid_kind in [WIN_BUILTIN_USERS_SID, WIN_AUTHENTICATED_USER_SID] {
            let file = tempfile::NamedTempFile::new().unwrap();
            let mut sid = well_known_sid(sid_kind).unwrap();
            set_test_acl(file.path(), sid.as_mut_ptr().cast(), GENERIC_ALL).unwrap();

            let facts = descriptor(file.as_file()).unwrap();
            assert!(facts.unprivileged_can_write);
            assert!(!facts.privileged_owner);
        }
    }

    #[test]
    fn missing_installed_executable_has_an_actionable_error() {
        let path = Path::new(r"C:\Program Files\My Hosts\my-hosts.exe");
        let error = installed_helper_open_error(path, &io::Error::from(io::ErrorKind::NotFound));

        assert_eq!(error.code, "helper_not_installed");
        assert!(error.message.contains(path.to_str().unwrap()));
        assert!(error.message.contains("Program Files"));
    }

    #[test]
    fn real_dacl_recognizes_only_the_exact_trusted_installer_sid_as_privileged() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut trusted_installer = trusted_installer_sid().unwrap();
        set_test_acl(file.path(), trusted_installer.as_mut_ptr(), GENERIC_ALL).unwrap();

        let facts = descriptor(file.as_file()).unwrap();
        assert!(!facts.unprivileged_can_write);
        assert!(facts.non_owner_can_write);
    }

    #[test]
    fn opened_request_parent_must_actually_be_a_directory() {
        let request = tempfile::NamedTempFile::new().unwrap();
        let fake_parent = tempfile::NamedTempFile::new().unwrap();

        assert_eq!(
            validate_request_file(request.as_file(), fake_parent.path())
                .unwrap_err()
                .code,
            "unsafe_request"
        );
    }

    #[test]
    fn real_dacl_ignores_inherit_only_write_access_for_the_current_directory() {
        let directory = tempfile::tempdir().unwrap();
        let mut users = well_known_sid(WIN_BUILTIN_USERS_SID).unwrap();
        set_test_acl_with_inheritance(
            directory.path(),
            users.as_mut_ptr().cast(),
            GENERIC_ALL,
            SUB_CONTAINERS_AND_OBJECTS_INHERIT | INHERIT_ONLY_ACE as u32,
        )
        .unwrap();
        let directory_file = OpenOptions::new()
            .read(true)
            .access_mode(FILE_READ_ATTRIBUTES | READ_CONTROL)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(directory.path())
            .unwrap();

        let facts = descriptor(&directory_file).unwrap();
        assert!(!facts.unprivileged_can_write);
    }

    #[test]
    fn raw_callback_and_object_access_grants_fail_closed() {
        for ace_type in [
            ACCESS_ALLOWED_OBJECT_ACE_TYPE,
            ACCESS_ALLOWED_CALLBACK_ACE_TYPE,
            ACCESS_ALLOWED_CALLBACK_OBJECT_ACE_TYPE,
        ] {
            let mut header = AceHeader {
                ace_type,
                ace_flags: 0,
                _ace_size: mem::size_of::<AceHeader>() as u16,
            };
            let facts = ace_facts_from_raw(
                ptr::addr_of_mut!(header).cast(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            );

            assert_eq!(
                classify_windows_aces(&[facts]).unwrap_err().code,
                "unsafe_request"
            );
        }
    }

    fn set_test_acl(path: &Path, principal: *mut Sid, mask: u32) -> io::Result<()> {
        set_test_acl_with_inheritance(path, principal, mask, 0)
    }

    fn set_test_acl_with_inheritance(
        path: &Path,
        principal: *mut Sid,
        mask: u32,
        inheritance: u32,
    ) -> io::Result<()> {
        with_current_user_sid(|owner| {
            let mut entries = [
                explicit_access(owner, FILE_ALL_ACCESS, 0, TRUSTEE_IS_USER),
                explicit_access(principal, mask, inheritance, TRUSTEE_IS_GROUP),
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
    }
}
