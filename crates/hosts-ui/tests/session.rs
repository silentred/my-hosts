use hosts_core::{AppError, Change, Config, Diagnostic, RecordSet, Snapshot, SyncStatus};
use hosts_ui::{ConfirmationIntent, Selection, Session};

fn snapshot(revision: u64) -> Snapshot {
    Snapshot {
        config: Config {
            version: 1,
            revision,
            sets: vec![
                RecordSet {
                    id: "local".into(),
                    name: "Local".into(),
                    content: "127.0.0.1 localhost\n".into(),
                    enabled: true,
                },
                RecordSet {
                    id: "work".into(),
                    name: "Work".into(),
                    content: "127.0.0.2 work.test\n".into(),
                    enabled: false,
                },
            ],
            applied_digest: "digest".into(),
        },
        current: "127.0.0.1 localhost\n".into(),
        status: SyncStatus::Synced,
        overrides: Vec::new(),
        diagnostics: Vec::new(),
    }
}

#[test]
fn cancelled_save_preserves_draft_and_committed_snapshot() {
    let mut session = Session::new(snapshot(0));
    session
        .select(Selection::RecordSet("local".into()))
        .unwrap();
    session.edit("127.0.0.2 example.test\n".into()).unwrap();

    let command = session.begin_save().unwrap();

    assert_eq!(command.expected_revision, 0);
    assert_eq!(
        command.change,
        Change::Save {
            id: "local".into(),
            content: "127.0.0.2 example.test\n".into(),
        }
    );
    assert!(session.is_busy());
    let request_id = session.active_request_id().unwrap();
    session.complete(
        request_id,
        Err(AppError::new("authorization_cancelled", "cancelled")),
        None,
    );

    assert_eq!(session.draft("local"), Some("127.0.0.2 example.test\n"));
    assert_eq!(session.snapshot().config.revision, 0);
    assert_eq!(
        session.last_error().unwrap().code,
        "authorization_cancelled"
    );
    assert!(!session.is_busy());
}

#[test]
fn current_is_read_only_and_unknown_sets_cannot_be_selected() {
    let mut session = Session::new(snapshot(0));

    assert_eq!(
        session.edit("changed".into()).unwrap_err().code,
        "read_only"
    );
    assert_eq!(
        session
            .select(Selection::RecordSet("missing".into()))
            .unwrap_err()
            .code,
        "record_set_not_found"
    );
    assert_eq!(session.selection(), &Selection::Current);
}

#[test]
fn dirty_navigation_requires_save_discard_or_cancel() {
    let mut session = Session::new(snapshot(0));
    session
        .select(Selection::RecordSet("local".into()))
        .unwrap();
    session.edit("127.0.0.2 changed.test\n".into()).unwrap();

    let error = session
        .select(Selection::RecordSet("work".into()))
        .unwrap_err();

    assert_eq!(error.code, "dirty_confirmation_required");
    assert_eq!(
        session.confirmation(),
        Some(&ConfirmationIntent::DirtySelection {
            target: Selection::RecordSet("work".into())
        })
    );
    session.cancel_confirmation();
    assert_eq!(session.selection(), &Selection::RecordSet("local".into()));
    assert!(session.is_dirty("local"));

    session
        .select(Selection::RecordSet("work".into()))
        .unwrap_err();
    assert!(!session.confirm_dirty_discard().unwrap());
    assert_eq!(session.selection(), &Selection::RecordSet("work".into()));
    assert_eq!(session.draft("local"), None);
}

#[test]
fn dirty_close_can_save_then_closes_only_after_success() {
    let mut session = Session::new(snapshot(0));
    session
        .select(Selection::RecordSet("local".into()))
        .unwrap();
    session.edit("127.0.0.3 close.test\n".into()).unwrap();

    assert!(!session.request_close().unwrap());
    assert_eq!(
        session.confirmation(),
        Some(&ConfirmationIntent::DirtyClose)
    );
    let command = session.confirm_dirty_save().unwrap();
    assert!(matches!(command.change, Change::Save { .. }));
    assert!(!session.take_close_ready());

    let id = session.active_request_id().unwrap();
    let mut committed = snapshot(1);
    committed.config.sets[0].content = "127.0.0.3 close.test\n".into();
    session.complete(id, Ok(committed), None);

    assert!(session.take_close_ready());
    assert!(!session.take_close_ready());
}

#[test]
fn clean_close_is_ready_immediately_without_confirmation() {
    let mut session = Session::new(snapshot(0));
    session
        .select(Selection::RecordSet("local".into()))
        .unwrap();

    assert!(session.request_close().unwrap());
    assert_eq!(session.confirmation(), None);
    assert!(!session.take_close_ready());
}

#[test]
fn dirty_close_can_discard_the_selected_draft_and_close() {
    let mut session = Session::new(snapshot(0));
    session
        .select(Selection::RecordSet("local".into()))
        .unwrap();
    session.edit("127.0.0.3 discarded.test\n".into()).unwrap();

    assert!(!session.request_close().unwrap());
    assert!(session.confirm_dirty_discard().unwrap());

    assert_eq!(session.draft("local"), None);
    assert_eq!(session.confirmation(), None);
    assert!(session.take_close_ready());
    assert!(!session.take_close_ready());
}

#[test]
fn selecting_the_dirty_current_selection_is_a_no_op() {
    let mut session = Session::new(snapshot(0));
    let selected = Selection::RecordSet("local".into());
    session.select(selected.clone()).unwrap();
    session.edit("127.0.0.3 unchanged.test\n".into()).unwrap();

    session.select(selected.clone()).unwrap();

    assert_eq!(session.selection(), &selected);
    assert_eq!(session.draft("local"), Some("127.0.0.3 unchanged.test\n"));
    assert!(session.is_dirty("local"));
    assert_eq!(session.confirmation(), None);
}

#[test]
fn failed_dirty_close_save_is_not_completed_by_refresh_success() {
    let mut session = Session::new(snapshot(0));
    session
        .select(Selection::RecordSet("local".into()))
        .unwrap();
    session.edit("127.0.0.3 close.test\n".into()).unwrap();
    assert!(!session.request_close().unwrap());
    session.confirm_dirty_save().unwrap();
    let save_id = session.active_request_id().unwrap();
    session.complete(
        save_id,
        Err(AppError::new("authorization_cancelled", "cancelled")),
        Some(snapshot(0)),
    );

    let refresh_id = session.begin_refresh().unwrap();
    session.complete(refresh_id, Ok(snapshot(0)), None);

    assert!(!session.take_close_ready());
    assert_eq!(session.selection(), &Selection::RecordSet("local".into()));
    assert_eq!(
        session.confirmation(),
        Some(&ConfirmationIntent::DirtyClose)
    );
    assert_eq!(session.draft("local"), Some("127.0.0.3 close.test\n"));
}

#[test]
fn failed_dirty_selection_save_is_not_completed_by_unrelated_change() {
    let mut session = Session::new(snapshot(0));
    session
        .select(Selection::RecordSet("local".into()))
        .unwrap();
    session.edit("127.0.0.3 select.test\n".into()).unwrap();
    session
        .select(Selection::RecordSet("work".into()))
        .unwrap_err();
    session.confirm_dirty_save().unwrap();
    let save_id = session.active_request_id().unwrap();
    session.complete(
        save_id,
        Err(AppError::new("authorization_cancelled", "cancelled")),
        Some(snapshot(0)),
    );

    session.begin_create("Unrelated".into()).unwrap();
    let create_id = session.active_request_id().unwrap();
    let mut after_create = snapshot(1);
    after_create.config.sets.push(RecordSet {
        id: "set-1".into(),
        name: "Unrelated".into(),
        content: String::new(),
        enabled: false,
    });
    session.complete(create_id, Ok(after_create), None);

    assert_eq!(session.selection(), &Selection::RecordSet("local".into()));
    assert_eq!(
        session.confirmation(),
        Some(&ConfirmationIntent::DirtySelection {
            target: Selection::RecordSet("work".into())
        })
    );
    assert_eq!(session.draft("local"), Some("127.0.0.3 select.test\n"));
}

#[test]
fn deleting_deferred_selection_target_clears_intent_and_preserves_draft() {
    let mut session = Session::new(snapshot(0));
    session
        .select(Selection::RecordSet("local".into()))
        .unwrap();
    session.edit("127.0.0.3 select.test\n".into()).unwrap();
    session
        .select(Selection::RecordSet("work".into()))
        .unwrap_err();
    session.confirm_dirty_save().unwrap();
    let save_id = session.active_request_id().unwrap();
    session.complete(
        save_id,
        Err(AppError::new("authorization_cancelled", "cancelled")),
        Some(snapshot(0)),
    );

    session.request_delete("work".into()).unwrap();
    session.confirm_delete().unwrap();
    let delete_id = session.active_request_id().unwrap();
    let mut after_delete = snapshot(1);
    after_delete.config.sets.retain(|set| set.id != "work");
    session.complete(delete_id, Ok(after_delete), None);

    assert_eq!(session.selection(), &Selection::RecordSet("local".into()));
    assert_eq!(session.confirmation(), None);
    assert_eq!(session.draft("local"), Some("127.0.0.3 select.test\n"));
    assert_eq!(
        session.confirm_dirty_discard().unwrap_err().code,
        "confirmation_not_pending"
    );
    assert_eq!(
        session.confirm_dirty_save().unwrap_err().code,
        "confirmation_not_pending"
    );
    assert_eq!(session.draft("local"), Some("127.0.0.3 select.test\n"));
}

#[test]
fn observed_snapshot_missing_deferred_target_clears_intent_and_preserves_draft() {
    let mut session = Session::new(snapshot(0));
    session
        .select(Selection::RecordSet("local".into()))
        .unwrap();
    session.edit("127.0.0.3 select.test\n".into()).unwrap();
    session
        .select(Selection::RecordSet("work".into()))
        .unwrap_err();
    session.confirm_dirty_save().unwrap();
    let save_id = session.active_request_id().unwrap();
    session.complete(
        save_id,
        Err(AppError::new("authorization_cancelled", "cancelled")),
        Some(snapshot(0)),
    );

    let refresh_id = session.begin_refresh().unwrap();
    let mut observed = snapshot(1);
    observed.config.sets.retain(|set| set.id != "work");
    session.complete(
        refresh_id,
        Err(AppError::new("hosts_read_failed", "refresh failed")),
        Some(observed),
    );

    assert_eq!(session.selection(), &Selection::RecordSet("local".into()));
    assert_eq!(session.confirmation(), None);
    assert_eq!(session.draft("local"), Some("127.0.0.3 select.test\n"));
}

#[test]
fn editing_after_empty_save_prompt_invalidates_captured_save_and_close() {
    let mut session = Session::new(snapshot(0));
    session
        .select(Selection::RecordSet("local".into()))
        .unwrap();
    session.edit(String::new()).unwrap();
    assert!(!session.request_close().unwrap());
    session.confirm_dirty_save().unwrap();
    let save_id = session.active_request_id().unwrap();
    session.complete(
        save_id,
        Err(AppError::new(
            "empty_confirmation_required",
            "would empty mappings",
        )),
        Some(snapshot(0)),
    );
    assert!(matches!(
        session.confirmation(),
        Some(ConfirmationIntent::EmptyOutput { .. })
    ));

    session.edit("127.0.0.9 newer.test\n".into()).unwrap();

    assert_eq!(session.confirmation(), None);
    assert_eq!(
        session.confirm_empty().unwrap_err().code,
        "confirmation_not_pending"
    );
    assert!(!session.take_close_ready());
    assert_eq!(session.draft("local"), Some("127.0.0.9 newer.test\n"));
}

#[test]
fn editing_while_save_is_active_is_rejected_without_changing_submitted_draft() {
    let mut session = Session::new(snapshot(0));
    session
        .select(Selection::RecordSet("local".into()))
        .unwrap();
    session.edit("127.0.0.3 submitted.test\n".into()).unwrap();
    session.begin_save().unwrap();

    assert_eq!(
        session
            .edit("127.0.0.4 newer.test\n".into())
            .unwrap_err()
            .code,
        "request_in_progress"
    );
    assert_eq!(session.draft("local"), Some("127.0.0.3 submitted.test\n"));
}

#[test]
fn successful_save_clears_only_the_saved_draft_and_commits_result() {
    let mut session = Session::new(snapshot(0));
    session
        .select(Selection::RecordSet("local".into()))
        .unwrap();
    session.edit("127.0.0.1 localhost\n".into()).unwrap();
    session.select(Selection::RecordSet("work".into())).unwrap();
    session.edit("127.0.0.4 work.test\n".into()).unwrap();
    let command = session.begin_save().unwrap();
    assert!(matches!(command.change, Change::Save { .. }));

    let id = session.active_request_id().unwrap();
    let mut committed = snapshot(1);
    committed.config.sets[1].content = "127.0.0.4 work.test\n".into();
    session.complete(id, Ok(committed), None);

    assert_eq!(session.draft("local"), Some("127.0.0.1 localhost\n"));
    assert_eq!(session.draft("work"), None);
    assert_eq!(session.snapshot().config.revision, 1);
}

#[test]
fn discard_draft_removes_only_an_existing_record_sets_draft() {
    let mut session = Session::new(snapshot(0));
    session
        .select(Selection::RecordSet("local".into()))
        .unwrap();
    session.edit("127.0.0.1 localhost\n".into()).unwrap();
    session.select(Selection::RecordSet("work".into())).unwrap();
    session.edit("127.0.0.3 work.test\n".into()).unwrap();

    session.discard_draft("local").unwrap();

    assert_eq!(session.draft("local"), None);
    assert!(!session.is_dirty("local"));
    assert_eq!(session.draft("work"), Some("127.0.0.3 work.test\n"));
    assert_eq!(
        session.discard_draft("missing").unwrap_err().code,
        "record_set_not_found"
    );
    assert_eq!(session.draft("work"), Some("127.0.0.3 work.test\n"));
}

#[test]
fn busy_and_stale_results_never_mutate_session() {
    let mut session = Session::new(snapshot(3));
    let id = session.begin_refresh().unwrap();
    assert_eq!(
        session.begin_create("Other".into()).unwrap_err().code,
        "request_in_progress"
    );

    session.complete(id + 1, Ok(snapshot(99)), None);

    assert!(session.is_busy());
    assert_eq!(session.snapshot().config.revision, 3);
    session.complete(id, Ok(snapshot(4)), None);
    assert_eq!(session.snapshot().config.revision, 4);
}

#[test]
fn refresh_failure_retains_current_and_marks_it_stale() {
    let mut session = Session::new(snapshot(0));
    let before = session.snapshot().current.clone();
    let id = session.begin_refresh().unwrap();

    session.complete(
        id,
        Err(AppError::new("hosts_read_failed", "cannot read hosts")),
        None,
    );

    assert_eq!(session.snapshot().current, before);
    assert!(session.is_current_stale());
    let id = session.begin_refresh().unwrap();
    let mut refreshed = snapshot(0);
    refreshed.current = "127.0.0.9 refreshed.test\n".into();
    session.complete(id, Ok(refreshed), None);
    assert!(!session.is_current_stale());
}

#[test]
fn failed_change_uses_observed_disk_state_and_keeps_draft_and_diagnostics() {
    let mut session = Session::new(snapshot(0));
    session
        .select(Selection::RecordSet("local".into()))
        .unwrap();
    session.edit("bad draft\n".into()).unwrap();
    session.begin_save().unwrap();
    let id = session.active_request_id().unwrap();
    let mut observed = snapshot(0);
    observed.current = "127.0.0.8 external.test\n".into();
    let error = AppError::with_diagnostics(
        "invalid_hosts",
        "invalid",
        vec![Diagnostic {
            set_id: "local".into(),
            line: 1,
            message: "invalid entry".into(),
        }],
    );

    session.complete(id, Err(error), Some(observed));

    assert_eq!(session.snapshot().current, "127.0.0.8 external.test\n");
    assert_eq!(session.draft("local"), Some("bad draft\n"));
    assert_eq!(session.last_error().unwrap().diagnostics[0].line, 1);
    assert!(!session.is_current_stale());
}

#[test]
fn failed_change_without_observed_state_marks_current_stale() {
    let mut session = Session::new(snapshot(0));
    session.begin_toggle("work".into(), true).unwrap();
    let id = session.active_request_id().unwrap();

    session.complete(
        id,
        Err(AppError::new("authorization_failed", "apply failed")),
        None,
    );

    assert!(session.is_current_stale());
    assert_eq!(session.snapshot().current, "127.0.0.1 localhost\n");
}

#[test]
fn delete_and_empty_output_require_exact_explicit_confirmation() {
    let mut session = Session::new(snapshot(5));
    session.request_delete("local".into()).unwrap();
    assert_eq!(
        session.confirmation(),
        Some(&ConfirmationIntent::Delete { id: "local".into() })
    );
    let delete = session.confirm_delete().unwrap();
    assert_eq!(delete.expected_revision, 5);
    assert!(!delete.confirm_empty);
    assert_eq!(delete.change, Change::Delete { id: "local".into() });

    let delete_id = session.active_request_id().unwrap();
    let mut observed = snapshot(7);
    observed.current = "# externally emptied\n".into();
    session.complete(
        delete_id,
        Err(AppError::new(
            "empty_confirmation_required",
            "would empty mappings",
        )),
        Some(observed),
    );
    assert_eq!(
        session.confirmation(),
        Some(&ConfirmationIntent::EmptyOutput {
            change: Change::Delete { id: "local".into() }
        })
    );

    let confirmed = session.confirm_empty().unwrap();
    assert_eq!(confirmed.expected_revision, 7);
    assert!(confirmed.confirm_empty);
    assert_eq!(confirmed.change, Change::Delete { id: "local".into() });
}

#[test]
fn busy_delete_confirmation_preserves_intent_until_refresh_completes() {
    let mut session = Session::new(snapshot(5));
    session.request_delete("work".into()).unwrap();
    let refresh_id = session.begin_refresh().unwrap();

    let error = session.confirm_delete().unwrap_err();

    assert_eq!(error.code, "request_in_progress");
    assert_eq!(
        session.confirmation(),
        Some(&ConfirmationIntent::Delete { id: "work".into() })
    );

    session.complete(refresh_id, Ok(snapshot(8)), None);
    let delete = session.confirm_delete().unwrap();
    assert_eq!(delete.expected_revision, 8);
    assert_eq!(delete.change, Change::Delete { id: "work".into() });
}

#[test]
fn successful_delete_of_selected_set_returns_to_current_and_drops_its_draft() {
    let mut session = Session::new(snapshot(0));
    session.select(Selection::RecordSet("work".into())).unwrap();
    session.edit("127.0.0.3 draft.test\n".into()).unwrap();
    session.request_delete("work".into()).unwrap();
    session.confirm_delete().unwrap();
    let id = session.active_request_id().unwrap();
    let mut committed = snapshot(1);
    committed.config.sets.retain(|set| set.id != "work");

    session.complete(id, Ok(committed), None);

    assert_eq!(session.selection(), &Selection::Current);
    assert_eq!(session.draft("work"), None);
}

#[test]
fn command_apis_use_committed_revision_and_import_errors_keep_raw_draft() {
    let mut session = Session::new(snapshot(11));

    let commands = [
        session.begin_create("New".into()).unwrap(),
        {
            let id = session.active_request_id().unwrap();
            session.complete(id, Ok(snapshot(12)), None);
            session
                .begin_rename("work".into(), "Office".into())
                .unwrap()
        },
        {
            let id = session.active_request_id().unwrap();
            session.complete(id, Ok(snapshot(13)), None);
            session.begin_toggle("work".into(), true).unwrap()
        },
        {
            let id = session.active_request_id().unwrap();
            session.complete(id, Ok(snapshot(14)), None);
            session
                .begin_reorder(vec!["work".into(), "local".into()])
                .unwrap()
        },
        {
            let id = session.active_request_id().unwrap();
            session.complete(id, Ok(snapshot(15)), None);
            session.begin_reapply().unwrap()
        },
        {
            let id = session.active_request_id().unwrap();
            session.complete(id, Ok(snapshot(16)), None);
            session.begin_import("External".into()).unwrap()
        },
    ];
    assert_eq!(
        commands
            .iter()
            .map(|command| command.expected_revision)
            .collect::<Vec<_>>(),
        vec![11, 12, 13, 14, 15, 16]
    );

    let id = session.active_request_id().unwrap();
    session.complete(
        id,
        Err(AppError::new("invalid_hosts", "invalid import").with_draft("not valid hosts\n")),
        None,
    );
    assert_eq!(session.import_draft(), Some("not valid hosts\n"));
}

#[test]
fn successful_import_clears_a_previous_failed_import_draft() {
    let mut session = Session::new(snapshot(0));
    session.begin_import("Broken".into()).unwrap();
    let failed_id = session.active_request_id().unwrap();
    session.complete(
        failed_id,
        Err(AppError::new("invalid_hosts", "invalid import").with_draft("bad hosts\n")),
        None,
    );
    assert_eq!(session.import_draft(), Some("bad hosts\n"));

    session.begin_import("Imported".into()).unwrap();
    let imported_id = session.active_request_id().unwrap();
    session.complete(imported_id, Ok(snapshot(1)), None);

    assert_eq!(session.import_draft(), None);
    assert_eq!(session.last_error(), None);
}
