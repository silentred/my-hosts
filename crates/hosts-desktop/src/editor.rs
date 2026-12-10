use crate::language::Language;
use hosts_ui::{Selection, Session};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DocumentKey {
    Current,
    RecordSet(String),
    ImportRecovery,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Document {
    pub key: DocumentKey,
    pub title: String,
    pub content: String,
    pub readonly: bool,
}

pub(crate) fn needs_reset(
    rendered: Option<&Document>,
    actual_content: &str,
    next: &Document,
) -> bool {
    rendered.is_none_or(|current| current.key != next.key) || actual_content != next.content
}

pub(crate) fn document(
    session: &Session,
    show_import_recovery: bool,
    language: Language,
) -> Document {
    if show_import_recovery && let Some(content) = session.import_draft() {
        return Document {
            key: DocumentKey::ImportRecovery,
            title: language
                .text(
                    "Invalid Import Source (Read-only Recovery)",
                    "无效导入原文（只读恢复）",
                )
                .into(),
            content: content.into(),
            readonly: true,
        };
    }

    match session.selection() {
        Selection::Current => Document {
            key: DocumentKey::Current,
            title: language.text("System Hosts", "系统 Hosts").into(),
            content: session.snapshot().current.clone(),
            readonly: true,
        },
        Selection::RecordSet(id) => {
            let Some(set) = session
                .snapshot()
                .config
                .sets
                .iter()
                .find(|set| set.id == *id)
            else {
                return Document {
                    key: DocumentKey::Current,
                    title: language.text("System Hosts", "系统 Hosts").into(),
                    content: session.snapshot().current.clone(),
                    readonly: true,
                };
            };
            Document {
                key: DocumentKey::RecordSet(id.clone()),
                title: language.set_name(&set.id, &set.name).to_owned(),
                content: session.draft(id).unwrap_or(&set.content).into(),
                readonly: session.is_busy(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Document, DocumentKey, needs_reset};
    use crate::language::Language;
    use hosts_core::{AppError, Change, Config, RecordSet, Snapshot, SyncStatus};
    use hosts_ui::{Selection, Session};

    fn record(content: &str) -> Document {
        Document {
            key: DocumentKey::RecordSet("a".into()),
            title: "A".into(),
            content: content.into(),
            readonly: false,
        }
    }

    fn snapshot() -> Snapshot {
        Snapshot {
            config: Config {
                version: 1,
                revision: 0,
                sets: vec![RecordSet {
                    id: "local".into(),
                    name: hosts_core::DEFAULT_RECORD_SET_NAME.into(),
                    content: "127.0.0.1 committed.test\n".into(),
                    enabled: true,
                }],
                applied_digest: "digest".into(),
            },
            current: "127.0.0.1 current.test\n".into(),
            status: SyncStatus::Synced,
            overrides: vec![],
            diagnostics: vec![],
        }
    }

    #[test]
    fn current_projects_disk_content_as_read_only() {
        let session = Session::new(snapshot());

        let shown = super::document(&session, false, Language::English);

        assert_eq!(shown.key, DocumentKey::Current);
        assert_eq!(shown.title, "System Hosts");
        assert_eq!(shown.content, "127.0.0.1 current.test\n");
        assert!(shown.readonly);
    }

    #[test]
    fn selected_record_set_projects_retained_draft_and_locks_while_busy() {
        let mut session = Session::new(snapshot());
        session
            .select(Selection::RecordSet("local".into()))
            .unwrap();
        session.edit("127.0.0.1 draft.test\n".into()).unwrap();

        let shown = super::document(&session, false, Language::English);
        assert_eq!(shown.title, "Local configuration");
        assert_eq!(shown.content, "127.0.0.1 draft.test\n");
        assert!(!shown.readonly);

        session.begin_refresh().unwrap();
        assert!(super::document(&session, false, Language::English).readonly);
    }

    #[test]
    fn invalid_import_projects_distinct_readonly_recovery_document() {
        let mut session = Session::new(snapshot());
        let command = session.begin_import("Imported".into()).unwrap();
        let request_id = session.active_request_id().unwrap();
        session.complete(
            request_id,
            Err(AppError::new("invalid_import", "invalid").with_draft("not valid hosts text")),
            None,
        );

        assert!(matches!(command.change, Change::ImportExternal { .. }));
        let shown = super::document(&session, true, Language::English);
        assert_eq!(shown.key, DocumentKey::ImportRecovery);
        assert_eq!(shown.title, "Invalid Import Source (Read-only Recovery)");
        assert_eq!(shown.content, "not valid hosts text");
        assert!(shown.readonly);
    }

    #[test]
    fn response_does_not_reset_undo_when_live_editor_already_matches_projection() {
        let stale_cache = record("committed before edit");
        let next = record("visible draft");
        assert!(!needs_reset(Some(&stale_cache), "visible draft", &next));
    }

    #[test]
    fn document_boundary_resets_even_when_text_is_identical() {
        let current = Document {
            key: DocumentKey::Current,
            title: "Current".into(),
            content: "same".into(),
            readonly: true,
        };
        let next = record("same");
        assert!(needs_reset(Some(&current), "same", &next));
    }

    #[test]
    fn changed_projected_text_resets_the_live_editor() {
        let current = record("old");
        let next = record("new");
        assert!(needs_reset(Some(&current), "old", &next));
    }

    #[test]
    fn chinese_projects_localized_system_and_builtin_set_titles() {
        let mut session = Session::new(snapshot());
        assert_eq!(
            super::document(&session, false, Language::Chinese).title,
            "系统 Hosts"
        );

        session
            .select(Selection::RecordSet("local".into()))
            .unwrap();
        assert_eq!(
            super::document(&session, false, Language::Chinese).title,
            "本机配置"
        );
    }
}
