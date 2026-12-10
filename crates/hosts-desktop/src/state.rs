use hosts_core::AppError;
use hosts_ui::{Selection, Session};

pub(crate) fn can_save(session: &Session, show_import_recovery: bool) -> bool {
    !show_import_recovery
        && !session.is_busy()
        && matches!(session.selection(), Selection::RecordSet(id) if session.is_dirty(id))
}

pub(crate) fn select_projection(
    session: &mut Session,
    show_import_recovery: &mut bool,
    target: Selection,
) -> Result<(), AppError> {
    session.select(target)?;
    *show_import_recovery = false;
    Ok(())
}

pub(crate) fn response_matches(session: &Session, response_id: u64) -> bool {
    session.active_request_id() == Some(response_id)
}

pub(crate) fn complete_disconnect(session: &mut Session, error: AppError) -> Option<u64> {
    let id = session.active_request_id()?;
    session.complete(id, Err(error), None);
    Some(id)
}

pub(crate) fn preserve_startup_error(slot: &mut Option<AppError>, error: AppError) {
    if slot.is_none() {
        *slot = Some(error);
    }
}

#[cfg(test)]
mod tests {
    use hosts_core::{AppError, Config, RecordSet, Snapshot, SyncStatus};
    use hosts_ui::{Selection, Session};

    use crate::editor::{DocumentKey, document};

    use super::{complete_disconnect, preserve_startup_error, response_matches, select_projection};

    fn snapshot() -> Snapshot {
        Snapshot {
            config: Config {
                version: 1,
                revision: 0,
                sets: vec![
                    RecordSet {
                        id: "a".into(),
                        name: "A".into(),
                        content: "127.0.0.1 a.test\n".into(),
                        enabled: false,
                    },
                    RecordSet {
                        id: "b".into(),
                        name: "B".into(),
                        content: "127.0.0.1 b.test\n".into(),
                        enabled: false,
                    },
                ],
                applied_digest: "digest".into(),
            },
            current: "127.0.0.1 current.test\n".into(),
            status: SyncStatus::Synced,
            overrides: vec![],
            diagnostics: vec![],
        }
    }

    #[test]
    fn save_requires_changed_content_in_an_idle_editable_document() {
        let mut initial = snapshot();
        initial.config.sets[0].content.clear();
        let mut session = Session::new(initial);
        assert!(!super::can_save(&session, false));
        session.select(Selection::RecordSet("a".into())).unwrap();
        // A newly created empty set is already persisted and has no draft.
        assert!(!super::can_save(&session, false));
        session.edit("127.0.0.1 test.local\n".into()).unwrap();
        assert!(super::can_save(&session, false));
        assert!(!super::can_save(&session, true));
        let command = session.begin_save().unwrap();
        assert!(matches!(command.change, hosts_core::Change::Save { .. }));
        assert!(!super::can_save(&session, false));
        let request = session.active_request_id().unwrap();
        let mut saved = session.snapshot().clone();
        saved.config.sets[0].content = "127.0.0.1 test.local\n".into();
        session.complete(request, Ok(saved), None);
        assert!(!super::can_save(&session, false));
        session.edit("changed".into()).unwrap();
        assert!(super::can_save(&session, false));
        session.edit("127.0.0.1 test.local\n".into()).unwrap();
        assert!(!super::can_save(&session, false));
    }

    #[test]
    fn rejected_dirty_selection_keeps_import_preview_atomic_through_cancel() {
        let mut session = Session::new(snapshot());
        session.select(Selection::RecordSet("a".into())).unwrap();
        session.edit("127.0.0.1 dirty.test\n".into()).unwrap();
        let command = session.begin_import("Imported".into()).unwrap();
        let id = session.active_request_id().unwrap();
        session.complete(
            id,
            Err(AppError::new("invalid_import", "invalid").with_draft("invalid import source")),
            None,
        );
        assert!(matches!(
            command.change,
            hosts_core::Change::ImportExternal { .. }
        ));

        let mut show_import_recovery = true;
        assert!(
            select_projection(
                &mut session,
                &mut show_import_recovery,
                Selection::RecordSet("b".into()),
            )
            .is_err()
        );
        assert!(show_import_recovery);
        session.cancel_confirmation();
        if !show_import_recovery {
            session
                .edit("invalid import source plus typing".into())
                .unwrap();
        }

        let shown = document(
            &session,
            show_import_recovery,
            crate::language::Language::Chinese,
        );
        assert_eq!(shown.key, DocumentKey::ImportRecovery);
        assert!(shown.readonly);
        assert_eq!(session.draft("a"), Some("127.0.0.1 dirty.test\n"));
    }

    #[test]
    fn matching_response_and_disconnect_complete_only_the_active_request() {
        let mut session = Session::new(snapshot());
        let id = session.begin_refresh().unwrap();
        assert!(response_matches(&session, id));
        assert!(!response_matches(&session, id + 1));

        assert_eq!(
            complete_disconnect(
                &mut session,
                AppError::new("worker_stopped", "worker disconnected"),
            ),
            Some(id)
        );
        assert!(!session.is_busy());
        assert_eq!(
            session.last_error().map(|error| error.code.as_str()),
            Some("worker_stopped")
        );
    }

    #[test]
    fn disconnect_never_overwrites_the_useful_startup_error() {
        let mut startup_error = Some(AppError::new("store_open_failed", "useful detail"));
        preserve_startup_error(
            &mut startup_error,
            AppError::new("worker_stopped", "generic disconnect"),
        );
        assert_eq!(
            startup_error.as_ref().map(|error| error.code.as_str()),
            Some("store_open_failed")
        );
    }
}
