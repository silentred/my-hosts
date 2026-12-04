#![cfg(unix)]

use std::{fs, os::unix::fs::PermissionsExt};

use hosts_core::digest;
use hosts_helper::{protocol::Request, replace::replace_target};
use tempfile::tempdir;

fn request(before: &[u8], content: &str) -> Request {
    Request {
        version: 1,
        expected_digest: digest(before),
        target_digest: digest(content.as_bytes()),
        content: content.to_owned(),
    }
}

#[test]
fn replacement_rejects_a_stale_expected_digest_without_mutation() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("hosts");
    fs::write(&target, b"actual\n").unwrap();

    let error =
        replace_target(&target, &request(b"different\n", "127.0.0.1 localhost\n")).unwrap_err();

    assert_eq!(error.code, "digest_conflict");
    assert_eq!(fs::read(&target).unwrap(), b"actual\n");
}

#[test]
fn replacement_preserves_mode_and_reads_back_content() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("hosts");
    fs::write(&target, b"before\n").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    let original_metadata = fs::metadata(&target).unwrap();

    let content = "127.0.0.1 localhost\n::1 localhost\n";
    replace_target(&target, &request(b"before\n", content)).unwrap();

    assert_eq!(fs::read_to_string(&target).unwrap(), content);
    let replaced_metadata = fs::metadata(&target).unwrap();
    assert_eq!(replaced_metadata.permissions().mode() & 0o777, 0o640);
    use std::os::unix::fs::MetadataExt;
    assert_eq!(replaced_metadata.uid(), original_metadata.uid());
    assert_eq!(replaced_metadata.gid(), original_metadata.gid());
}

#[test]
fn replacement_rejects_a_final_symlink_and_hardlink() {
    let dir = tempdir().unwrap();
    let real = dir.path().join("real");
    let link = dir.path().join("hosts");
    fs::write(&real, b"before\n").unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_eq!(
        replace_target(&link, &request(b"before\n", "127.0.0.1 localhost\n"))
            .unwrap_err()
            .code,
        "unsafe_target"
    );

    fs::remove_file(&link).unwrap();
    fs::hard_link(&real, &link).unwrap();
    assert_eq!(
        replace_target(&link, &request(b"before\n", "127.0.0.1 localhost\n"))
            .unwrap_err()
            .code,
        "unsafe_target"
    );
}

#[test]
fn replacement_preserves_an_existing_recovery_backup() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("hosts");
    let backup = dir.path().join(".hosts-manager.backup");
    fs::write(&target, b"before\n").unwrap();
    fs::write(&backup, b"recovery evidence\n").unwrap();

    let error =
        replace_target(&target, &request(b"before\n", "127.0.0.1 localhost\n")).unwrap_err();

    assert_eq!(error.code, "recovery_required");
    assert_eq!(fs::read(&target).unwrap(), b"before\n");
    assert_eq!(fs::read(&backup).unwrap(), b"recovery evidence\n");
}
