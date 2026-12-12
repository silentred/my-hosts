#![cfg(unix)]

#[cfg(target_os = "macos")]
use std::process::Command;
use std::{fs, os::unix::fs::PermissionsExt};

use hosts_core::digest;
use hosts_helper::protocol::{
    MAX_REQUEST_BYTES, Request, WindowsAceFacts, WindowsAceKind, WindowsAcePrincipal,
    WindowsRequestPolicyFacts, classify_windows_aces, helper_error_from_exit_code,
    helper_exit_code, read_request, validate_windows_request_parent,
    validate_windows_request_policy,
};
use tempfile::tempdir;

fn private_dir() -> tempfile::TempDir {
    let dir = tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

#[test]
fn accepts_a_valid_absolute_private_request() {
    let dir = private_dir();
    let path = dir.path().join("request.json");
    let content = "127.0.0.1 localhost\n";
    let request = Request {
        version: 1,
        expected_digest: digest(b"before\n"),
        target_digest: digest(content.as_bytes()),
        content: content.to_owned(),
    };
    fs::write(&path, serde_json::to_vec(&request).unwrap()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

    assert_eq!(read_request(&path).unwrap(), request);
}

#[cfg(target_os = "macos")]
#[test]
fn rejects_extended_acl_grants_on_request_file_and_parent() {
    fn add_acl(path: &std::path::Path, entry: &str) {
        let status = Command::new("/bin/chmod")
            .args(["+a", entry])
            .arg(path)
            .status()
            .unwrap();
        assert!(status.success());
    }

    for grant_parent in [false, true] {
        let dir = private_dir();
        let path = dir.path().join("request.json");
        let content = "127.0.0.1 localhost\n";
        let request = Request {
            version: 1,
            expected_digest: digest(b"before\n"),
            target_digest: digest(content.as_bytes()),
            content: content.into(),
        };
        fs::write(&path, serde_json::to_vec(&request).unwrap()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        if grant_parent {
            add_acl(dir.path(), "everyone allow add_file");
        } else {
            add_acl(&path, "everyone allow write");
        }

        assert_eq!(read_request(&path).unwrap_err().code, "unsafe_request");
    }
}

#[test]
fn rejects_unknown_fields_and_versions() {
    let dir = private_dir();
    let path = dir.path().join("request.json");
    fs::write(
        &path,
        br#"{"version":2,"expectedDigest":"00","targetDigest":"00","content":"","target":"/tmp/hosts"}"#,
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

    assert_eq!(read_request(&path).unwrap_err().code, "invalid_request");
}

#[test]
fn rejects_oversized_requests_before_json_parsing() {
    let dir = private_dir();
    let path = dir.path().join("request.json");
    fs::write(&path, vec![b' '; MAX_REQUEST_BYTES + 1]).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

    assert_eq!(read_request(&path).unwrap_err().code, "request_too_large");
}

#[test]
fn rejects_relative_and_symlink_request_paths() {
    let relative = read_request(std::path::Path::new("request.json")).unwrap_err();
    assert_eq!(relative.code, "invalid_request_path");

    let dir = private_dir();
    let real = dir.path().join("real.json");
    let link = dir.path().join("link.json");
    fs::write(&real, b"{}").unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_eq!(read_request(&link).unwrap_err().code, "unsafe_request");
}

#[test]
fn rejects_digest_mismatch_and_invalid_hosts_content() {
    let dir = private_dir();
    let invalid_content = "not-an-ip host\n";
    let invalid_hosts = serde_json::to_vec(&Request {
        version: 1,
        expected_digest: "a".repeat(64),
        target_digest: digest(invalid_content.as_bytes()),
        content: invalid_content.to_owned(),
    })
    .unwrap();
    for (name, body, expected_code) in [
        (
            "digest.json",
            br#"{"version":1,"expectedDigest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","targetDigest":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","content":"127.0.0.1 localhost\n"}"#.to_vec(),
            "digest_mismatch",
        ),
        ("hosts.json", invalid_hosts, "invalid_hosts"),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let error = read_request(&path).unwrap_err();
        assert_eq!(error.code, expected_code);
    }
}

#[test]
fn windows_request_policy_allows_owner_writes_and_alternate_admin_reads() {
    let accepted = WindowsRequestPolicyFacts {
        file_owner_matches_directory_owner: true,
        owner_can_write: true,
        administrators_can_read: true,
        non_owner_can_write: false,
        dacl_is_protected: true,
    };
    validate_windows_request_policy(accepted).unwrap();

    for rejected in [
        WindowsRequestPolicyFacts {
            administrators_can_read: false,
            ..accepted
        },
        WindowsRequestPolicyFacts {
            non_owner_can_write: true,
            ..accepted
        },
        WindowsRequestPolicyFacts {
            file_owner_matches_directory_owner: false,
            ..accepted
        },
    ] {
        assert_eq!(
            validate_windows_request_policy(rejected).unwrap_err().code,
            "unsafe_request"
        );
    }
}

#[test]
fn helper_exit_codes_round_trip_stable_errors_for_windows() {
    for code in [
        "digest_conflict",
        "recovery_required",
        "unsafe_target",
        "replace_uncertain",
    ] {
        assert_eq!(
            helper_error_from_exit_code(helper_exit_code(code) as u32).code,
            code
        );
    }
}

#[test]
fn session_startup_exit_codes_round_trip_stable_errors_for_windows() {
    for code in [
        "invalid_bootstrap",
        "not_elevated",
        "invalid_installation",
        "unsafe_helper",
        "helper_changed",
        "helper_not_installed",
        "random_failed",
        "session_auth_failed",
        "session_timeout",
        "elevation_check_failed",
        "session_protocol_error",
        "session_frame_too_large",
        "session_io_failed",
    ] {
        let exit_code = helper_exit_code(code);
        assert!(
            exit_code >= 42,
            "{code} did not receive a startup exit code"
        );
        assert_eq!(helper_error_from_exit_code(exit_code.into()).code, code);
    }
}

#[test]
fn windows_ace_classifier_rejects_every_portable_mutation_right() {
    for access_mask in [0x1000_0000, 0x0000_0010, 0x0000_0100] {
        let classification = classify_windows_aces(&[WindowsAceFacts {
            principal: WindowsAcePrincipal::Other,
            access_mask,
            kind: WindowsAceKind::AccessAllowed,
            inherit_only: false,
        }])
        .unwrap();
        assert!(
            classification.unprivileged_can_write,
            "mask {access_mask:#x}"
        );
    }
}

#[test]
fn windows_ace_classifier_trusts_only_explicit_trusted_installer() {
    let classification = classify_windows_aces(&[
        WindowsAceFacts {
            principal: WindowsAcePrincipal::TrustedInstaller,
            access_mask: 0x1000_0000,
            kind: WindowsAceKind::AccessAllowed,
            inherit_only: false,
        },
        WindowsAceFacts {
            principal: WindowsAcePrincipal::Other,
            access_mask: 0x0012_0089,
            kind: WindowsAceKind::AccessAllowed,
            inherit_only: false,
        },
    ])
    .unwrap();
    assert!(!classification.unprivileged_can_write);
}

#[test]
fn windows_ancestor_classifier_allows_creation_but_rejects_child_replacement() {
    for access_mask in [0x0000_0002, 0x0000_0004] {
        let classification = classify_windows_aces(&[WindowsAceFacts {
            principal: WindowsAcePrincipal::Other,
            access_mask,
            kind: WindowsAceKind::AccessAllowed,
            inherit_only: false,
        }])
        .unwrap();
        assert!(classification.unprivileged_can_write);
        assert!(!classification.unprivileged_can_replace_child);
    }

    for access_mask in [
        0x4000_0000,
        0x0000_0010,
        0x0000_0040,
        0x0000_0100,
        0x0001_0000,
        0x0004_0000,
        0x0008_0000,
    ] {
        let classification = classify_windows_aces(&[WindowsAceFacts {
            principal: WindowsAcePrincipal::Other,
            access_mask,
            kind: WindowsAceKind::AccessAllowed,
            inherit_only: false,
        }])
        .unwrap();
        assert!(classification.unprivileged_can_replace_child);
    }
}

#[test]
fn windows_ace_classifier_rejects_unsupported_access_granting_aces() {
    let error = classify_windows_aces(&[WindowsAceFacts {
        principal: WindowsAcePrincipal::Other,
        access_mask: 0x1000_0000,
        kind: WindowsAceKind::UnsupportedAccessGranting,
        inherit_only: false,
    }])
    .unwrap_err();

    assert_eq!(error.code, "unsafe_request");
}

#[test]
fn windows_ace_classifier_ignores_inherit_only_access() {
    let classification = classify_windows_aces(&[WindowsAceFacts {
        principal: WindowsAcePrincipal::Other,
        access_mask: 0x1000_0000,
        kind: WindowsAceKind::AccessAllowed,
        inherit_only: true,
    }])
    .unwrap();

    assert!(!classification.unprivileged_can_write);
}

#[test]
fn windows_request_parent_must_be_a_non_reparse_directory() {
    validate_windows_request_parent(true, false).unwrap();
    assert_eq!(
        validate_windows_request_parent(false, false)
            .unwrap_err()
            .code,
        "unsafe_request"
    );
    assert_eq!(
        validate_windows_request_parent(true, true)
            .unwrap_err()
            .code,
        "unsafe_request"
    );
}
