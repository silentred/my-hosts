use std::sync::Arc;

use gpui_kit::component::{ActiveTheme as _, StyledExt as _, v_flex};
use gpui_kit::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, TestSupportExt as _, div, px, uniform_list,
};
use hosts_core::{
    Diagnostic, OriginIndex, ParsedLine, RecordSet, Snapshot, SyncStatus, merge_with_origins,
    origin_key, parse,
};

use crate::{language::Language, messages};

pub(crate) fn status_label(language: Language, status: &SyncStatus, stale: bool) -> &'static str {
    if stale {
        language.text(
            "Could not read System Hosts; showing the last snapshot",
            "系统 Hosts 读取失败，显示的是上一次快照",
        )
    } else {
        match status {
            SyncStatus::Synced => language.text("Synced", "已同步"),
            SyncStatus::ExternalChange => {
                language.text("External changes detected", "检测到外部修改")
            }
            SyncStatus::RecoveryRequired => language.text(
                "An unfinished transaction needs recovery",
                "需要恢复未完成事务",
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MappingRow {
    pub ip: String,
    pub hostname: String,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CurrentProjection {
    language: Language,
    pub rows: Arc<[MappingRow]>,
    pub diagnostics: Vec<Diagnostic>,
}

impl CurrentProjection {
    pub(crate) fn from_snapshot(snapshot: &Snapshot, language: Language) -> Self {
        let current = RecordSet {
            id: "__system_hosts__".into(),
            name: language.text("System Hosts", "系统 Hosts").into(),
            content: snapshot.current.clone(),
            enabled: true,
        };
        let parsed = match parse(&current) {
            Ok(parsed) => parsed,
            Err(diagnostics) => {
                return Self {
                    language,
                    rows: Arc::from([]),
                    diagnostics,
                };
            }
        };
        let sources = if snapshot.status == SyncStatus::Synced {
            merge_with_origins(&snapshot.config.sets)
                .map(|(_, origins)| origins)
                .unwrap_or_default()
        } else {
            OriginIndex::new()
        };
        let mut rows = Vec::new();
        for line in parsed.lines {
            let ParsedLine::Record(record) = line else {
                continue;
            };
            let ip = record.ip.to_string();
            for hostname in record.domains {
                let source = sources
                    .get(&origin_key(&hostname, record.ip.is_ipv6()))
                    .filter(|origin| origin.ip == ip)
                    .map(|origin| {
                        language
                            .set_name(&origin.set_id, &origin.set_name)
                            .to_owned()
                    })
                    .unwrap_or_else(|| language.text("System file", "系统文件").into());
                rows.push(MappingRow {
                    ip: ip.clone(),
                    hostname,
                    source,
                });
            }
        }

        Self {
            language,
            rows: rows.into(),
            diagnostics: Vec::new(),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(crate) fn filtered_len(&self, query: &str) -> usize {
        let query = normalized_query(query);
        self.rows
            .iter()
            .filter(|row| matches_query(row, &query))
            .count()
    }

    fn filtered_indices(&self, query: &str) -> Arc<[usize]> {
        let query = normalized_query(query);
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| matches_query(row, &query).then_some(index))
            .collect()
    }

    pub(crate) fn render_mapping_table(&self, query: &str, cx: &mut App) -> AnyElement {
        if !self.diagnostics.is_empty() {
            let language = self.language;
            return v_flex()
                .id("current-parse-errors")
                .role(Role::Alert)
                .aria_label(language.text("Could not parse System Hosts", "无法解析系统 Hosts"))
                .test_support()
                .flex_1()
                .overflow_y_scroll()
                .gap_2()
                .p_4()
                .rounded(cx.theme().radius)
                .bg(cx.theme().danger.opacity(0.12))
                .child(
                    div()
                        .font_semibold()
                        .child(language.text("Could not parse System Hosts", "无法解析系统 Hosts")),
                )
                .children(self.diagnostics.iter().map(|diagnostic| {
                    div().text_sm().child(match language {
                        Language::English => format!(
                            "Line {}: {}",
                            diagnostic.line,
                            messages::diagnostic_text(language, diagnostic)
                        ),
                        Language::Chinese => format!(
                            "第 {} 行：{}",
                            diagnostic.line,
                            messages::diagnostic_text(language, diagnostic)
                        ),
                    })
                }))
                .into_any_element();
        }

        let indices = self.filtered_indices(query);
        if indices.is_empty() {
            return v_flex()
                .id("current-empty")
                .test_support()
                .flex_1()
                .items_center()
                .justify_center()
                .text_color(cx.theme().muted_foreground)
                .child(if self.rows.is_empty() {
                    self.language
                        .text("System Hosts contains no mappings", "系统 Hosts 中没有映射")
                } else {
                    self.language.text("No matching mappings", "没有匹配的映射")
                })
                .into_any_element();
        }

        let border = cx.theme().border;
        let rows = self.rows.clone();
        let item_count = indices.len();
        v_flex()
            .id("current-mapping-table")
            .test_support()
            .flex_1()
            .overflow_x_hidden()
            .child(
                mapping_grid()
                    .border_b_1()
                    .border_color(border)
                    .bg(cx.theme().secondary)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(table_cell("current-header-0", "#", "#", 1))
                    .child(table_cell(
                        "current-header-1",
                        self.language.text("IP address", "IP 地址"),
                        self.language.text("IP address", "IP 地址"),
                        3,
                    ))
                    .child(table_cell(
                        "current-header-2",
                        self.language.text("Hostname", "主机名"),
                        self.language.text("Hostname", "主机名"),
                        5,
                    ))
                    .child(table_cell(
                        "current-header-3",
                        self.language.text("Source", "来源"),
                        self.language.text("Source", "来源"),
                        3,
                    )),
            )
            .child(
                uniform_list("current-mapping-rows", item_count, move |visible, _, cx| {
                    visible
                        .map(|visible_index| {
                            let row_index = indices[visible_index];
                            let row = &rows[row_index];
                            mapping_grid()
                                .id(("current-mapping", row_index))
                                .h(px(36.))
                                .flex_none()
                                .border_b_1()
                                .border_color(border)
                                .text_sm()
                                .font_family(cx.theme().mono_font_family.clone())
                                .child(table_cell(
                                    format!("current-cell-{row_index}-0"),
                                    (visible_index + 1).to_string(),
                                    (visible_index + 1).to_string(),
                                    1,
                                ))
                                .child(table_cell(
                                    format!("current-cell-{row_index}-1"),
                                    row.ip.clone(),
                                    row.ip.clone(),
                                    3,
                                ))
                                .child(table_cell(
                                    format!("current-cell-{row_index}-2"),
                                    row.hostname.clone(),
                                    row.hostname.clone(),
                                    5,
                                ))
                                .child(table_cell(
                                    format!("current-cell-{row_index}-3"),
                                    row.source.clone(),
                                    div()
                                        .font_family(cx.theme().font_family.clone())
                                        .child(row.source.clone()),
                                    3,
                                ))
                        })
                        .collect()
                })
                .flex_1(),
            )
            .into_any_element()
    }
}

fn normalized_query(query: &str) -> String {
    query.trim().to_ascii_lowercase()
}

fn matches_query(row: &MappingRow, query: &str) -> bool {
    query.is_empty()
        || row.ip.to_ascii_lowercase().contains(query)
        || row.hostname.to_ascii_lowercase().contains(query)
        || row.source.to_ascii_lowercase().contains(query)
}

fn mapping_grid() -> gpui_kit::Div {
    div().w_full().min_w_0().grid().grid_cols(12)
}

fn table_cell(
    id: impl Into<ElementId>,
    accessibility_label: impl Into<SharedString>,
    content: impl IntoElement,
    column_span: u16,
) -> impl IntoElement {
    div()
        .id(id)
        .aria_label(accessibility_label)
        .test_support()
        .min_w_0()
        .col_span(column_span)
        .px_3()
        .py_2()
        .truncate()
        .child(content)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui_kit::{
        AppContext as _, Bounds, Context, IntoElement, ParentElement, Point, Render, Styled,
        TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
        test::TestWindowExt as _,
    };
    use hosts_core::{Config, Origin, Override, Snapshot, SyncStatus};

    use super::{CurrentProjection, Language, MappingRow, status_label};

    struct TableHarness {
        projection: CurrentProjection,
        query: String,
    }

    impl Render for TableHarness {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .child(self.projection.render_mapping_table(&self.query, cx))
        }
    }

    fn snapshot(current: &str) -> Snapshot {
        Snapshot {
            config: Config {
                version: 1,
                revision: 0,
                sets: vec![
                    hosts_core::RecordSet {
                        id: "dev".into(),
                        name: "开发环境".into(),
                        content: "127.0.0.1 app.test alias.test\n".into(),
                        enabled: true,
                    },
                    hosts_core::RecordSet {
                        id: "later".into(),
                        name: "低优先级".into(),
                        content: "192.0.2.1 app.test\n".into(),
                        enabled: true,
                    },
                ],
                applied_digest: String::new(),
            },
            current: current.into(),
            status: SyncStatus::Synced,
            overrides: vec![Override {
                domain: "app.test".into(),
                winner: Origin {
                    set_id: "dev".into(),
                    set_name: "开发环境".into(),
                    line: 1,
                    ip: "127.0.0.1".into(),
                },
                loser: Origin {
                    set_id: "later".into(),
                    set_name: "低优先级".into(),
                    line: 1,
                    ip: "192.0.2.1".into(),
                },
            }],
            diagnostics: Vec::new(),
        }
    }

    #[test]
    fn current_rows_expand_hostnames_and_retain_source() {
        let projection = CurrentProjection::from_snapshot(
            &snapshot("127.0.0.1 app.test alias.test\n203.0.113.4 external.test\n"),
            Language::Chinese,
        );

        assert_eq!(projection.len(), 3);
        assert_eq!(projection.rows[0].source, "开发环境");
        assert_eq!(projection.rows[1].source, "开发环境");
        assert_eq!(projection.rows[2].source, "系统文件");
    }

    #[test]
    fn external_change_does_not_claim_configured_sources() {
        let mut snapshot = snapshot("127.0.0.1 app.test\n");
        snapshot.status = SyncStatus::ExternalChange;

        let projection = CurrentProjection::from_snapshot(&snapshot, Language::Chinese);

        assert_eq!(projection.rows[0].source, "系统文件");
    }

    #[test]
    fn filter_matches_ip_hostname_and_source_case_insensitively() {
        let projection = CurrentProjection::from_snapshot(
            &snapshot("127.0.0.1 app.test alias.test\n203.0.113.4 external.test\n"),
            Language::Chinese,
        );

        assert_eq!(projection.filtered_len("ALIAS"), 1);
        assert_eq!(projection.filtered_len("203.0"), 1);
        assert_eq!(projection.filtered_len("开发环境"), 2);
    }

    #[test]
    fn invalid_current_is_reported_instead_of_partially_projected() {
        let projection = CurrentProjection::from_snapshot(
            &snapshot("not-an-ip broken.test\n"),
            Language::Chinese,
        );

        assert!(projection.rows.is_empty());
        assert_eq!(projection.diagnostics[0].line, 1);
    }

    #[test]
    fn english_projection_localizes_builtin_and_system_sources() {
        let mut snapshot = snapshot("127.0.0.1 app.test alias.test\n203.0.113.4 external.test\n");
        snapshot.config.sets[0].id = "local".into();
        snapshot.config.sets[0].name = hosts_core::DEFAULT_RECORD_SET_NAME.into();
        let projection = CurrentProjection::from_snapshot(&snapshot, Language::English);

        assert_eq!(projection.rows[0].source, "Local configuration");
        assert_eq!(projection.rows[1].source, "Local configuration");
        assert_eq!(projection.rows[2].source, "System file");
        assert_eq!(
            status_label(Language::English, &SyncStatus::Synced, false),
            "Synced"
        );
        assert_eq!(
            status_label(Language::English, &SyncStatus::ExternalChange, false),
            "External changes detected"
        );
    }

    #[gpui_kit::test]
    fn native_header_and_virtual_rows_share_column_geometry(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for (language, labels) in [
            (Language::English, ["#", "IP address", "Hostname", "Source"]),
            (Language::Chinese, ["#", "IP 地址", "主机名", "来源"]),
        ] {
            let projection = CurrentProjection {
                language,
                rows: Arc::from([
                    MappingRow {
                        ip: "2001:db8:ffff:ffff:ffff:ffff:ffff:ffff".into(),
                        hostname: "a-very-long-hostname-that-must-be-clipped.example.test".into(),
                        source: "一个很长的记录集名称，用于验证内容不会撑开列".into(),
                    },
                    MappingRow {
                        ip: "192.0.2.42".into(),
                        hostname: "needle.filtered.example.test".into(),
                        source: "本机配置".into(),
                    },
                ]),
                diagnostics: Vec::new(),
            };

            for (width, query, row_index) in [
                (720., "", 0usize),
                (720., "needle", 1usize),
                (420., "", 0usize),
                (420., "needle", 1usize),
            ] {
                let window = cx.update(|cx| {
                    let (window, _) = gpui_kit::open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds {
                                origin: Point::default(),
                                size: size(px(width), px(260.)),
                            })),
                            ..Default::default()
                        },
                        cx,
                        |_, cx| {
                            cx.new(|_| TableHarness {
                                projection: projection.clone(),
                                query: query.into(),
                            })
                        },
                    )
                    .expect("open mapping table window");
                    window
                        .downcast::<gpui_kit::base::Root>()
                        .expect("base root")
                });

                cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.render_frame(cx);
                let table = window.find("current-mapping-table").bounds();
                for (column, label) in labels.iter().enumerate() {
                    let header_snapshot = window.find(format!("current-header-{column}"));
                    assert_eq!(header_snapshot.label(), Some(*label));
                    let header = header_snapshot.bounds();
                    let body = window
                        .find(format!("current-cell-{row_index}-{column}"))
                        .bounds();
                    assert_eq!(
                        header.origin.x, body.origin.x,
                        "{width}px query={query:?} column {column} left edge"
                    );
                    assert_eq!(
                        header.size.width, body.size.width,
                        "{width}px query={query:?} column {column} width"
                    );
                    assert!(header.right() <= table.right());
                    assert!(body.right() <= table.right());
                    eprintln!(
                        "table geometry width={width} query={query:?} column={column}: left={:?}, width={:?}",
                        header.origin.x, header.size.width
                    );
                }
            })
            .unwrap();
            }
        }
    }
}
