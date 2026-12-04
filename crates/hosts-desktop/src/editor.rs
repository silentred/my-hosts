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

pub(crate) fn document(session: &Session, show_import_recovery: bool) -> Document {
    if show_import_recovery {
        if let Some(content) = session.import_draft() {
            return Document {
                key: DocumentKey::ImportRecovery,
                title: "无效导入原文（只读恢复）".into(),
                content: content.into(),
                readonly: true,
            };
        }
    }

    match session.selection() {
        Selection::Current => Document {
            key: DocumentKey::Current,
            title: "Current".into(),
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
                    title: "Current".into(),
                    content: session.snapshot().current.clone(),
                    readonly: true,
                };
            };
            Document {
                key: DocumentKey::RecordSet(id.clone()),
                title: set.name.clone(),
                content: session.draft(id).unwrap_or(&set.content).into(),
                readonly: session.is_busy(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Document, DocumentKey, needs_reset};

    fn record(content: &str) -> Document {
        Document {
            key: DocumentKey::RecordSet("a".into()),
            title: "A".into(),
            content: content.into(),
            readonly: false,
        }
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
}
