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
