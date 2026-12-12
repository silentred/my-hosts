use super::*;
use gpui_kit::component::{
    Icon, IconName, Theme, ThemeMode, WindowExt as _,
    dialog::{DialogAction, DialogClose, DialogFooter},
};
use gpui_kit::rgb;
use hosts_core::SyncStatus;

use crate::{language::Language, messages};

pub(super) fn init(cx: &mut App) {
    gpui_kit::init(cx);
    Theme::change(ThemeMode::Light, None, cx);
    Theme::update(cx, |theme| {
        theme.background = rgb(0xfdfdfd).into();
        theme.foreground = rgb(0x24242d).into();
        theme.muted_foreground = rgb(0x696975).into();
        theme.border = rgb(0xe0dfe7).into();
        theme.sidebar = rgb(0xf4f3f7).into();
        theme.accent = rgb(0xe6e1f3).into();
        theme.accent_foreground = rgb(0x49367e).into();
        theme.sidebar_accent = theme.accent;
        theme.sidebar_accent_foreground = theme.accent_foreground;
        theme.sidebar_border = theme.border;
        theme.primary = rgb(0x6049af).into();
        theme.button_primary = theme.primary;
        theme.button_primary_hover = rgb(0x513d97).into();
        theme.button_primary_active = theme.button_primary_hover;
        theme.ring = theme.primary;
    });
}

#[derive(Clone)]
enum NameAction {
    Create,
    Rename(String),
    Import,
}

fn diagnostic_line(language: Language, diagnostic: &hosts_core::Diagnostic) -> String {
    let message = messages::diagnostic_text(language, diagnostic);
    match language {
        Language::English => format!("Line {}: {message}", diagnostic.line),
        Language::Chinese => format!("第 {} 行：{message}", diagnostic.line),
    }
}

fn error_with_code(language: Language, error: &AppError) -> String {
    format!("{}: {}", error.code, messages::error_text(language, error))
}

fn error_details(language: Language, error: &AppError) -> String {
    std::iter::once(error_with_code(language, error))
        .chain(
            error
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic_line(language, diagnostic)),
        )
        .collect::<Vec<_>>()
        .join("\n")
}

fn line_count(language: Language, count: usize) -> String {
    match language {
        Language::English if count == 1 => "1 line".into(),
        Language::English => format!("{count} lines"),
        Language::Chinese => format!("{count} 行"),
    }
}

fn mapping_count(language: Language, count: usize) -> String {
    match language {
        Language::English if count == 1 => "1 mapping".into(),
        Language::English => format!("{count} mappings"),
        Language::Chinese => format!("{count} 映射"),
    }
}

impl HostsDesktop {
    pub(super) fn open_create(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.name_dialog(NameAction::Create, "", window, cx);
    }

    fn name_dialog(
        &self,
        action: NameAction,
        initial: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let language = self.language;
        let (title, submit) = match &action {
            NameAction::Create => (
                language.text("New record set", "新建记录集"),
                language.text("Create", "创建"),
            ),
            NameAction::Rename(_) => (
                language.text("Rename record set", "重命名记录集"),
                language.text("Rename", "重命名"),
            ),
            NameAction::Import => (
                language.text(
                    "Import System Hosts as a record set",
                    "将系统 Hosts 导入为记录集",
                ),
                language.text("Import and apply", "导入并应用"),
            ),
        };
        let input = cx.new(|cx| {
            let mut field = InputState::new(window, cx)
                .placeholder(language.text("Record set name", "记录集名称"));
            field.set_value(initial.to_owned(), window, cx);
            field
        });
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let field = input.clone();
            let view = view.clone();
            let action = action.clone();
            dialog
                .title(title)
                .width(px(380.))
                .child(
                    Input::new(&input)
                        .id("set-name")
                        .aria_label(language.text("Record set name", "记录集名称")),
                )
                .when(matches!(action, NameAction::Import), |dialog| {
                    dialog.child(language.text(
                        "The imported content becomes the highest-priority record set and is merged with other enabled sets.",
                        "导入内容将作为最高优先级的记录集，与其他已启用的记录集合并。",
                    ))
                })
                .footer(
                    DialogFooter::new()
                        .gap_2()
                        .child(
                            DialogClose::new()
                                .child(Button::new("name-cancel").outline().label(
                                    language.text("Cancel", "取消"),
                                )),
                        )
                        .child(
                            DialogAction::new()
                                .child(Button::new("name-submit").primary().label(submit)),
                        ),
                )
                .on_ok(move |_, _, cx| {
                    let name = field.read(cx).value().trim().to_owned();
                    if name.is_empty() {
                        return false;
                    }
                    view.update(cx, |this, cx| {
                        let Some(session) = &mut this.session else {
                            return false;
                        };
                        let result = match &action {
                            NameAction::Create => return this.create_set(name, None, cx),
                            NameAction::Rename(id) => session.begin_rename(id.clone(), name),
                            NameAction::Import => session.begin_import(name),
                        };
                        let accepted = result.is_ok();
                        this.dispatch_result(result, cx);
                        accepted
                    })
                })
        });
    }

    fn refresh_button(&self, busy: bool, cx: &mut Context<Self>) -> Button {
        Button::new("refresh")
            .small()
            .outline()
            .icon(IconName::RefreshCw)
            .label(self.language.text("Refresh snapshot", "刷新快照"))
            .disabled(busy)
            .on_click(cx.listener(|this, _, _, cx| this.begin_refresh(cx)))
    }

    fn snapshot_summary(&self, session: &Session, count: usize, cx: &App) -> AnyElement {
        let snapshot = session.snapshot();
        let language = self.language;
        let status = current::status_label(language, &snapshot.status, session.is_current_stale());
        let detail = if session.is_current_stale() {
            language.text(
                "Refresh the snapshot before continuing.",
                "请刷新快照后再操作。",
            )
        } else {
            match snapshot.status {
                SyncStatus::Synced => language.text(
                    "The snapshot matches the last confirmed system file.",
                    "快照与上次确认的系统文件一致。",
                ),
                SyncStatus::ExternalChange => language.text(
                    "Import the current file as a record set, or reapply the enabled sets.",
                    "可将当前文件导入为记录集，或重新应用已启用的记录集。",
                ),
                SyncStatus::RecoveryRequired => language.text(
                    "A write is unfinished. Refresh the snapshot to check recovery.",
                    "存在未完成的写入。请刷新快照以检查恢复状态。",
                ),
            }
        };
        let enabled = snapshot
            .config
            .sets
            .iter()
            .filter(|set| set.enabled)
            .count();
        let warning = session.is_current_stale() || snapshot.status != SyncStatus::Synced;
        let enabled_count = match language {
            Language::English => format!("{enabled}/{} enabled", snapshot.config.sets.len()),
            Language::Chinese => format!("{enabled}/{} 已启用", snapshot.config.sets.len()),
        };
        let mapping_count = mapping_count(language, count);
        h_flex()
            .w_full()
            .flex_wrap()
            .flex_none()
            .gap_3()
            .py_3()
            .px_4()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(if warning {
                cx.theme().warning.opacity(0.12)
            } else {
                rgb(0xf4f1fa).into()
            })
            .child(
                v_flex()
                    .flex_1()
                    .child(div().font_semibold().child(status))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(detail),
                    ),
            )
            .child(div().text_sm().child(enabled_count))
            .child(div().font_semibold().child(mapping_count))
            .into_any_element()
    }

    fn snapshot_panel(&self, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let query = self.filter_state.read(cx).value().to_string();
        let mut caption = h_flex().justify_between().gap_2().child(
            div()
                .text_lg()
                .font_semibold()
                .child(self.language.text("Hosts snapshot", "Hosts 快照")),
        );
        let mut tabs = h_flex().gap_1().p_1().rounded_md().bg(cx.theme().sidebar);
        for (raw, id, label) in [
            (
                false,
                "mapping-tab",
                self.language.text("Mappings", "映射表"),
            ),
            (true, "raw-tab", self.language.text("Raw", "原文")),
        ] {
            tabs = tabs.child(
                Button::new(id)
                    .small()
                    .when(self.show_raw == raw, |b| b.outline())
                    .when(self.show_raw != raw, |b| b.ghost())
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.show_raw = raw;
                        cx.notify();
                    })),
            );
        }
        caption = caption.child(tabs);
        let mut panel = v_flex()
            .flex_1()
            .min_h_0()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .overflow_hidden();
        if self.show_raw {
            panel = panel.child(self.editor_panel(true));
        } else if let Some(mappings) = &self.mappings {
            panel =
                panel
                    .child(
                        h_flex()
                            .flex_none()
                            .px_3()
                            .py_1()
                            .gap_2()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                Icon::new(IconName::Search)
                                    .small()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .child(
                                Input::new(&self.filter_state)
                                    .id("hosts-filter")
                                    .aria_label(self.language.text(
                                        "Filter by IP address or hostname",
                                        "筛选 IP 或主机名",
                                    ))
                                    .bordered(false),
                            ),
                    )
                    .child(mappings.render_mapping_table(&query, cx));
        }
        let count = if self.show_raw {
            let lines = self
                .rendered_document
                .as_ref()
                .map_or(0, |doc| doc.content.lines().count());
            line_count(self.language, lines)
        } else {
            let count = self.mappings.as_ref().map_or(0, |m| m.filtered_len(&query));
            mapping_count(self.language, count)
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(caption)
            .child(panel.child(self.panel_footer(
                count,
                self.language.text("Read only", "只读"),
                cx,
            )))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("import")
                            .small()
                            .ghost()
                            .label(self.language.text("Import as record set", "导入为记录集"))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let initial = this.language.text("System import", "系统导入");
                                this.name_dialog(NameAction::Import, initial, window, cx)
                            })),
                    )
                    .child(
                        Button::new("reapply")
                            .small()
                            .ghost()
                            .label(self.language.text("Reapply", "重新应用"))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.reapply(cx))),
                    ),
            )
            .into_any_element()
    }

    fn editor_panel(&self, readonly: bool) -> AnyElement {
        div()
            .flex_1()
            .min_h_0()
            .child(
                Editor::new(&self.editor_state)
                    .aria_label(self.language.text("Hosts content", "Hosts 内容"))
                    .bordered(false)
                    .h(relative(1.))
                    .readonly(readonly),
            )
            .into_any_element()
    }

    fn panel_footer(&self, count: String, status: &'static str, cx: &App) -> AnyElement {
        h_flex()
            .flex_none()
            .border_t_1()
            .border_color(cx.theme().border)
            .px_3()
            .py_2()
            .justify_between()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(count)
            .child(status)
            .into_any_element()
    }

    fn record_panel(
        &self,
        session: &Session,
        key: &editor::DocumentKey,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut caption = h_flex().flex_wrap().gap_2().child(
            div()
                .flex_1()
                .text_lg()
                .font_semibold()
                .child(self.language.text("Hosts editor", "Hosts 编辑器")),
        );
        let mut status = self.language.text("Read only", "只读");
        let mut lines = session.import_draft().unwrap_or("").lines().count();
        if let editor::DocumentKey::RecordSet(id) = key
            && let Some(set) = session.snapshot().config.sets.iter().find(|s| &s.id == id)
        {
            lines = session.draft(id).unwrap_or(&set.content).lines().count();
            status = if session.is_dirty(id) {
                self.language.text("Unsaved changes", "有未保存的更改")
            } else {
                self.language.text("Saved", "已保存")
            };
            let id = set.id.clone();
            let name = set.name.clone();
            let delete_id = id.clone();
            let busy = session.is_busy();
            caption = caption
                .child(
                    Button::new("rename")
                        .small()
                        .ghost()
                        .label(self.language.text("Rename", "重命名"))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.name_dialog(NameAction::Rename(id.clone()), &name, window, cx)
                        })),
                )
                .child(
                    Button::new("delete-set")
                        .small()
                        .ghost()
                        .label(self.language.text("Delete", "删除"))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.request_delete(delete_id.clone(), cx)
                        })),
                );
        }
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(caption)
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .overflow_hidden()
                    .child(self.editor_panel(self.show_import_recovery || session.is_busy()))
                    .child(self.panel_footer(line_count(self.language, lines), status, cx)),
            )
            .into_any_element()
    }

    fn diagnostics(
        &self,
        session: &Session,
        key: &editor::DocumentKey,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let error = self.ui_error.as_ref().or_else(|| session.last_error());
        let language = self.language;
        let diagnostics = session
            .snapshot()
            .diagnostics
            .iter()
            .filter(|d| matches!(key, editor::DocumentKey::RecordSet(id) if id == &d.set_id));
        if error.is_none()
            && diagnostics.clone().next().is_none()
            && session.snapshot().overrides.is_empty()
        {
            return None;
        }
        Some(
            v_flex()
                .id("diagnostics-scroll")
                .max_h(px(110.))
                .overflow_y_scroll()
                .gap_1()
                .text_sm()
                .when_some(error, |panel, error| {
                    let error_message = error_details(language, error);
                    let copy_tooltip = language.text("Copy error details", "复制错误详情");
                    panel.child(
                        v_flex()
                            .id("error-panel")
                            .role(Role::Alert)
                            .aria_label(error_message.clone())
                            .test_support()
                            .p_2()
                            .rounded_md()
                            .bg(cx.theme().danger.opacity(0.12))
                            .child(
                                h_flex()
                                    .items_start()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("error-details")
                                            .test_support()
                                            .flex_1()
                                            .min_w_0()
                                            .child(SelectableText::new(
                                                "error-details-text",
                                                error_message.clone(),
                                            )),
                                    )
                                    .child(
                                        Button::new("copy-error")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Copy)
                                            .accessibility_label(copy_tooltip)
                                            .tooltip(copy_tooltip)
                                            .on_click(cx.listener(move |_, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    error_message.clone(),
                                                ));
                                            })),
                                    ),
                            ),
                    )
                })
                .children(diagnostics.map(|d| div().child(diagnostic_line(language, d))))
                .children(session.snapshot().overrides.iter().map(|item| {
                    let winner = language.set_name(&item.winner.set_id, &item.winner.set_name);
                    let loser = language.set_name(&item.loser.set_id, &item.loser.set_name);
                    div().child(match language {
                        Language::English => format!(
                            "Override {}: {} line {} ({}) takes priority over {} line {} ({})",
                            item.domain,
                            winner,
                            item.winner.line,
                            item.winner.ip,
                            loser,
                            item.loser.line,
                            item.loser.ip
                        ),
                        Language::Chinese => format!(
                            "覆盖 {}：{} 第 {} 行 ({}) 优先于 {} 第 {} 行 ({})",
                            item.domain,
                            winner,
                            item.winner.line,
                            item.winner.ip,
                            loser,
                            item.loser.line,
                            item.loser.ip
                        ),
                    })
                }))
                .into_any_element(),
        )
    }

    pub(super) fn render_content(&self, cx: &mut Context<Self>) -> AnyElement {
        let (Some(session), Some(document)) = (&self.session, &self.rendered_document) else {
            return v_flex()
                .flex_1()
                .p_6()
                .child(
                    self.startup_error
                        .as_ref()
                        .map(|error| error_with_code(self.language, error))
                        .unwrap_or_else(|| {
                            self.language
                                .text("Reading System Hosts…", "正在读取系统 Hosts…")
                                .into()
                        }),
                )
                .into_any_element();
        };
        let system = document.key == editor::DocumentKey::Current;
        let set = match &document.key {
            editor::DocumentKey::RecordSet(id) => {
                session.snapshot().config.sets.iter().find(|s| &s.id == id)
            }
            _ => None,
        };
        let busy = session.is_busy();
        let display_title = set
            .map(|set| self.language.set_name(&set.id, &set.name))
            .unwrap_or(&document.title)
            .to_owned();
        let mut title = h_flex().gap_2().min_w_0().flex_1().child(
            div()
                .min_w_0()
                .truncate()
                .font_semibold()
                .text_size(px(if system { 38. } else { 30. }))
                .child(display_title.clone()),
        );
        if let Some(set) = set {
            let label = if set.enabled {
                self.language.text("Enabled", "已启用")
            } else {
                self.language.text("Disabled", "已停用")
            };
            title = title.child(
                div()
                    .id("set-status")
                    .aria_label(label)
                    .test_support()
                    .flex_none()
                    .px_2()
                    .py(px(2.))
                    .rounded_md()
                    .text_xs()
                    .bg(rgb(if set.enabled { 0xe6f3ea } else { 0xeeedf1 }))
                    .text_color(rgb(if set.enabled { 0x296447 } else { 0x625e68 }))
                    .child(label),
            );
        }
        let mut controls = h_flex().gap_2();
        if system {
            controls = controls
                .child(
                    Button::new("reveal-hosts")
                        .small()
                        .outline()
                        .icon(IconName::FolderOpen)
                        .label(self.language.text("Open file location", "打开文件位置"))
                        .disabled(self.target_path.is_none())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(path) = &this.target_path {
                                cx.reveal_path(path);
                            }
                        })),
                )
                .child(self.refresh_button(busy, cx));
        } else if self.show_import_recovery {
            controls = controls.child(
                Button::new("recover-import")
                    .small()
                    .primary()
                    .label(
                        self.language
                            .text("Convert to editable record set", "转为可编辑记录集"),
                    )
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.create_recovery_draft(cx))),
            );
        } else {
            controls = controls.child(
                Button::new("save")
                    .small()
                    .primary()
                    .label(self.language.text("Save changes", "保存更改"))
                    .disabled(!state::can_save(session, false))
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            );
        }
        let subtitle = match set {
            Some(s) if s.enabled => self.language.text(
                "Saving merges and applies this set to System Hosts.",
                "保存后将合并并应用到系统 Hosts。",
            ),
            Some(_) => self.language.text(
                "Saved content remains only in this record set.",
                "保存的内容仅保留在此记录集中。",
            ),
            None if system => self.language.text(
                "A read-only snapshot of the system hosts file.",
                "系统 hosts 文件的只读快照。",
            ),
            None => self.language.text(
                "Convert the imported source to an editable record set before fixing it.",
                "请将导入原文转为可编辑记录集后修正。",
            ),
        };
        let status = current::status_label(
            self.language,
            &session.snapshot().status,
            session.is_current_stale(),
        );
        let mut body = v_flex().flex_1().min_h_0().px_6().py_4().gap_3().child(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(cx.theme().primary)
                        .child(if system {
                            self.language.text("SYSTEM HOSTS", "系统 HOSTS")
                        } else {
                            self.language.text("RECORD SET", "记录集")
                        }),
                )
                .child(h_flex().gap_2().child(title).child(controls))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(subtitle),
                ),
        );
        if system {
            body = body
                .child(self.snapshot_summary(
                    session,
                    self.mappings.as_ref().map_or(0, |m| m.len()),
                    cx,
                ))
                .child(self.snapshot_panel(busy, cx));
        } else {
            body = body.child(self.record_panel(session, &document.key, cx));
        }
        let path = self
            .target_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                h_flex()
                    .h(px(48.))
                    .flex_none()
                    .px_6()
                    .gap_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.language.text("Workspace", "工作区"))
                    .child("/")
                    .child(
                        div()
                            .truncate()
                            .text_color(cx.theme().foreground)
                            .child(display_title),
                    ),
            )
            .child(body.children(self.diagnostics(session, &document.key, cx)))
            .child(
                h_flex()
                    .flex_none()
                    .px_4()
                    .py_2()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(div().size(px(7.)).rounded_full().bg(
                        if busy
                            || session.is_current_stale()
                            || session.snapshot().status != SyncStatus::Synced
                        {
                            cx.theme().warning
                        } else {
                            cx.theme().success
                        },
                    ))
                    .child(if busy {
                        self.language
                            .text("Waiting for a background operation…", "正在等待后台操作…")
                    } else {
                        status
                    })
                    .when(!system, |bar| {
                        bar.child(
                            Button::new("refresh")
                                .xsmall()
                                .ghost()
                                .icon(IconName::RefreshCw)
                                .accessibility_label(
                                    self.language.text("Refresh snapshot", "刷新快照"),
                                )
                                .tooltip(self.language.text("Refresh snapshot", "刷新快照"))
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| this.begin_refresh(cx))),
                        )
                    })
                    .child(div().flex_1())
                    .child(div().truncate().child(path)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod localization_tests {
    use hosts_core::{AppError, Diagnostic};

    use super::{Language, error_details, error_with_code, line_count, mapping_count};

    #[test]
    fn english_counts_use_singular_and_plural_grammar() {
        assert_eq!(line_count(Language::English, 1), "1 line");
        assert_eq!(line_count(Language::English, 2), "2 lines");
        assert_eq!(mapping_count(Language::English, 1), "1 mapping");
        assert_eq!(mapping_count(Language::English, 2), "2 mappings");
    }

    #[test]
    fn localized_error_keeps_support_code() {
        let error = AppError::new("authorization_cancelled", "cancelled");
        assert_eq!(
            error_with_code(Language::English, &error),
            "authorization_cancelled: System authorization was cancelled. Your draft was kept."
        );
    }

    #[test]
    fn error_details_include_diagnostics_and_preserve_raw_text() {
        let error = AppError::with_diagnostics(
            "unsafe_helper",
            "failed <safety> & path",
            vec![Diagnostic {
                set_id: "local".into(),
                line: 3,
                message: "bad <entry>".into(),
            }],
        );
        let details = error_details(Language::English, &error);

        assert!(details.starts_with("unsafe_helper:"));
        assert!(details.contains("Line 3:"));
        assert!(details.contains("bad <entry>"));
        assert!(details.contains("failed <safety> & path"));
    }
}
