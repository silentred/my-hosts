use std::path::Path;

use hosts_core::AppError;

pub fn helper_parameters(request: &Path) -> Result<String, AppError> {
    let request = request.to_str().ok_or_else(|| {
        AppError::new("invalid_request_path", "request path is not valid Unicode")
    })?;
    Ok(format!(
        "--privileged-session --bootstrap {}",
        quote_argument(request)
    ))
}

pub fn classify_wait_result(result: u32) -> Result<(), AppError> {
    match result {
        0 => Ok(()),
        0xffff_ffff => Err(AppError::new(
            "helper_wait_failed",
            "waiting for the elevated helper failed",
        )),
        value => Err(AppError::new(
            "helper_wait_uncertain",
            format!("unexpected elevated-helper wait result {value}"),
        )),
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn inspect_installed_helper(
    path: &Path,
) -> Result<crate::StoredHelperIdentity, AppError> {
    let (first, second) = hosts_helper::windows_security::validate_installed_helper(path)?;
    Ok(crate::StoredHelperIdentity { first, second })
}

fn quote_argument(argument: &str) -> String {
    let mut quoted = String::from("\"");
    let mut backslashes = 0;
    for character in argument.chars() {
        match character {
            '\\' => backslashes += 1,
            '"' => {
                quoted.push_str(&"\\".repeat(backslashes * 2 + 1));
                quoted.push('"');
                backslashes = 0;
            }
            _ => {
                quoted.push_str(&"\\".repeat(backslashes));
                backslashes = 0;
                quoted.push(character);
            }
        }
    }
    quoted.push_str(&"\\".repeat(backslashes * 2));
    quoted.push('"');
    quoted
}

#[cfg(target_os = "windows")]
pub(crate) fn authorize(helper: &Path, request: &Path) -> Result<(), AppError> {
    use std::{mem::size_of, os::windows::ffi::OsStrExt};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError},
        System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
        UI::{
            Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    };

    let verb = wide("runas");
    let file: Vec<u16> = helper.as_os_str().encode_wide().chain(Some(0)).collect();
    let parameters = wide(&helper_parameters(request)?);
    let mut execute: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    execute.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    execute.fMask = SEE_MASK_NOCLOSEPROCESS;
    execute.lpVerb = verb.as_ptr();
    execute.lpFile = file.as_ptr();
    execute.lpParameters = parameters.as_ptr();
    execute.nShow = SW_SHOWNORMAL;
    if unsafe { ShellExecuteExW(&mut execute) } == 0 {
        let error = unsafe { GetLastError() };
        return if error == ERROR_CANCELLED {
            Err(AppError::new(
                "authorization_cancelled",
                "Windows elevation was cancelled",
            ))
        } else {
            Err(AppError::new(
                "authorization_failed",
                format!("ShellExecuteExW failed with error {error}"),
            ))
        };
    }
    if execute.hProcess.is_null() {
        return Err(AppError::new(
            "authorization_failed",
            "Windows elevation returned no process handle",
        ));
    }
    let wait_result = unsafe { WaitForSingleObject(execute.hProcess, INFINITE) };
    if let Err(error) = classify_wait_result(wait_result) {
        unsafe { CloseHandle(execute.hProcess) };
        return Err(error);
    }
    let mut exit_code = 1u32;
    let got_exit = unsafe { GetExitCodeProcess(execute.hProcess, &mut exit_code) };
    unsafe { CloseHandle(execute.hProcess) };
    if got_exit == 0 {
        return Err(AppError::new(
            "helper_failed",
            "cannot retrieve elevated helper exit status",
        ));
    }
    if exit_code != 0 {
        return Err(hosts_helper::protocol::helper_error_from_exit_code(
            exit_code,
        ));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
