use crate::language::Language;
use hosts_ui::ConfirmationIntent;

pub(crate) struct DialogCopy {
    pub title: &'static str,
    pub message: &'static str,
    pub confirm: &'static str,
    pub secondary: Option<&'static str>,
    pub destructive: bool,
}

pub(crate) fn copy(intent: &ConfirmationIntent, language: Language) -> DialogCopy {
    match intent {
        ConfirmationIntent::DirtySelection { .. } => DialogCopy {
            title: language.text("Save changes before switching?", "切换前保存更改？"),
            message: language.text(
                "The current record set has unsaved changes. Save, discard, or continue editing.",
                "当前记录集有未保存内容。可以保存、丢弃或继续编辑。",
            ),
            confirm: language.text("Save", "保存"),
            secondary: Some(language.text("Discard", "丢弃")),
            destructive: false,
        },
        ConfirmationIntent::DirtyClose => DialogCopy {
            title: language.text("Save changes before quitting?", "退出前保存更改？"),
            message: language.text(
                "My Hosts will wait for the save to finish before quitting. Cancel returns to the editor.",
                "应用内退出会等待保存完成；取消将返回编辑器。",
            ),
            confirm: language.text("Save and Quit", "保存并退出"),
            secondary: Some(language.text("Discard and Quit", "丢弃并退出")),
            destructive: false,
        },
        ConfirmationIntent::Delete { .. } => DialogCopy {
            title: language.text("Delete record set?", "删除记录集？"),
            message: language.text(
                "Deleting recalculates the priority result and may request system authorization.",
                "删除会重新计算优先级结果，并可能触发系统授权。",
            ),
            confirm: language.text("Delete", "删除"),
            secondary: None,
            destructive: true,
        },
        ConfirmationIntent::EmptyOutput { .. } => DialogCopy {
            title: language.text("Clear managed mappings?", "确认清空托管映射？"),
            message: language.text(
                "This makes the managed hosts output empty. The operation continues only after confirmation.",
                "此操作会让托管 hosts 输出为空。确认后才会继续。",
            ),
            confirm: language.text("Apply Empty Result", "确认应用空结果"),
            secondary: None,
            destructive: true,
        },
    }
}
