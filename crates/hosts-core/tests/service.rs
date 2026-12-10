use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use hosts_core::{
    AppError, Change, CommandEnvelope, Config, HostsAccess, Pending, RecordSet, Service, Store,
    SyncStatus, digest,
};

type ApplyHook = Rc<RefCell<Option<Box<dyn FnOnce()>>>>;
type ReadHook = Rc<RefCell<Option<(usize, Box<dyn FnOnce()>)>>>;

#[derive(Clone)]
struct FakeHosts {
    bytes: Rc<RefCell<Vec<u8>>>,
    apply_error: Rc<RefCell<Option<AppError>>>,
    apply_calls: Rc<Cell<usize>>,
    write_then_error: Rc<Cell<bool>>,
    fail_read_after_apply: Rc<Cell<bool>>,
    read_failures: Rc<Cell<usize>>,
    read_calls: Rc<Cell<usize>>,
    after_apply: ApplyHook,
    after_read: ReadHook,
}

impl FakeHosts {
    fn new(content: &str) -> Self {
        Self {
            bytes: Rc::new(RefCell::new(content.as_bytes().to_vec())),
            apply_error: Rc::new(RefCell::new(None)),
            apply_calls: Rc::new(Cell::new(0)),
            write_then_error: Rc::new(Cell::new(false)),
            fail_read_after_apply: Rc::new(Cell::new(false)),
            read_failures: Rc::new(Cell::new(0)),
            read_calls: Rc::new(Cell::new(0)),
            after_apply: Rc::new(RefCell::new(None)),
            after_read: Rc::new(RefCell::new(None)),
        }
    }

    fn text(&self) -> String {
        String::from_utf8(self.bytes.borrow().clone()).unwrap()
    }

    fn replace_external(&self, content: &str) {
        *self.bytes.borrow_mut() = content.as_bytes().to_vec();
    }

    fn cancel_next_apply(&self) {
        *self.apply_error.borrow_mut() = Some(AppError::new(
            "authorization_cancelled",
            "authorization was cancelled",
        ));
    }

    fn write_then_fail_next_apply(&self) {
        self.write_then_error.set(true);
    }

    fn fail_next_readback(&self) {
        self.fail_read_after_apply.set(true);
    }

    fn after_next_apply(&self, action: impl FnOnce() + 'static) {
        *self.after_apply.borrow_mut() = Some(Box::new(action));
    }

    fn after_reads(&self, count: usize, action: impl FnOnce() + 'static) {
        *self.after_read.borrow_mut() = Some((self.read_calls.get() + count, Box::new(action)));
    }
}

impl HostsAccess for FakeHosts {
    fn read(&self) -> Result<Vec<u8>, AppError> {
        let call = self.read_calls.get() + 1;
        self.read_calls.set(call);
        if self.read_failures.get() > 0 {
            self.read_failures.set(self.read_failures.get() - 1);
            return Err(AppError::new("hosts_read_failed", "injected read failure"));
        }
        let bytes = self.bytes.borrow().clone();
        let action = {
            let mut hook = self.after_read.borrow_mut();
            if hook.as_ref().is_some_and(|(target, _)| *target == call) {
                hook.take().map(|(_, action)| action)
            } else {
                None
            }
        };
        if let Some(action) = action {
            action();
        }
        Ok(bytes)
    }

    fn apply(&self, expected_digest: &str, content: &str) -> Result<(), AppError> {
        self.apply_calls.set(self.apply_calls.get() + 1);
        if digest(&self.bytes.borrow()) != expected_digest {
            return Err(AppError::new("hosts_changed", "hosts changed before apply"));
        }
        if let Some(error) = self.apply_error.borrow_mut().take() {
            return Err(error);
        }
        *self.bytes.borrow_mut() = content.as_bytes().to_vec();
        if let Some(action) = self.after_apply.borrow_mut().take() {
            action();
        }
        if self.fail_read_after_apply.replace(false) {
            self.read_failures.set(1);
        }
        if self.write_then_error.replace(false) {
            return Err(AppError::new(
                "apply_outcome_uncertain",
                "injected error after replacement",
            ));
        }
        Ok(())
    }
}

fn open_service(initial: &str) -> (tempfile::TempDir, FakeHosts, Service<FakeHosts>) {
    let temp = tempfile::tempdir().unwrap();
    let hosts = FakeHosts::new(initial);
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let service = Service::open(store, hosts.clone()).unwrap();
    (temp, hosts, service)
}

fn command(revision: u64, change: Change) -> CommandEnvelope {
    CommandEnvelope {
        expected_revision: revision,
        confirm_empty: false,
        change,
    }
}

fn confirmed(revision: u64, change: Change) -> CommandEnvelope {
    CommandEnvelope {
        expected_revision: revision,
        confirm_empty: true,
        change,
    }
}

#[test]
fn open_initializes_without_writing_and_reports_raw_current() {
    let (_temp, hosts, mut service) = open_service("# original\r\n127.0.0.1 localhost\r\n");

    let snapshot = service.snapshot().unwrap();

    assert_eq!(hosts.apply_calls.get(), 0);
    assert_eq!(snapshot.config.revision, 0);
    assert_eq!(snapshot.current, "# original\r\n127.0.0.1 localhost\r\n");
    assert_eq!(snapshot.status, SyncStatus::Synced);
}

#[test]
fn cancelled_apply_preserves_disk_config_and_revision_then_retry_commits() {
    let (temp, hosts, mut service) = open_service("127.0.0.1 localhost\n");
    let before = service.snapshot().unwrap();
    hosts.cancel_next_apply();

    let error = service
        .change(command(
            before.config.revision,
            Change::Save {
                id: "local".to_owned(),
                content: "127.0.0.1 localhost\n127.0.0.1 added.test\n".to_owned(),
            },
        ))
        .unwrap_err();

    assert_eq!(error.code, "authorization_cancelled");
    let after_cancel = service.snapshot().unwrap();
    assert_eq!(after_cancel.config.revision, before.config.revision);
    assert_eq!(after_cancel.current, before.current);
    assert_eq!(hosts.text(), before.current);
    assert!(!temp.path().join("pending.json").exists());

    let after_success = service
        .change(command(
            before.config.revision,
            Change::Save {
                id: "local".to_owned(),
                content: "127.0.0.1 localhost\n127.0.0.1 added.test\n".to_owned(),
            },
        ))
        .unwrap();

    assert_eq!(after_success.config.revision, before.config.revision + 1);
    assert_eq!(after_success.current, hosts.text());
    assert_eq!(after_success.config.sets[0].content, after_success.current);
    assert_eq!(hosts.apply_calls.get(), 2);
}

#[test]
fn snapshot_refreshes_current_and_marks_external_changes() {
    let (_temp, hosts, mut service) = open_service("127.0.0.1 localhost\n");
    hosts.replace_external("127.0.0.1 externally.changed\n");

    let snapshot = service.snapshot().unwrap();

    assert_eq!(snapshot.current, "127.0.0.1 externally.changed\n");
    assert_eq!(snapshot.status, SyncStatus::ExternalChange);
}

#[test]
fn local_crud_validates_drafts_and_never_writes_hosts() {
    let (_temp, hosts, mut service) = open_service("127.0.0.1 localhost\n");
    let mut snapshot = service.snapshot().unwrap();

    snapshot = service
        .change(command(
            snapshot.config.revision,
            Change::Create {
                name: "  Work  ".to_owned(),
            },
        ))
        .unwrap();
    let created = snapshot.config.sets.last().unwrap().clone();
    assert_eq!(created.name, "Work");
    assert!(!created.enabled);

    snapshot = service
        .change(command(
            snapshot.config.revision,
            Change::Rename {
                id: created.id.clone(),
                name: "Renamed".to_owned(),
            },
        ))
        .unwrap();
    let error = service
        .change(command(
            snapshot.config.revision,
            Change::Save {
                id: created.id.clone(),
                content: "not-an-ip invalid.test\n".to_owned(),
            },
        ))
        .unwrap_err();
    assert_eq!(error.code, "invalid_hosts");
    assert_eq!(error.diagnostics[0].set_id, created.id);

    snapshot = service
        .change(command(
            snapshot.config.revision,
            Change::Save {
                id: created.id.clone(),
                content: "127.0.0.2 work.test\n".to_owned(),
            },
        ))
        .unwrap();
    snapshot = service
        .change(command(
            snapshot.config.revision,
            Change::Delete {
                id: created.id.clone(),
            },
        ))
        .unwrap();

    assert!(snapshot.config.sets.iter().all(|set| set.id != created.id));
    assert_eq!(hosts.apply_calls.get(), 0);
    assert_eq!(hosts.text(), "127.0.0.1 localhost\n");
}

#[test]
fn intentional_rename_to_legacy_local_name_survives_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let content = "127.0.0.1 localhost\n";
    let legacy = Config {
        version: 1,
        revision: 0,
        sets: vec![RecordSet {
            id: "local".to_owned(),
            name: "Local".to_owned(),
            content: content.to_owned(),
            enabled: true,
        }],
        applied_digest: digest(content.as_bytes()),
    };
    std::fs::write(
        temp.path().join("config.json"),
        serde_json::to_vec(&legacy).unwrap(),
    )
    .unwrap();
    let hosts = FakeHosts::new(content);
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut service = Service::open(store, hosts.clone()).unwrap();
    let snapshot = service.snapshot().unwrap();
    assert_eq!(snapshot.config.version, 2);
    assert_eq!(snapshot.config.sets[0].name, "本机配置");

    let renamed = service
        .change(command(
            snapshot.config.revision,
            Change::Rename {
                id: "local".to_owned(),
                name: "Local".to_owned(),
            },
        ))
        .unwrap();

    assert_eq!(renamed.config.version, 2);
    assert_eq!(renamed.config.sets[0].name, "Local");
    drop(service);

    let durable: Config =
        serde_json::from_slice(&std::fs::read(temp.path().join("config.json")).unwrap()).unwrap();
    assert_eq!(durable.version, 2);
    assert_eq!(durable.sets[0].name, "Local");

    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut reopened = Service::open(store, hosts).unwrap();
    let snapshot = reopened.snapshot().unwrap();
    assert_eq!(snapshot.config.version, 2);
    assert_eq!(snapshot.config.sets[0].name, "Local");
}

#[test]
fn rejects_stale_revision_bad_names_missing_ids_and_invalid_reorders() {
    let (_temp, _hosts, mut service) = open_service("127.0.0.1 localhost\n");
    let snapshot = service.snapshot().unwrap();

    let stale = service
        .change(command(
            snapshot.config.revision + 1,
            Change::Create {
                name: "A".to_owned(),
            },
        ))
        .unwrap_err();
    assert_eq!(stale.code, "stale_revision");

    let empty_name = service
        .change(command(
            snapshot.config.revision,
            Change::Create {
                name: " \t".to_owned(),
            },
        ))
        .unwrap_err();
    assert_eq!(empty_name.code, "invalid_name");

    let missing = service
        .change(command(
            snapshot.config.revision,
            Change::Delete {
                id: "missing".to_owned(),
            },
        ))
        .unwrap_err();
    assert_eq!(missing.code, "record_set_not_found");

    for ids in [Vec::new(), vec!["local".to_owned(), "local".to_owned()]] {
        let error = service
            .change(command(snapshot.config.revision, Change::Reorder { ids }))
            .unwrap_err();
        assert_eq!(error.code, "invalid_reorder");
    }
}

#[test]
fn enabled_toggle_delete_and_effective_reorder_apply_merged_content() {
    let (_temp, hosts, mut service) = open_service("127.0.0.1 localhost\n");
    let mut snapshot = service.snapshot().unwrap();
    snapshot = service
        .change(command(
            snapshot.config.revision,
            Change::Create {
                name: "Second".to_owned(),
            },
        ))
        .unwrap();
    let second = snapshot.config.sets[1].id.clone();
    snapshot = service
        .change(command(
            snapshot.config.revision,
            Change::Save {
                id: second.clone(),
                content: "127.0.0.2 localhost\n127.0.0.2 second.test\n".to_owned(),
            },
        ))
        .unwrap();
    snapshot = service
        .change(command(
            snapshot.config.revision,
            Change::Toggle {
                id: second.clone(),
                enabled: true,
            },
        ))
        .unwrap();
    assert_eq!(hosts.apply_calls.get(), 1);
    assert!(snapshot.current.contains("second.test"));
    assert!(!snapshot.current.contains("127.0.0.2 localhost"));

    snapshot = service
        .change(command(
            snapshot.config.revision,
            Change::Reorder {
                ids: vec![second.clone(), "local".to_owned()],
            },
        ))
        .unwrap();
    assert!(snapshot.current.contains("127.0.0.2 localhost"));

    snapshot = service
        .change(command(
            snapshot.config.revision,
            Change::Delete { id: second },
        ))
        .unwrap();
    assert_eq!(snapshot.current, "127.0.0.1 localhost\n");
    assert_eq!(hosts.apply_calls.get(), 3);
}

#[test]
fn zero_dns_records_requires_confirmation_even_when_comments_remain() {
    let (_temp, hosts, mut service) = open_service("127.0.0.1 localhost\n");
    let before = service.snapshot().unwrap();
    let change = Change::Save {
        id: "local".to_owned(),
        content: "# keep this comment\n\n".to_owned(),
    };

    let error = service
        .change(command(before.config.revision, change.clone()))
        .unwrap_err();
    assert_eq!(error.code, "empty_confirmation_required");
    assert_eq!(hosts.apply_calls.get(), 0);

    let after = service
        .change(confirmed(before.config.revision, change))
        .unwrap();
    assert_eq!(after.current, "# keep this comment\n\n");
    assert_eq!(hosts.apply_calls.get(), 1);
}

#[test]
fn external_change_blocks_implicit_write_but_explicit_reapply_resolves_it() {
    let (_temp, hosts, mut service) = open_service("127.0.0.1 localhost\n");
    let before = service.snapshot().unwrap();
    hosts.replace_external("127.0.0.9 external.test\n");

    let error = service
        .change(command(
            before.config.revision,
            Change::Save {
                id: "local".to_owned(),
                content: "127.0.0.1 localhost\n127.0.0.1 added.test\n".to_owned(),
            },
        ))
        .unwrap_err();
    assert_eq!(error.code, "external_change");
    assert_eq!(hosts.text(), "127.0.0.9 external.test\n");

    let reapplied = service
        .change(command(before.config.revision, Change::Reapply))
        .unwrap();
    assert_eq!(reapplied.status, SyncStatus::Synced);
    assert_eq!(reapplied.current, "127.0.0.1 localhost\n");
}

#[test]
fn external_import_is_highest_priority_and_keeps_other_mappings_active() {
    let (_temp, hosts, mut service) =
        open_service("127.0.0.1 localhost\n127.0.0.1 from-local.test\n");
    let before = service.snapshot().unwrap();
    hosts.replace_external("127.0.0.9 localhost\n127.0.0.9 imported.test\n");

    let imported = service
        .change(command(
            before.config.revision,
            Change::ImportExternal {
                name: "Imported".to_owned(),
            },
        ))
        .unwrap();

    assert_eq!(imported.config.sets[0].name, "Imported");
    assert!(imported.config.sets[0].enabled);
    assert!(imported.current.contains("127.0.0.9 localhost"));
    assert!(imported.current.contains("127.0.0.9 imported.test"));
    assert!(imported.current.contains("127.0.0.1 from-local.test"));
}

#[test]
fn invalid_external_import_returns_raw_draft_without_committing() {
    let (_temp, hosts, mut service) = open_service("127.0.0.1 localhost\n");
    let before = service.snapshot().unwrap();
    let invalid = "not-an-ip preserve.this.raw\n";
    hosts.replace_external(invalid);

    let error = service
        .change(command(
            before.config.revision,
            Change::ImportExternal {
                name: "Broken".to_owned(),
            },
        ))
        .unwrap_err();

    assert_eq!(error.code, "invalid_hosts");
    assert_eq!(error.draft.as_deref(), Some(invalid));
    let after = service.snapshot().unwrap();
    assert_eq!(after.config, before.config);
    assert_eq!(after.status, SyncStatus::ExternalChange);
}

#[test]
fn malformed_initial_local_stays_readable_with_snapshot_diagnostics() {
    let (_temp, _hosts, mut service) = open_service("not-an-ip still-visible\n");

    let snapshot = service.snapshot().unwrap();

    assert_eq!(snapshot.current, "not-an-ip still-visible\n");
    assert_eq!(snapshot.status, SyncStatus::Synced);
    assert_eq!(snapshot.diagnostics.len(), 1);
    assert_eq!(snapshot.diagnostics[0].set_id, "local");
}

fn recovery_fixture(disk: &str) -> (tempfile::TempDir, FakeHosts, Config, Config) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let before_content = "127.0.0.1 before.test\n";
    let before = store.initialize(before_content.as_bytes()).unwrap();
    let target_content = "127.0.0.2 target.test\n";
    let candidate = Config {
        version: 2,
        revision: 1,
        sets: vec![RecordSet {
            id: "local".to_owned(),
            name: "本机配置".to_owned(),
            content: target_content.to_owned(),
            enabled: true,
        }],
        applied_digest: digest(target_content.as_bytes()),
    };
    store
        .save_pending(&Pending {
            before: before.clone(),
            candidate: candidate.clone(),
            before_digest: digest(before_content.as_bytes()),
            target_digest: digest(target_content.as_bytes()),
            target_content: target_content.to_owned(),
        })
        .unwrap();
    drop(store);
    (temp, FakeHosts::new(disk), before, candidate)
}

fn byte_identical_recovery_fixture() -> (tempfile::TempDir, FakeHosts, Config) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let content = "127.0.0.1 configured.test\n";
    let before = store.initialize(content.as_bytes()).unwrap();
    let old_target = "127.0.0.2 obsolete-target.test\n";
    let mut old_candidate = before.clone();
    old_candidate.revision += 1;
    old_candidate.sets[0].content = old_target.to_owned();
    old_candidate.applied_digest = digest(old_target.as_bytes());
    store
        .save_pending(&Pending {
            before: before.clone(),
            candidate: old_candidate,
            before_digest: digest(b"127.0.0.9 obsolete-before.test\n"),
            target_digest: digest(old_target.as_bytes()),
            target_content: old_target.to_owned(),
        })
        .unwrap();
    drop(store);
    (temp, FakeHosts::new(content), before)
}

#[test]
fn startup_recovery_abandons_before_commits_target_and_retains_unrelated() {
    let (before_temp, before_hosts, before, _) = recovery_fixture("127.0.0.1 before.test\n");
    let before_store = Store::open(before_temp.path().to_path_buf()).unwrap();
    let mut before_service = Service::open(before_store, before_hosts).unwrap();
    assert_eq!(before_service.snapshot().unwrap().config, before);
    assert!(!before_temp.path().join("pending.json").exists());

    let (target_temp, target_hosts, _, candidate) = recovery_fixture("127.0.0.2 target.test\n");
    let target_store = Store::open(target_temp.path().to_path_buf()).unwrap();
    let mut target_service = Service::open(target_store, target_hosts).unwrap();
    assert_eq!(target_service.snapshot().unwrap().config, candidate);
    assert!(!target_temp.path().join("pending.json").exists());

    let (other_temp, other_hosts, before, _) = recovery_fixture("127.0.0.3 unrelated.test\n");
    let other_store = Store::open(other_temp.path().to_path_buf()).unwrap();
    let mut other_service = Service::open(other_store, other_hosts).unwrap();
    let snapshot = other_service.snapshot().unwrap();
    assert_eq!(snapshot.status, SyncStatus::RecoveryRequired);
    assert_eq!(snapshot.current, "127.0.0.3 unrelated.test\n");
    let error = other_service
        .change(command(
            before.revision,
            Change::Create {
                name: "Blocked".to_owned(),
            },
        ))
        .unwrap_err();
    assert_eq!(error.code, "recovery_required");
    assert!(other_temp.path().join("pending.json").exists());
}

#[test]
fn explicit_reapply_replaces_unresolved_pending_with_fresh_guarded_transaction() {
    let (temp, hosts, before, _) = recovery_fixture("127.0.0.3 unrelated.test\n");
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut service = Service::open(store, hosts.clone()).unwrap();

    let snapshot = service
        .change(command(before.revision, Change::Reapply))
        .unwrap();

    assert_eq!(snapshot.status, SyncStatus::Synced);
    assert_eq!(snapshot.current, "127.0.0.1 before.test\n");
    assert_eq!(hosts.apply_calls.get(), 1);
    assert!(!temp.path().join("pending.json").exists());
}

#[test]
fn byte_identical_explicit_recovery_replaces_pending_without_apply() {
    let (temp, hosts, before) = byte_identical_recovery_fixture();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut service = Service::open(store, hosts.clone()).unwrap();

    let snapshot = service
        .change(command(before.revision, Change::Reapply))
        .unwrap();

    assert_eq!(snapshot.config.revision, before.revision + 1);
    assert_eq!(snapshot.current, "127.0.0.1 configured.test\n");
    assert_eq!(hosts.apply_calls.get(), 0);
    assert!(!temp.path().join("pending.json").exists());
}

#[test]
fn byte_identical_recovery_commit_failure_retains_successor_pending() {
    let (temp, hosts, before) = byte_identical_recovery_fixture();
    let old_pending = std::fs::read(temp.path().join("pending.json")).unwrap();
    let config_path = temp.path().join("config.json");
    let sabotage_path = config_path.clone();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut service = Service::open(store, hosts.clone()).unwrap();
    hosts.after_reads(2, move || {
        std::fs::remove_file(&sabotage_path).unwrap();
        std::fs::create_dir(&sabotage_path).unwrap();
    });

    let error = service
        .change(command(before.revision, Change::Reapply))
        .unwrap_err();

    assert_eq!(error.code, "unsafe_store_path");
    assert_eq!(hosts.apply_calls.get(), 0);
    let successor_bytes = std::fs::read(temp.path().join("pending.json")).unwrap();
    assert_ne!(successor_bytes, old_pending);
    let successor: Pending = serde_json::from_slice(&successor_bytes).unwrap();
    assert_eq!(successor.before, before);
    assert_eq!(successor.candidate.revision, before.revision + 1);
    assert_eq!(successor.before_digest, digest(hosts.text().as_bytes()));
    assert_eq!(successor.target_digest, successor.before_digest);

    std::fs::remove_dir(&config_path).unwrap();
    std::fs::write(&config_path, serde_json::to_vec_pretty(&before).unwrap()).unwrap();
    let recovered = service.snapshot().unwrap();
    assert_eq!(recovered.config.revision, before.revision + 1);
    assert_eq!(recovered.status, SyncStatus::Synced);
    assert!(!temp.path().join("pending.json").exists());
}

#[test]
fn pending_with_inconsistent_digests_is_rejected_without_applying() {
    let (temp, hosts, _, _) = recovery_fixture("127.0.0.1 before.test\n");
    let path = temp.path().join("pending.json");
    let mut pending: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    pending["targetDigest"] = serde_json::Value::String("forged".to_owned());
    std::fs::write(&path, serde_json::to_vec_pretty(&pending).unwrap()).unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();

    let error = Service::open(store, hosts.clone()).err().unwrap();

    assert_eq!(error.code, "invalid_pending");
    assert_eq!(hosts.apply_calls.get(), 0);
    assert!(path.exists());
}

#[test]
fn command_envelope_and_change_use_stable_camel_case_wire_tags() {
    let value = serde_json::to_value(CommandEnvelope {
        expected_revision: 4,
        confirm_empty: true,
        change: Change::ImportExternal {
            name: "Now".to_owned(),
        },
    })
    .unwrap();

    assert_eq!(value["expectedRevision"], 4);
    assert_eq!(value["confirmEmpty"], true);
    assert_eq!(value["change"]["type"], "importExternal");
    assert_eq!(value["change"]["name"], "Now");
}

#[test]
fn command_wire_rejects_unknown_envelope_and_variant_fields() {
    for wire in [
        r#"{"expectedRevision":0,"confirmEmpty":false,"change":{"type":"reapply","confirmEmpty":true}}"#,
        r#"{"expectedRevision":0,"confirmEmpty":false,"change":{"type":"save","id":"local","content":"127.0.0.1 localhost\n","expectedRevision":0}}"#,
        r#"{"expectedRevision":0,"confirmEmpty":false,"change":{"type":"delete","id":"local","unexpected":true}}"#,
        r#"{"expectedRevision":0,"confirmEmpty":false,"change":{"type":"reapply"},"unexpected":true}"#,
    ] {
        assert!(
            serde_json::from_str::<CommandEnvelope>(wire).is_err(),
            "{wire}"
        );
    }
}

#[test]
fn byte_identical_reapply_advances_revision_without_apply() {
    let (_temp, hosts, mut service) = open_service("127.0.0.1 localhost\n");
    let before = service.snapshot().unwrap();

    let after = service
        .change(command(before.config.revision, Change::Reapply))
        .unwrap();

    assert_eq!(after.config.revision, before.config.revision + 1);
    assert_eq!(after.current, before.current);
    assert_eq!(hosts.apply_calls.get(), 0);
}

#[test]
fn ineffective_reorder_advances_revision_without_apply() {
    let (_temp, hosts, mut service) = open_service("127.0.0.1 localhost\n");
    let mut snapshot = service.snapshot().unwrap();
    snapshot = service
        .change(command(
            snapshot.config.revision,
            Change::Create {
                name: "Disabled".to_owned(),
            },
        ))
        .unwrap();
    let disabled = snapshot.config.sets[1].id.clone();
    let apply_calls = hosts.apply_calls.get();

    let reordered = service
        .change(command(
            snapshot.config.revision,
            Change::Reorder {
                ids: vec![disabled.clone(), "local".to_owned()],
            },
        ))
        .unwrap();

    assert_eq!(reordered.config.revision, snapshot.config.revision + 1);
    assert_eq!(reordered.config.sets[0].id, disabled);
    assert_eq!(hosts.apply_calls.get(), apply_calls);
}

#[test]
fn uncertain_apply_that_wrote_target_is_reconciled_as_success() {
    let (_temp, hosts, mut service) = open_service("127.0.0.1 localhost\n");
    let before = service.snapshot().unwrap();
    hosts.write_then_fail_next_apply();

    let after = service
        .change(command(
            before.config.revision,
            Change::Save {
                id: "local".to_owned(),
                content: "127.0.0.1 after.test\n".to_owned(),
            },
        ))
        .unwrap();

    assert_eq!(after.config.revision, before.config.revision + 1);
    assert_eq!(after.current, "127.0.0.1 after.test\n");
    assert_eq!(after.status, SyncStatus::Synced);
}

#[test]
fn failed_readback_retains_pending_and_next_snapshot_finishes_recovery() {
    let (temp, hosts, mut service) = open_service("127.0.0.1 localhost\n");
    let before = service.snapshot().unwrap();
    hosts.fail_next_readback();

    let error = service
        .change(command(
            before.config.revision,
            Change::Save {
                id: "local".to_owned(),
                content: "127.0.0.1 after.test\n".to_owned(),
            },
        ))
        .unwrap_err();
    assert_eq!(error.code, "hosts_read_failed");
    assert!(temp.path().join("pending.json").exists());

    let recovered = service.snapshot().unwrap();
    assert_eq!(recovered.config.revision, before.config.revision + 1);
    assert_eq!(recovered.current, "127.0.0.1 after.test\n");
    assert!(!temp.path().join("pending.json").exists());
}

#[test]
fn config_commit_failure_after_write_recovers_on_retry() {
    let (temp, hosts, mut service) = open_service("127.0.0.1 localhost\n");
    let before = service.snapshot().unwrap();
    let config_path = temp.path().join("config.json");
    let sabotage_path = config_path.clone();
    hosts.after_next_apply(move || {
        std::fs::remove_file(&sabotage_path).unwrap();
        std::fs::create_dir(&sabotage_path).unwrap();
    });

    let error = service
        .change(command(
            before.config.revision,
            Change::Save {
                id: "local".to_owned(),
                content: "127.0.0.1 durable-after.test\n".to_owned(),
            },
        ))
        .unwrap_err();
    assert_eq!(error.code, "unsafe_store_path");
    assert_eq!(hosts.text(), "127.0.0.1 durable-after.test\n");
    assert!(temp.path().join("pending.json").exists());

    std::fs::remove_dir(&config_path).unwrap();
    std::fs::write(
        &config_path,
        serde_json::to_vec_pretty(&before.config).unwrap(),
    )
    .unwrap();
    let recovered = service.snapshot().unwrap();
    assert_eq!(recovered.config.revision, before.config.revision + 1);
    assert_eq!(recovered.current, "127.0.0.1 durable-after.test\n");
    assert_eq!(recovered.status, SyncStatus::Synced);
    assert!(!temp.path().join("pending.json").exists());
}

#[test]
fn invalid_explicit_import_preserves_obsolete_pending_for_another_resolution_attempt() {
    let (temp, hosts, before, _) = recovery_fixture("not-an-ip unresolved.raw\n");
    let pending_before = std::fs::read(temp.path().join("pending.json")).unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut service = Service::open(store, hosts).unwrap();

    let error = service
        .change(command(
            before.revision,
            Change::ImportExternal {
                name: "Fix me".to_owned(),
            },
        ))
        .unwrap_err();

    assert_eq!(error.code, "invalid_hosts");
    assert_eq!(error.draft.as_deref(), Some("not-an-ip unresolved.raw\n"));
    assert_eq!(
        std::fs::read(temp.path().join("pending.json")).unwrap(),
        pending_before
    );
    assert_eq!(
        service.snapshot().unwrap().status,
        SyncStatus::RecoveryRequired
    );
}

#[test]
fn implicit_change_is_blocked_even_when_candidate_matches_external_bytes() {
    let (_temp, hosts, mut service) = open_service("127.0.0.1 before.test\n");
    let before = service.snapshot().unwrap();
    hosts.replace_external("127.0.0.2 candidate.test\n");

    let error = service
        .change(command(
            before.config.revision,
            Change::Save {
                id: "local".to_owned(),
                content: "127.0.0.2 candidate.test\n".to_owned(),
            },
        ))
        .unwrap_err();

    assert_eq!(error.code, "external_change");
    assert_eq!(service.snapshot().unwrap().config, before.config);
}

#[test]
fn stale_explicit_recovery_request_preserves_pending_bytes() {
    let (temp, hosts, before, _) = recovery_fixture("127.0.0.3 unrelated.test\n");
    let pending_before = std::fs::read(temp.path().join("pending.json")).unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut service = Service::open(store, hosts).unwrap();

    let error = service
        .change(command(before.revision + 1, Change::Reapply))
        .unwrap_err();

    assert_eq!(error.code, "stale_revision");
    assert_eq!(
        std::fs::read(temp.path().join("pending.json")).unwrap(),
        pending_before
    );
}

#[test]
fn external_pending_before_digest_can_differ_from_last_applied_digest() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let before = store.initialize(b"127.0.0.1 configured.test\n").unwrap();
    let external = "127.0.0.9 external-before.test\n";
    let target = "127.0.0.1 configured.test\n";
    let mut candidate = before.clone();
    candidate.revision += 1;
    candidate.applied_digest = digest(target.as_bytes());
    store
        .save_pending(&Pending {
            before,
            candidate: candidate.clone(),
            before_digest: digest(external.as_bytes()),
            target_digest: digest(target.as_bytes()),
            target_content: target.to_owned(),
        })
        .unwrap();
    drop(store);
    let store = Store::open(temp.path().to_path_buf()).unwrap();
    let mut service = Service::open(store, FakeHosts::new(target)).unwrap();

    assert_eq!(service.snapshot().unwrap().config, candidate);
    assert!(!temp.path().join("pending.json").exists());
}

#[test]
fn disabled_set_save_succeeds_while_initial_enabled_local_is_invalid() {
    let (_temp, hosts, mut service) = open_service("not-an-ip imported-raw\n");
    let mut snapshot = service.snapshot().unwrap();
    snapshot = service
        .change(command(
            snapshot.config.revision,
            Change::Create {
                name: "Draft".to_owned(),
            },
        ))
        .unwrap();
    let draft_id = snapshot.config.sets[1].id.clone();

    let saved = service
        .change(command(
            snapshot.config.revision,
            Change::Save {
                id: draft_id.clone(),
                content: "127.0.0.2 valid-draft.test\n".to_owned(),
            },
        ))
        .unwrap();

    assert_eq!(saved.config.sets[1].content, "127.0.0.2 valid-draft.test\n");
    assert_eq!(saved.current, "not-an-ip imported-raw\n");
    assert_eq!(saved.diagnostics.len(), 1);
    assert_eq!(hosts.apply_calls.get(), 0);
}
