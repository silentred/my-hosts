use std::fs;

use hosts_core::{Config, Pending, RecordSet, Store, digest};

fn config(id: &str, content: &str) -> Config {
    Config {
        version: 2,
        revision: 7,
        sets: vec![RecordSet {
            id: id.to_owned(),
            name: "Test".to_owned(),
            content: content.to_owned(),
            enabled: true,
        }],
        applied_digest: digest(content.as_bytes()),
    }
}

#[test]
fn initialize_preserves_original_hosts_and_loads_config() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();

    let config = store
        .initialize(b"# local\r\n127.0.0.1 localhost\r\n")
        .unwrap();

    assert_eq!(config.sets[0].name, "本机配置");
    assert_eq!(config.version, 2);
    assert!(config.sets[0].enabled);
    assert_eq!(
        std::fs::read(temp.path().join("original-hosts")).unwrap(),
        b"# local\r\n127.0.0.1 localhost\r\n"
    );
    assert_eq!(
        store.load().unwrap().unwrap().sets[0].content,
        config.sets[0].content
    );
}

#[test]
fn load_migrates_only_the_legacy_builtin_local_name() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(
        temp.path().join("config.json"),
        br#"{"version":1,"revision":0,"sets":[{"id":"local","name":"Local","content":"","enabled":true},{"id":"set-1","name":"Local","content":"","enabled":false}],"appliedDigest":"digest"}"#,
    )
    .unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();

    let config = store.load().unwrap().unwrap();

    assert_eq!(config.sets[0].name, "本机配置");
    assert_eq!(config.sets[1].name, "Local");
    assert_eq!(config.version, 2);
}

#[test]
fn load_preserves_a_user_renamed_builtin_set() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(
        temp.path().join("config.json"),
        r#"{"version":1,"revision":0,"sets":[{"id":"local","name":"工作站","content":"","enabled":true}],"appliedDigest":"digest"}"#.as_bytes(),
    )
    .unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();

    assert_eq!(store.load().unwrap().unwrap().sets[0].name, "工作站");
}

#[test]
fn load_pending_migrates_legacy_builtin_names_on_both_sides() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut before = config("local", "127.0.0.1 before.test\n");
    before.version = 1;
    before.sets[0].name = "Local".to_owned();
    let mut candidate = before.clone();
    candidate.revision += 1;
    let pending = Pending {
        before,
        candidate,
        before_digest: digest(b"before"),
        target_digest: digest(b"target"),
        target_content: "127.0.0.2 target.test\n".to_owned(),
    };
    fs::write(
        temp.path().join("pending.json"),
        serde_json::to_vec(&pending).unwrap(),
    )
    .unwrap();

    let migrated = store.load_pending().unwrap().unwrap();

    assert_eq!(migrated.before.sets[0].name, "本机配置");
    assert_eq!(migrated.candidate.sets[0].name, "本机配置");
    assert_eq!(migrated.before.version, 2);
    assert_eq!(migrated.candidate.version, 2);
}

#[test]
fn version_two_preserves_an_intentional_local_name() {
    let temp = tempfile::tempdir().unwrap();
    let mut current = config("local", "127.0.0.1 localhost\n");
    current.sets[0].name = "Local".to_owned();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store.save(&current).unwrap();

    let loaded = store.load().unwrap().unwrap();

    assert_eq!(loaded.version, 2);
    assert_eq!(loaded.sets[0].name, "Local");
}

#[test]
fn load_returns_none_when_config_is_missing() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();

    assert_eq!(store.load().unwrap(), None);
}

#[test]
fn store_lock_rejects_a_second_writer_until_drop() {
    let temp = tempfile::tempdir().unwrap();
    let first = Store::open(temp.path().to_path_buf()).unwrap();

    let error = Store::open(temp.path().to_path_buf()).unwrap_err();
    assert_eq!(error.code, "store_in_use");

    drop(first);
    Store::open(temp.path().to_path_buf()).unwrap();
}

#[test]
fn load_rejects_corrupt_config_without_resetting_it() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.json");
    fs::write(&path, b"{not json").unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();

    let error = store.load().unwrap_err();

    assert_eq!(error.code, "invalid_config");
    assert_eq!(fs::read(path).unwrap(), b"{not json");
}

#[test]
fn load_rejects_unknown_config_version() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(
        temp.path().join("config.json"),
        br#"{"version":3,"revision":0,"sets":[],"appliedDigest":""}"#,
    )
    .unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();

    assert_eq!(store.load().unwrap_err().code, "unsupported_config_version");
}

#[test]
fn load_rejects_unknown_fields_and_invalid_ids() {
    let cases = [
        (
            "unknown field",
            br#"{"version":1,"revision":0,"sets":[],"appliedDigest":"","extra":true}"#.as_slice(),
            "invalid_config",
        ),
        (
            "empty id",
            br#"{"version":1,"revision":0,"sets":[{"id":"","name":"A","content":"","enabled":true}],"appliedDigest":""}"#.as_slice(),
            "invalid_config_id",
        ),
        (
            "duplicate id",
            br#"{"version":1,"revision":0,"sets":[{"id":"same","name":"A","content":"","enabled":true},{"id":"same","name":"B","content":"","enabled":false}],"appliedDigest":""}"#.as_slice(),
            "duplicate_config_id",
        ),
    ];

    for (name, bytes, expected_code) in cases {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("config.json"), bytes).unwrap();
        let store = Store::open(temp.path().to_path_buf()).unwrap();

        assert_eq!(store.load().unwrap_err().code, expected_code, "{name}");
    }
}

#[test]
fn interrupted_initialization_resumes_from_existing_backup() {
    let temp = tempfile::tempdir().unwrap();
    let original = b"\xef\xbb\xbf# backed up\r\n127.0.0.1 localhost\r\n";
    fs::write(temp.path().join("original-hosts"), original).unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();

    let recovered = store.initialize(b"# later bytes\n").unwrap();

    assert_eq!(recovered.sets[0].content.as_bytes(), original);
    assert_eq!(recovered.applied_digest, digest(original));
    assert_eq!(
        fs::read(temp.path().join("original-hosts")).unwrap(),
        original
    );
}

#[test]
fn original_backup_remains_immutable_across_recovery() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    store.initialize(b"first\n").unwrap();
    fs::remove_file(temp.path().join("config.json")).unwrap();

    let recovered = store.initialize(b"second\n").unwrap();

    assert_eq!(recovered.sets[0].content, "first\n");
    assert_eq!(
        fs::read(temp.path().join("original-hosts")).unwrap(),
        b"first\n"
    );
}

#[test]
fn initialize_rejects_invalid_utf8_without_replacing_backup() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();

    let error = store.initialize(&[0xff, 0xfe]).unwrap_err();

    assert_eq!(error.code, "invalid_hosts_encoding");
    assert_eq!(
        fs::read(temp.path().join("original-hosts")).unwrap(),
        [0xff, 0xfe]
    );
    assert!(!temp.path().join("config.json").exists());
}

#[test]
fn save_replaces_config_and_validates_it() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let first = config("one", "127.0.0.1 one\n");
    store.save(&first).unwrap();

    let second = config("two", "127.0.0.1 two\n");
    store.save(&second).unwrap();

    assert_eq!(store.load().unwrap(), Some(second));

    let mut invalid = first;
    invalid.version = 9;
    assert_eq!(
        store.save(&invalid).unwrap_err().code,
        "unsupported_config_version"
    );
}

#[test]
fn pending_round_trips_and_clears() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let pending = Pending {
        before: config("before", "127.0.0.1 before\n"),
        candidate: config("candidate", "127.0.0.1 candidate\n"),
        before_digest: digest(b"before"),
        target_digest: digest(b"target"),
        target_content: "127.0.0.1 candidate\n".to_owned(),
    };

    assert_eq!(store.load_pending().unwrap(), None);
    store.save_pending(&pending).unwrap();
    assert_eq!(store.load_pending().unwrap(), Some(pending));
    store.clear_pending().unwrap();
    assert_eq!(store.load_pending().unwrap(), None);
    store.clear_pending().unwrap();
}

#[test]
fn load_pending_rejects_malformed_data_without_rewriting_it() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let path = temp.path().join("pending.json");
    let malformed = b"{not pending json";
    fs::write(&path, malformed).unwrap();

    let error = store.load_pending().unwrap_err();

    assert_eq!(error.code, "invalid_pending");
    assert_eq!(fs::read(path).unwrap(), malformed);
}

#[test]
fn load_pending_rejects_unsupported_nested_config_without_rewriting_it() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let path = temp.path().join("pending.json");
    let unsupported = br#"{
  "before": {"version": 3, "revision": 0, "sets": [], "appliedDigest": ""},
  "candidate": {"version": 1, "revision": 1, "sets": [], "appliedDigest": ""},
  "beforeDigest": "before",
  "targetDigest": "target",
  "targetContent": ""
}"#;
    fs::write(&path, unsupported).unwrap();

    let error = store.load_pending().unwrap_err();

    assert_eq!(error.code, "unsupported_config_version");
    assert_eq!(fs::read(path).unwrap(), unsupported);
}

#[test]
fn open_creates_an_empty_private_directory_that_can_recover() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().join("nested").join("store");

    let store = Store::open(directory.clone()).unwrap();
    let initialized = store.initialize(b"# empty recovery\n").unwrap();

    assert_eq!(initialized.sets[0].content, "# empty recovery\n");
    assert!(directory.join("config.json").is_file());
    assert!(directory.join("original-hosts").is_file());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(directory.join("config.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(directory.join("original-hosts"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(directory.join(".store.lock"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}

#[cfg(unix)]
#[test]
fn rejects_symlink_store_and_data_paths() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let real = temp.path().join("real");
    fs::create_dir(&real).unwrap();
    let linked = temp.path().join("linked");
    symlink(&real, &linked).unwrap();
    assert_eq!(Store::open(linked).unwrap_err().code, "unsafe_store_path");

    let lock_directory = temp.path().join("lock-symlink");
    fs::create_dir(&lock_directory).unwrap();
    let outside_lock = temp.path().join("outside-lock");
    fs::write(&outside_lock, b"outside").unwrap();
    symlink(&outside_lock, lock_directory.join(".store.lock")).unwrap();
    assert_eq!(
        Store::open(lock_directory).unwrap_err().code,
        "unsafe_store_path"
    );

    let store = Store::open(real.clone()).unwrap();
    let outside = temp.path().join("outside");
    fs::write(&outside, b"outside").unwrap();
    symlink(&outside, real.join("config.json")).unwrap();

    assert_eq!(store.load().unwrap_err().code, "unsafe_store_path");
    assert_eq!(fs::read(outside).unwrap(), b"outside");
}
