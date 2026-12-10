use hosts_core::{AppError, Diagnostic};

use crate::language::Language;

pub(crate) fn error_text(language: Language, error: &AppError) -> String {
    let detail = without_code_prefix(error);
    let Some((english, chinese, keep_detail)) = error_summary(&error.code) else {
        return detail.to_owned();
    };
    let summary = language.text(english, chinese);
    if !keep_detail || detail.is_empty() || detail == summary {
        return summary.to_owned();
    }

    format!(
        "{summary}\n{} {detail}",
        language.text("Details:", "详细信息：")
    )
}

pub(crate) fn diagnostic_text(language: Language, diagnostic: &Diagnostic) -> String {
    match diagnostic.message.as_str() {
        "NUL bytes are not allowed in hosts content" => language
            .text(
                "NUL bytes are not allowed in hosts content",
                "Hosts 内容中不能包含 NUL 字节",
            )
            .to_owned(),
        "expected a valid IP address (IPv4 or IPv6)" => language
            .text(
                "Expected a valid IPv4 or IPv6 address",
                "请输入有效的 IPv4 或 IPv6 地址",
            )
            .to_owned(),
        "expected at least one hostname after the IP address" => language
            .text(
                "Add at least one hostname after the IP address",
                "请在 IP 地址后添加至少一个主机名",
            )
            .to_owned(),
        "expected an ASCII hostname; enter international names in Punycode form" => language
            .text(
                "Use an ASCII hostname; enter international names in Punycode form",
                "主机名必须使用 ASCII 字符；国际化域名请使用 Punycode 格式",
            )
            .to_owned(),
        "hostname must not exceed 253 bytes" => language
            .text(
                "The hostname must not exceed 253 bytes",
                "主机名不能超过 253 字节",
            )
            .to_owned(),
        "hostname labels must not exceed 63 bytes" => language
            .text(
                "Each hostname label must not exceed 63 bytes",
                "主机名中的每一段不能超过 63 字节",
            )
            .to_owned(),
        "expected an ASCII hostname using letters, digits, hyphens, underscores, and dots" =>
            language
                .text(
                    "Use an ASCII hostname containing letters, digits, hyphens, underscores, and dots",
                    "主机名只能包含 ASCII 字母、数字、连字符、下划线和点",
                )
                .to_owned(),
        _ => diagnostic.message.clone(),
    }
}

fn without_code_prefix(error: &AppError) -> &str {
    let message = error.message.trim();
    message
        .strip_prefix(&error.code)
        .and_then(|rest| rest.strip_prefix(':'))
        .map(str::trim)
        .unwrap_or(message)
}

fn error_summary(code: &str) -> Option<(&'static str, &'static str, bool)> {
    let value = match code {
        "invalid_hosts" | "invalid_import" => (
            "Some hosts entries are invalid. Review the numbered errors and correct those lines.",
            "部分 Hosts 条目无效，请查看带行号的错误并修正对应内容。",
            false,
        ),
        "invalid_hosts_encoding" => (
            "The hosts file is not valid UTF-8 and cannot be edited safely.",
            "Hosts 文件不是有效的 UTF-8 编码，无法安全编辑。",
            true,
        ),
        "invalid_name" => (
            "Enter a name for the record set.",
            "请输入记录集名称。",
            false,
        ),
        "record_set_not_found" => (
            "The record set no longer exists. Refresh and try again.",
            "该记录集已不存在，请刷新后重试。",
            true,
        ),
        "invalid_reorder" => (
            "The record-set order changed. Refresh and reorder again.",
            "记录集顺序已发生变化，请刷新后重新排序。",
            false,
        ),
        "stale_revision" => (
            "The configuration changed after this view was loaded. Refresh and try again.",
            "配置在当前页面加载后已发生变化，请刷新后重试。",
            true,
        ),
        "revision_overflow" => (
            "The configuration can no longer be updated.",
            "配置版本已达到上限，无法继续更新。",
            false,
        ),
        "external_change" | "hosts_changed" | "digest_conflict" => (
            "The system hosts file changed outside My Hosts. Refresh before applying changes.",
            "系统 Hosts 文件已被其他程序修改，请先刷新再应用更改。",
            false,
        ),
        "recovery_required" => (
            "A previous hosts update needs recovery before another change can be applied.",
            "上一次 Hosts 更新需要先完成恢复，之后才能应用新的更改。",
            true,
        ),
        "empty_confirmation_required" => (
            "This change would remove every hosts mapping and needs confirmation.",
            "此更改会移除所有 Hosts 映射，需要再次确认。",
            false,
        ),
        "read_only" => (
            "The system Hosts snapshot is read-only.",
            "系统 Hosts 快照为只读内容。",
            false,
        ),
        "no_draft" => (
            "There are no unsaved changes to save.",
            "当前没有需要保存的更改。",
            false,
        ),
        "dirty_confirmation_required" => (
            "Save or discard the current changes before leaving this record set.",
            "离开此记录集前，请保存或放弃当前更改。",
            false,
        ),
        "confirmation_not_pending" => (
            "This confirmation is no longer active.",
            "此确认操作已失效。",
            false,
        ),
        "request_in_progress" => (
            "Another operation is still in progress.",
            "另一项操作仍在进行中。",
            false,
        ),
        "request_not_active" => (
            "The operation is no longer active. Try again.",
            "此操作已失效，请重试。",
            false,
        ),
        "not_ready" => (
            "My Hosts is still loading. Try again in a moment.",
            "My Hosts 仍在加载，请稍后重试。",
            false,
        ),
        "language_save_failed" => (
            "The language changed for this session, but the preference could not be saved.",
            "本次运行已切换语言，但无法保存语言偏好。",
            true,
        ),
        "authorization_cancelled" => (
            "System authorization was cancelled. Your draft was kept.",
            "系统授权已取消，草稿仍然保留。",
            false,
        ),
        "authorization_timeout" => (
            "System authorization timed out. Try again.",
            "系统授权已超时，请重试。",
            false,
        ),
        "authorization_unavailable" => (
            "System authorization is unavailable on this machine.",
            "此设备当前无法进行系统授权。",
            true,
        ),
        "authorization_failed" | "elevation_check_failed" | "not_elevated" => (
            "System authorization failed. No successful update was recorded.",
            "系统授权失败，未记录成功的更新。",
            true,
        ),
        "helper_not_installed" | "helper_path_failed" | "invalid_installation" => (
            "My Hosts is not installed in the protected system location required for updates.",
            "My Hosts 未安装在系统更新所需的受保护位置。",
            true,
        ),
        "helper_changed" | "invalid_helper" | "unsafe_helper" => (
            "The protected My Hosts executable failed its safety check.",
            "受保护的 My Hosts 可执行文件未通过安全检查。",
            true,
        ),
        "helper_failed" | "helper_wait_failed" | "helper_wait_uncertain" => (
            "The authorized update process did not complete normally.",
            "授权更新进程未正常完成。",
            true,
        ),
        "session_lost" | "session_eof" => (
            "The authorized session disconnected. Retry the operation to authorize again.",
            "授权会话已断开，请重试操作并重新授权。",
            true,
        ),
        "session_timeout" => (
            "The authorized session timed out. Retry the operation.",
            "授权会话已超时，请重试操作。",
            true,
        ),
        "session_auth_failed" | "session_protocol_error" | "session_io_failed" => (
            "The authorized session could not communicate securely.",
            "授权会话无法安全通信。",
            true,
        ),
        "worker_timeout" => (
            "The background service took too long to respond.",
            "后台服务响应超时。",
            false,
        ),
        "worker_stopped" | "worker_panicked" => (
            "The background service stopped. Restart My Hosts and try again.",
            "后台服务已停止，请重启 My Hosts 后重试。",
            false,
        ),
        "store_in_use" => (
            "Another My Hosts window is already using this configuration.",
            "另一个 My Hosts 窗口正在使用此配置。",
            true,
        ),
        "invalid_config"
        | "unsupported_config_version"
        | "invalid_config_id"
        | "duplicate_config_id"
        | "missing_config" => (
            "The saved My Hosts configuration is invalid or incompatible.",
            "已保存的 My Hosts 配置无效或不兼容。",
            true,
        ),
        "invalid_pending" => (
            "The saved recovery transaction is invalid and cannot be resumed safely.",
            "已保存的恢复事务无效，无法安全继续。",
            true,
        ),
        "store_open_failed"
        | "store_read_failed"
        | "store_lock_failed"
        | "store_serialize_failed"
        | "store_write_failed"
        | "store_sync_failed"
        | "app_data_path_failed" => (
            "My Hosts could not access its local configuration data.",
            "My Hosts 无法访问本地配置数据。",
            true,
        ),
        "unsafe_store_path" | "store_privacy_failed" | "store_privacy_unsupported" => (
            "The local configuration location does not meet privacy requirements.",
            "本地配置位置不符合隐私保护要求。",
            true,
        ),
        "hosts_path_error" => (
            "The system hosts file location could not be resolved.",
            "无法确定系统 Hosts 文件的位置。",
            true,
        ),
        "hosts_read_failed" => (
            "The system Hosts file could not be read.",
            "无法读取系统 Hosts 文件。",
            true,
        ),
        "hosts_write_failed" | "replace_failed" => (
            "The system hosts file could not be updated.",
            "无法更新系统 Hosts 文件。",
            true,
        ),
        "apply_outcome_uncertain" | "replace_uncertain" => (
            "The update result is uncertain. Refresh before making another change.",
            "无法确定更新结果，请先刷新再进行其他更改。",
            true,
        ),
        "apply_readback_mismatch" | "digest_mismatch" => (
            "The updated hosts file did not match the expected content. Refresh before continuing.",
            "更新后的 Hosts 文件与预期内容不一致，请刷新后继续。",
            true,
        ),
        "hosts_too_large" | "request_too_large" | "session_frame_too_large" => (
            "The content is too large to process safely.",
            "内容过大，无法安全处理。",
            true,
        ),
        "unsafe_target" | "immutable_target" | "unsafe_backup" | "unsafe_lock" => (
            "The hosts file or its protected support files failed a safety check.",
            "Hosts 文件或其受保护的辅助文件未通过安全检查。",
            true,
        ),
        "metadata_failed" => (
            "The hosts file metadata could not be preserved.",
            "无法保留 Hosts 文件的元数据。",
            true,
        ),
        "request_create_failed"
        | "request_read_failed"
        | "invalid_request"
        | "invalid_request_path"
        | "unsafe_request"
        | "invalid_bootstrap" => (
            "The authorized update request could not be prepared safely.",
            "无法安全准备授权更新请求。",
            true,
        ),
        "unsupported_platform" => (
            "This operating system is not supported.",
            "当前操作系统不受支持。",
            true,
        ),
        "random_failed" => (
            "Secure session data could not be generated.",
            "无法生成安全会话数据。",
            true,
        ),
        "invalid_fixture_root"
        | "unsafe_fixture_root"
        | "invalid_fixture_current"
        | "unsafe_fixture_current"
        | "fixture_startup_failed"
        | "fixture_apply_failed"
        | "fixture_required" => (
            "The isolated test workspace could not be used.",
            "无法使用隔离测试工作区。",
            true,
        ),
        "import_draft_missing" => (
            "The imported draft is no longer available.",
            "导入草稿已不可用。",
            false,
        ),
        _ => return None,
    };
    Some(value)
}

#[cfg(test)]
mod tests {
    use hosts_core::{AppError, Diagnostic};

    use super::{diagnostic_text, error_text};
    use crate::language::Language;

    #[test]
    fn stable_error_uses_localized_action_without_unhelpful_raw_copy() {
        let error = AppError::new("authorization_cancelled", "cancelled");

        assert_eq!(
            error_text(Language::Chinese, &error),
            "系统授权已取消，草稿仍然保留。"
        );
        assert_eq!(
            error_text(Language::English, &error),
            "System authorization was cancelled. Your draft was kept."
        );
    }

    #[test]
    fn dynamic_details_and_support_code_remain_separate() {
        let error = AppError::new(
            "stale_revision",
            "stale_revision: configuration revision 3 is stale; current revision is 7",
        );
        let text = error_text(Language::Chinese, &error);

        assert!(text.contains("配置在当前页面加载后已发生变化"));
        assert!(text.contains("revision 3"));
        assert!(text.contains("revision is 7"));
        assert!(!text.contains("stale_revision:"));
    }

    #[test]
    fn unknown_error_preserves_original_detail_without_duplicate_code() {
        let error = AppError::new("future_error", "future_error: useful new detail");

        assert_eq!(error_text(Language::English, &error), "useful new detail");
    }

    #[test]
    fn language_preference_failure_follows_the_current_language_and_keeps_os_detail() {
        let error = AppError::new(
            "language_save_failed",
            "/Users/alice/preferences/language: permission denied",
        );

        let chinese = error_text(Language::Chinese, &error);
        assert!(chinese.starts_with("本次运行已切换语言"));
        assert!(chinese.contains("permission denied"));

        let english = error_text(Language::English, &error);
        assert!(english.starts_with("The language changed for this session"));
        assert!(english.contains("permission denied"));
    }

    #[test]
    fn parser_diagnostics_are_localized_and_unknown_messages_are_preserved() {
        let diagnostic = Diagnostic {
            set_id: "local".into(),
            line: 4,
            message: "expected at least one hostname after the IP address".into(),
        };
        assert_eq!(
            diagnostic_text(Language::Chinese, &diagnostic),
            "请在 IP 地址后添加至少一个主机名"
        );

        let future = Diagnostic {
            message: "future parser detail".into(),
            ..diagnostic
        };
        assert_eq!(
            diagnostic_text(Language::Chinese, &future),
            "future parser detail"
        );
    }
}
