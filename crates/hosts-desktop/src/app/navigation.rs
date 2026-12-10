use super::*;
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::{Icon, IconName, select::Select};
use std::sync::Arc;

const SIDEBAR_WIDTH: f32 = 246.;

impl HostsDesktop {
    fn render_brand_header(&self, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .px_2()
            .pb_4()
            .gap_2()
            .child(
                div()
                    .size(px(34.))
                    .flex_none()
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().sidebar_primary)
                    .text_color(cx.theme().sidebar_primary_foreground)
                    .font_semibold()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child("/h"),
            )
            .child(div().text_lg().font_semibold().child("My Hosts"))
            .into_any_element()
    }

    fn render_sidebar_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .flex_none()
            .px_2()
            .pt_2()
            .border_t_1()
            .border_color(cx.theme().sidebar_border)
            .justify_between()
            .child(
                div().w(px(90.)).h(px(28.)).flex_none().child(
                    Select::new(&self.language_select)
                        .id("switch-language")
                        .accessibility_label(self.language.text("Interface language", "界面语言"))
                        .small(),
                ),
            )
            .when(self.session.is_some(), |footer| {
                footer.child(
                    Button::new("quit")
                        .xsmall()
                        .ghost()
                        .label(self.language.text("Quit", "退出"))
                        .on_click(cx.listener(|this, _, _, cx| this.request_quit(cx))),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(session) = &self.session else {
            return v_flex()
                .w(px(SIDEBAR_WIDTH))
                .min_w(px(SIDEBAR_WIDTH))
                .h_full()
                .px_2()
                .py_3()
                .bg(cx.theme().sidebar)
                .text_color(cx.theme().sidebar_foreground)
                .border_r_1()
                .border_color(cx.theme().sidebar_border)
                .child(self.render_brand_header(cx))
                .child(
                    div()
                        .flex_1()
                        .px_2()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            self.language
                                .text("Loading System Hosts…", "正在读取系统 Hosts…"),
                        ),
                )
                .child(self.render_sidebar_footer(cx))
                .into_any_element();
        };

        let language = self.language;
        let busy = session.is_busy();
        let current_selected = matches!(session.selection(), Selection::Current);
        let ids = Arc::new(
            session
                .snapshot()
                .config
                .sets
                .iter()
                .map(|set| set.id.clone())
                .collect::<Vec<_>>(),
        );
        let rows = session
            .snapshot()
            .config
            .sets
            .iter()
            .enumerate()
            .map(|(index, set)| {
                let display_name = language.set_name(&set.id, &set.name).to_owned();
                let id = set.id.clone();
                let select_id = id.clone();
                let toggle_id = id.clone();
                let drop_target = id.clone();
                let selected =
                    matches!(session.selection(), Selection::RecordSet(value) if value == &id);
                let drag = sidebar::DraggedSet {
                    id: id.clone(),
                    name: display_name.clone().into(),
                };
                let ids = ids.clone();

                div()
                    .id(("record-set", index))
                    .role(Role::ListItem)
                    .accessibility_id(format!("record-set-{}", set.id))
                    .aria_label(display_name.clone())
                    .test_support()
                    .relative()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_2()
                    .rounded(cx.theme().radius)
                    .when(selected, |row| {
                        row.bg(cx.theme().sidebar_accent)
                            .text_color(cx.theme().sidebar_accent_foreground)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select(Selection::RecordSet(select_id.clone()), window, cx)
                    }))
                    .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                    .on_drop(cx.listener(move |this, drag: &sidebar::DraggedSet, _, cx| {
                        if let Some(reordered) =
                            ordering::move_before(ids.as_ref(), &drag.id, &drop_target)
                        {
                            this.reorder(reordered, cx);
                        }
                    }))
                    .child(
                        div()
                            .w(px(22.))
                            .flex_none()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{:02}", index + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .overflow_x_hidden()
                            .text_sm()
                            .child(display_name.clone()),
                    )
                    .child(
                        Switch::new(("enabled", index))
                            .accessibility_label(
                                if language == crate::language::Language::English {
                                    format!("Enable {display_name}")
                                } else {
                                    format!("启用{display_name}")
                                },
                            )
                            .checked(set.enabled)
                            .disabled(busy)
                            .on_change(cx.listener(move |this, checked: &bool, _, cx| {
                                this.toggle(toggle_id.clone(), *checked, cx)
                            })),
                    )
            })
            .collect::<Vec<_>>();
        let terminal_ids = ids;

        v_flex()
            .w(px(SIDEBAR_WIDTH))
            .min_w(px(SIDEBAR_WIDTH))
            .h_full()
            .px_2()
            .py_3()
            .bg(cx.theme().sidebar)
            .text_color(cx.theme().sidebar_foreground)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .child(self.render_brand_header(cx))
            .child(
                div()
                    .px_2()
                    .pb_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(language.text("Workspace", "工作区")),
            )
            .child(
                div()
                    .id("current-row")
                    .role(Role::ListItem)
                    .accessibility_id("current-row")
                    .aria_label(language.text("System Hosts", "系统 Hosts"))
                    .test_support()
                    .mx_1()
                    .px_2()
                    .py_2()
                    .rounded(cx.theme().radius)
                    .when(current_selected, |row| {
                        row.bg(cx.theme().sidebar_accent)
                            .text_color(cx.theme().sidebar_accent_foreground)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select(Selection::Current, window, cx)
                    }))
                    .h_flex()
                    .gap_2()
                    .child(Icon::new(AssetIconName::Monitor).size_4())
                    .child(language.text("System Hosts", "系统 Hosts")),
            )
            .child(
                h_flex()
                    .mt_4()
                    .px_2()
                    .pb_1()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                language.text("Record Sets · Priority Order", "记录集 · 按优先级"),
                            ),
                    )
                    .child(
                        Button::new("open-create")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Plus)
                            .accessibility_label(language.text("New Record Set", "新建记录集"))
                            .tooltip(language.text("New Record Set", "新建记录集"))
                            .disabled(busy)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_create(window, cx)),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .id("record-sets-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_1()
                    .gap_1()
                    .children(rows)
                    .child(
                        div()
                            .id("record-set-terminal-drop")
                            .h(px(24.))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                language.text("Drop here to move to the end", "拖到此处移至末尾"),
                            )
                            .on_drop(cx.listener(
                                move |this, drag: &sidebar::DraggedSet, _, cx| {
                                    if let Some(reordered) =
                                        ordering::move_to_end(terminal_ids.as_ref(), &drag.id)
                                    {
                                        this.reorder(reordered, cx);
                                    }
                                },
                            )),
                    ),
            )
            .child(self.render_sidebar_footer(cx))
            .into_any_element()
    }
}
