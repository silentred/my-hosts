use std::{ffi::c_void, io, iter, mem, os::windows::ffi::OsStrExt, path::Path, ptr};

const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_USER_CLASS: u32 = 1;
const SE_FILE_OBJECT: u32 = 1;
const OWNER_SECURITY_INFORMATION: u32 = 0x0000_0001;
const DACL_SECURITY_INFORMATION: u32 = 0x0000_0004;
const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;
const SE_DACL_PROTECTED: u16 = 0x1000;
const FILE_ALL_ACCESS: u32 = 0x001f_01ff;
const SET_ACCESS: u32 = 2;
const SUB_CONTAINERS_AND_OBJECTS_INHERIT: u32 = 0x3;
const TRUSTEE_IS_SID: u32 = 0;
const TRUSTEE_IS_USER: u32 = 1;
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
const OBJECT_INHERIT_ACE: u8 = 0x1;
const CONTAINER_INHERIT_ACE: u8 = 0x2;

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
    fn OpenProcessToken(
        process_handle: Handle,
        desired_access: u32,
        token_handle: *mut Handle,
    ) -> i32;
    fn GetTokenInformation(
        token_handle: Handle,
        token_information_class: u32,
        token_information: *mut c_void,
        token_information_length: u32,
        return_length: *mut u32,
    ) -> i32;
    fn SetEntriesInAclW(
        count: u32,
        entries: *mut ExplicitAccess,
        old_acl: *mut Acl,
        new_acl: *mut *mut Acl,
    ) -> u32;
    fn SetNamedSecurityInfoW(
        object_name: *mut u16,
        object_type: u32,
        security_information: u32,
        owner: *mut Sid,
        group: *mut Sid,
        dacl: *mut Acl,
        sacl: *mut Acl,
    ) -> u32;
    fn GetNamedSecurityInfoW(
        object_name: *mut u16,
        object_type: u32,
        security_information: u32,
        owner: *mut *mut Sid,
        group: *mut *mut Sid,
        dacl: *mut *mut Acl,
        sacl: *mut *mut Acl,
        security_descriptor: *mut *mut c_void,
    ) -> u32;
    fn GetSecurityDescriptorControl(
        security_descriptor: *mut c_void,
        control: *mut u16,
        revision: *mut u32,
    ) -> i32;
    fn GetAce(acl: *mut Acl, index: u32, ace: *mut *mut c_void) -> i32;
    fn EqualSid(first: *mut Sid, second: *mut Sid) -> i32;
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
        unsafe {
            CloseHandle(self.0);
        }
    }
}

struct LocalAllocation(*mut c_void);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}

pub(super) fn set_current_user_only(path: &Path, directory: bool) -> io::Result<()> {
    with_current_user_sid(|sid| {
        let inheritance = if directory {
            SUB_CONTAINERS_AND_OBJECTS_INHERIT
        } else {
            0
        };
        let mut entry = ExplicitAccess {
            access_permissions: FILE_ALL_ACCESS,
            access_mode: SET_ACCESS,
            inheritance,
            trustee: Trustee {
                multiple_trustee: ptr::null_mut(),
                multiple_trustee_operation: 0,
                trustee_form: TRUSTEE_IS_SID,
                trustee_type: TRUSTEE_IS_USER,
                trustee_value: sid.cast(),
            },
        };
        let mut acl = ptr::null_mut();
        let status = unsafe { SetEntriesInAclW(1, &mut entry, ptr::null_mut(), &mut acl) };
        status_result(status)?;
        let _acl = LocalAllocation(acl.cast());

        let mut path = wide_path(path)?;
        let status = unsafe {
            SetNamedSecurityInfoW(
                path.as_mut_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION
                    | DACL_SECURITY_INFORMATION
                    | PROTECTED_DACL_SECURITY_INFORMATION,
                sid,
                ptr::null_mut(),
                acl,
                ptr::null_mut(),
            )
        };
        status_result(status)?;
        validate_with_sid(&mut path, sid, directory)
    })
}

pub(super) fn validate_current_user_only(path: &Path, directory: bool) -> io::Result<()> {
    with_current_user_sid(|sid| {
        let mut path = wide_path(path)?;
        validate_with_sid(&mut path, sid, directory)
    })
}

#[cfg(test)]
pub(super) fn set_null_dacl(path: &Path) -> io::Result<()> {
    let mut path = wide_path(path)?;
    let status = unsafe {
        SetNamedSecurityInfoW(
            path.as_mut_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    status_result(status)
}

fn with_current_user_sid<T>(action: impl FnOnce(*mut Sid) -> io::Result<T>) -> io::Result<T> {
    let mut token = ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _token = OwnedHandle(token);

    let mut required = 0;
    unsafe {
        GetTokenInformation(token, TOKEN_USER_CLASS, ptr::null_mut(), 0, &mut required);
    }
    if required < mem::size_of::<TokenUser>() as u32 {
        return Err(io::Error::last_os_error());
    }

    let word_size = mem::size_of::<usize>();
    let mut storage = vec![0usize; (required as usize).div_ceil(word_size)];
    if unsafe {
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
    let user = unsafe { &*storage.as_ptr().cast::<TokenUser>() };
    if user.user.sid.is_null() {
        return Err(invalid_acl("current process token has no user SID"));
    }
    action(user.user.sid)
}

fn validate_with_sid(path: &mut [u16], sid: *mut Sid, directory: bool) -> io::Result<()> {
    let mut owner = ptr::null_mut();
    let mut dacl = ptr::null_mut();
    let mut descriptor = ptr::null_mut();
    let status = unsafe {
        GetNamedSecurityInfoW(
            path.as_mut_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            &mut dacl,
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    status_result(status)?;
    let _descriptor = LocalAllocation(descriptor);

    if owner.is_null() || unsafe { EqualSid(owner, sid) } == 0 {
        return Err(invalid_acl("store path owner is not the current user"));
    }
    if dacl.is_null() {
        return Err(invalid_acl("store path has a NULL DACL"));
    }

    let mut control = 0;
    let mut revision = 0;
    if unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if control & SE_DACL_PROTECTED == 0 {
        return Err(invalid_acl("store path DACL still inherits permissions"));
    }
    if unsafe { (*dacl).ace_count } != 1 {
        return Err(invalid_acl("store path DACL is not user-only"));
    }

    let mut ace = ptr::null_mut();
    if unsafe { GetAce(dacl, 0, &mut ace) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if ace.is_null() {
        return Err(invalid_acl("store path DACL contains an invalid ACE"));
    }
    let ace = unsafe { &*(ace.cast::<AccessAllowedAce>()) };
    let expected_flags = if directory {
        OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
    } else {
        0
    };
    if ace.header.ace_type != ACCESS_ALLOWED_ACE_TYPE
        || ace.header.ace_flags != expected_flags
        || ace.mask != FILE_ALL_ACCESS
    {
        return Err(invalid_acl("store path DACL grants unexpected access"));
    }
    let ace_sid = ptr::addr_of!(ace.sid_start).cast_mut().cast::<Sid>();
    if unsafe { EqualSid(ace_sid, sid) } == 0 {
        return Err(invalid_acl("store path DACL grants a different identity"));
    }
    Ok(())
}

fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "store path contains a NUL character",
        ));
    }
    wide.extend(iter::once(0));
    Ok(wide)
}

fn status_result(status: u32) -> io::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

fn invalid_acl(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message)
}
