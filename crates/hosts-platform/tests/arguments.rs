use std::path::Path;
#[cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt};

use hosts_platform::{
    HelperPathPolicyFacts, StoredHelperIdentity, decode_helper_error, linux, macos,
    validate_helper_identity, validate_helper_path_policy, windows,
};

#[test]
fn macos_program_is_static_and_quotes_only_argv_values() {
    assert_eq!(
        macos::authorization_script(),
        "on run argv\n    set helperPath to item 1 of argv\n    set requestPath to item 2 of argv\n    do shell script (quoted form of helperPath & \" --privileged-session --bootstrap \" & quoted form of requestPath) with administrator privileges\nend run"
    );
    assert!(!macos::authorization_script().contains("hosts content"));
    let helper = Path::new("/Applications/Hosts O'Clock/助手");
    let request = Path::new("/tmp/Zoë O'Neil/request.json");
    let arguments = macos::osascript_arguments(helper, request);
    assert_eq!(arguments[3], helper);
    assert_eq!(arguments[4], request);
}

#[test]
fn linux_uses_a_fixed_argv_without_a_shell() {
    let helper = Path::new("/opt/Hosts Helper/助手");
    let request = Path::new("/tmp/Zoë O'Neil/request.json");
    assert_eq!(
        linux::helper_arguments(helper, request),
        [
            helper.as_os_str(),
            "--privileged-session".as_ref(),
            "--bootstrap".as_ref(),
            request.as_os_str()
        ]
    );
}

#[test]
fn windows_arguments_quote_spaces_apostrophes_and_unicode() {
    assert_eq!(
        windows::helper_parameters(Path::new(r"C:\Users\Zoë O'Neil\request.json")).unwrap(),
        r#"--privileged-session --bootstrap "C:\Users\Zoë O'Neil\request.json""#
    );
}

#[test]
fn installed_helper_policy_rejects_user_writable_paths_and_identity_changes() {
    let protected = HelperPathPolicyFacts {
        regular_file: true,
        final_symlink: false,
        privileged_owner: true,
        writable_by_unprivileged: false,
        ancestors_privileged: true,
        ancestors_writable_by_unprivileged: false,
    };
    validate_helper_path_policy(protected).unwrap();
    assert_eq!(
        validate_helper_path_policy(HelperPathPolicyFacts {
            writable_by_unprivileged: true,
            ..protected
        })
        .unwrap_err()
        .code,
        "unsafe_helper"
    );
    assert_eq!(
        validate_helper_identity(
            StoredHelperIdentity {
                first: 7,
                second: 9
            },
            StoredHelperIdentity {
                first: 7,
                second: 10
            },
        )
        .unwrap_err()
        .code,
        "helper_changed"
    );
}

#[test]
fn helper_result_codes_survive_authorization_wrappers() {
    let error = decode_helper_error(
        b"noise\n{\"code\":\"digest_conflict\",\"message\":\"hosts changed\"}\n",
        1,
    );
    assert_eq!(error.code, "digest_conflict");
    assert_eq!(error.message, "hosts changed");
    assert_eq!(
        windows::classify_wait_result(0xffff_ffff).unwrap_err().code,
        "helper_wait_failed"
    );
    assert_eq!(
        windows::classify_wait_result(258).unwrap_err().code,
        "helper_wait_uncertain"
    );
    assert_eq!(
        linux::classify_pkexec_failure(Some(126), b"").code,
        "authorization_cancelled"
    );
    assert_eq!(
        linux::classify_pkexec_failure(Some(127), b"").code,
        "authorization_failed"
    );
}

#[test]
#[cfg(unix)]
fn system_hosts_rejects_a_user_owned_build_artifact() {
    let directory = tempfile::tempdir().unwrap();
    let helper = directory.path().join("hosts-helper");
    fs::write(&helper, b"not installed").unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o755)).unwrap();

    let error = match hosts_platform::SystemHosts::new(helper) {
        Ok(_) => panic!("user-owned helper unexpectedly accepted"),
        Err(error) => error,
    };
    assert_eq!(error.code, "unsafe_helper");
}
