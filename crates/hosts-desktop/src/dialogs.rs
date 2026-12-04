use hosts_ui::ConfirmationIntent;

pub(crate) struct DialogCopy {
    pub title: &'static str,
    pub message: &'static str,
    pub confirm: &'static str,
    pub secondary: Option<&'static str>,
    pub destructive: bool,
}

pub(crate) fn copy(intent: &ConfirmationIntent) -> DialogCopy {
    match intent {
        ConfirmationIntent::DirtySelection { .. } => DialogCopy {
            title: "切换前保存更改？",
            message: "当前 RecordSet 有未保存内容。可以保存、丢弃或继续编辑。",
            confirm: "保存",
            secondary: Some("丢弃"),
            destructive: false,
        },
        ConfirmationIntent::DirtyClose => DialogCopy {
            title: "退出前保存更改？",
            message: "应用内退出会等待保存完成；取消将返回编辑器。",
            confirm: "保存并退出",
            secondary: Some("丢弃并退出"),
            destructive: false,
        },
        ConfirmationIntent::Delete { .. } => DialogCopy {
            title: "删除 RecordSet？",
            message: "删除会重新计算优先级结果，并可能触发系统授权。",
            confirm: "删除",
            secondary: None,
            destructive: true,
        },
        ConfirmationIntent::EmptyOutput { .. } => DialogCopy {
            title: "确认清空托管映射？",
            message: "此操作会让托管 hosts 输出为空。确认后才会继续。",
            confirm: "确认应用空结果",
            secondary: None,
            destructive: true,
        },
    }
}
