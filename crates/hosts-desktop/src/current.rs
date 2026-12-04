use hosts_core::SyncStatus;

pub(crate) fn status_label(status: &SyncStatus, stale: bool) -> &'static str {
    if stale {
        "Current 读取失败，显示的是上一次快照"
    } else {
        match status {
            SyncStatus::Synced => "已同步",
            SyncStatus::ExternalChange => "检测到外部修改",
            SyncStatus::RecoveryRequired => "需要恢复未完成事务",
        }
    }
}
