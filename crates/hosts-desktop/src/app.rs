use std::{fs, path::PathBuf, time::Duration};

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Editor, EditorState, Input, InputEvent, InputState},
    switch::Switch,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hosts_core::{AppError, CommandEnvelope, HostsAccess, Store};
use hosts_helper::production_hosts_path;
use hosts_platform::SystemHosts;
use hosts_ui::{ConfirmationIntent, Request, Response, Selection, Session, Worker};

use crate::{current, dialogs, editor, ordering, paths, sidebar, state};

actions!(hosts_desktop, [Save, MoveUp, MoveDown, Quit]);

struct DesktopHosts {
    target_path: PathBuf,
    helper_path: PathBuf,
}

struct PendingRecovery {
    request_id: u64,
    existing_ids: Vec<String>,
    content: String,
}

impl DesktopHosts {
    fn new(helper_path: PathBuf) -> Result<Self, AppError> {
        Ok(Self {
            target_path: production_hosts_path()?,
            helper_path,
        })
    }
}

impl HostsAccess for DesktopHosts {
    fn read(&self) -> Result<Vec<u8>, AppError> {
        fs::read(&self.target_path).map_err(|error| {
            AppError::new(
                "hosts_read_failed",
                format!("cannot read system hosts file: {error}"),
            )
        })
    }

    fn apply(&self, expected_digest: &str, content: &str) -> Result<(), AppError> {
        // Helper validation is deliberately lazy. Current and Local configuration remain
        // usable before installation, while every actual apply uses SystemHosts' fixed-path
        // validation and authorization boundary.
        SystemHosts::new(self.helper_path.clone())?.apply(expected_digest, content)
    }
}

pub(crate) struct HostsDesktop {
    focus_handle: FocusHandle,
    worker: Worker<DesktopHosts>,
    session: Option<Session>,
    startup_error: Option<AppError>,
    ui_error: Option<AppError>,
    editor_state: Entity<EditorState>,
    name_state: Entity<InputState>,
    rendered_document: Option<editor::Document>,
    show_import_recovery: bool,
    pending_recovery: Option<PendingRecovery>,
    worker_failed: bool,
    _subscriptions: Vec<Subscription>,
    _poll_task: Task<()>,
}

impl HostsDesktop {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let is_mac = cx.platform_info().is_mac();
        cx.bind_keys([
            KeyBinding::new(
                if is_mac { "cmd-s" } else { "ctrl-s" },
                Save,
                Some("HostsDesktop"),
            ),
            KeyBinding::new("alt-up", MoveUp, Some("HostsDesktop")),
            KeyBinding::new("alt-down", MoveDown, Some("HostsDesktop")),
            KeyBinding::new(
                if is_mac { "cmd-q" } else { "ctrl-q" },
                Quit,
                Some("HostsDesktop"),
            ),
        ]);

        let editor_state = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(true)
                .soft_wrap(false)
                .default_value("")
        });
        let name_state = cx.new(|cx| InputState::new(window, cx).placeholder("RecordSet 名称"));

        let worker = Worker::spawn_with(|| {
            let store_dir = paths::app_data_dir().map_err(|error| {
                AppError::new(
                    "app_data_path_failed",
                    format!("cannot resolve private application data directory: {error}"),
                )
            })?;
            let helper_path = paths::installed_helper_path().map_err(|error| {
                AppError::new(
                    "helper_path_failed",
                    format!("cannot resolve installed helper path: {error}"),
                )
            })?;
            Ok((Store::open(store_dir)?, DesktopHosts::new(helper_path)?))
        });

        let editor_for_subscription = editor_state.clone();
        let subscriptions = vec![
            cx.subscribe_in(
                &editor_state,
                window,
                move |this, _, event: &InputEvent, _, cx| {
                    if !matches!(event, InputEvent::Change) || this.show_import_recovery {
                        return;
                    }
                    let value = editor_for_subscription.read(cx).value().to_string();
                    if let Some(session) = &mut this.session {
                        if let Err(error) = session.edit(value) {
                            this.ui_error = Some(error);
                        } else {
                            this.ui_error = None;
                        }
                    }
                    cx.notify();
                },
            ),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.begin_refresh(cx);
                }
            }),
        ];

        let poll_task = cx.spawn_in(window, async move |view, window| {
            loop {
                window
                    .background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                if view
                    .update_in(window, |this, window, cx| {
                        this.poll_worker(window, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        Self {
            focus_handle: cx.focus_handle(),
            worker,
            session: None,
            startup_error: None,
            ui_error: None,
            editor_state,
            name_state,
            rendered_document: None,
            show_import_recovery: false,
            pending_recovery: None,
            worker_failed: false,
            _subscriptions: subscriptions,
            _poll_task: poll_task,
        }
    }

    fn poll_worker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.worker_failed {
            return;
        }
        loop {
            match self.worker.try_recv() {
                Ok(Some(response)) => self.apply_response(response, window, cx),
                Ok(None) => break,
                Err(error) => {
                    self.worker_failed = true;
                    if let Some(session) = &mut self.session {
                        if let Some(id) = state::complete_disconnect(session, error.clone()) {
                            if self
                                .pending_recovery
                                .as_ref()
                                .is_some_and(|pending| pending.request_id == id)
                            {
                                self.pending_recovery = None;
                            }
                        } else {
                            self.ui_error = Some(error);
                        }
                    } else {
                        state::preserve_startup_error(&mut self.startup_error, error);
                    }
                    cx.notify();
                    break;
                }
            }
        }
    }

    fn apply_response(&mut self, response: Response, window: &mut Window, cx: &mut Context<Self>) {
        if response.id == Worker::<DesktopHosts>::INITIALIZE_ID && self.session.is_none() {
            match response.result {
                Ok(snapshot) => {
                    self.session = Some(Session::new(snapshot));
                    self.startup_error = None;
                    self.sync_editor(window, cx);
                }
                Err(error) => self.startup_error = Some(error),
            }
            cx.notify();
            return;
        }

        let Some(session) = &self.session else {
            return;
        };
        if !state::response_matches(session, response.id) {
            return;
        }

        if response
            .result
            .as_ref()
            .err()
            .is_some_and(|error| error.draft.is_some())
        {
            self.show_import_recovery = true;
        }
        self.ui_error = None;
        let succeeded = response.result.is_ok();
        let previous_selection = self
            .session
            .as_ref()
            .map(|session| session.selection().clone());
        if let Some(session) = &mut self.session {
            session.complete(response.id, response.result, response.observed);
            if session.take_close_ready() {
                cx.quit();
                return;
            }
        }
        if self
            .pending_recovery
            .as_ref()
            .is_some_and(|pending| pending.request_id == response.id)
        {
            if let (true, Some(pending)) = (succeeded, self.pending_recovery.take()) {
                let new_id = self.session.as_ref().and_then(|session| {
                    session
                        .snapshot()
                        .config
                        .sets
                        .iter()
                        .find(|set| !pending.existing_ids.contains(&set.id))
                        .map(|set| set.id.clone())
                });
                if let (Some(session), Some(new_id)) = (&mut self.session, new_id) {
                    if session.select(Selection::RecordSet(new_id)).is_ok()
                        && session.edit(pending.content).is_ok()
                    {
                        self.show_import_recovery = false;
                    }
                }
            } else {
                self.pending_recovery = None;
            }
        }
        if self
            .session
            .as_ref()
            .zip(previous_selection.as_ref())
            .is_some_and(|(session, previous)| session.selection() != previous)
        {
            self.show_import_recovery = false;
        }
        self.sync_name(window, cx);
        self.sync_editor(window, cx);
        cx.notify();
    }

    fn sync_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            return;
        };
        let document = editor::document(session, self.show_import_recovery);
        let actual_content = self.editor_state.read(cx).value().to_string();
        if editor::needs_reset(self.rendered_document.as_ref(), &actual_content, &document) {
            self.editor_state.update(cx, |state, cx| {
                state.set_value(document.content.clone(), window, cx);
            });
        }
        self.rendered_document = Some(document);
    }

    fn sync_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .session
            .as_ref()
            .and_then(|session| match session.selection() {
                Selection::Current => None,
                Selection::RecordSet(id) => session
                    .snapshot()
                    .config
                    .sets
                    .iter()
                    .find(|set| set.id == *id)
                    .map(|set| set.name.clone()),
            })
            .unwrap_or_default();
        self.name_state
            .update(cx, |state, cx| state.set_value(name, window, cx));
    }

    fn dispatch_change(&mut self, command: CommandEnvelope, cx: &mut Context<Self>) {
        let Some(id) = self.session.as_ref().and_then(Session::active_request_id) else {
            return;
        };
        if let Err(error) = self.worker.send(Request::Change { id, command }) {
            if let Some(session) = &mut self.session {
                session.complete(id, Err(error), None);
            }
        }
        cx.notify();
    }

    fn begin_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &mut self.session else {
            return;
        };
        let Ok(id) = session.begin_refresh() else {
            return;
        };
        if let Err(error) = self.worker.send(Request::Refresh { id }) {
            session.complete(id, Err(error), None);
        }
        cx.notify();
    }

    fn select(&mut self, target: Selection, window: &mut Window, cx: &mut Context<Self>) {
        let result = match &mut self.session {
            Some(session) => {
                state::select_projection(session, &mut self.show_import_recovery, target)
            }
            None => Err(AppError::new("not_ready", "desktop state is still loading")),
        };
        if let Err(error) = result {
            if self
                .session
                .as_ref()
                .is_none_or(|session| session.confirmation().is_none())
            {
                self.ui_error = Some(error);
            }
        } else {
            self.ui_error = None;
            self.sync_name(window, cx);
            self.sync_editor(window, cx);
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.show_import_recovery {
            return;
        }
        let result = self
            .session
            .as_mut()
            .ok_or_else(|| AppError::new("not_ready", "desktop state is still loading"))
            .and_then(Session::begin_save);
        self.dispatch_result(result, cx);
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        let name = self.name_state.read(cx).value().trim().to_owned();
        let name = if name.is_empty() {
            "Local".into()
        } else {
            name
        };
        let result = self
            .session
            .as_mut()
            .ok_or_else(|| AppError::new("not_ready", "desktop state is still loading"))
            .and_then(|session| session.begin_create(name));
        self.dispatch_result(result, cx);
    }

    fn rename(&mut self, cx: &mut Context<Self>) {
        let name = self.name_state.read(cx).value().trim().to_owned();
        let result = self
            .session
            .as_mut()
            .ok_or_else(|| AppError::new("not_ready", "desktop state is still loading"))
            .and_then(|session| match session.selection().clone() {
                Selection::Current => Err(AppError::new("read_only", "Current cannot be renamed")),
                Selection::RecordSet(id) => session.begin_rename(id, name),
            });
        self.dispatch_result(result, cx);
    }

    fn toggle(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        let result = self
            .session
            .as_mut()
            .ok_or_else(|| AppError::new("not_ready", "desktop state is still loading"))
            .and_then(|session| session.begin_toggle(id, enabled));
        self.dispatch_result(result, cx);
    }

    fn request_delete(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.session {
            if let Err(error) = session.request_delete(id) {
                self.ui_error = Some(error);
            }
        }
        cx.notify();
    }

    fn import_external(&mut self, cx: &mut Context<Self>) {
        let name = self.name_state.read(cx).value().trim().to_owned();
        let name = if name.is_empty() {
            "Local import".into()
        } else {
            name
        };
        let result = self
            .session
            .as_mut()
            .ok_or_else(|| AppError::new("not_ready", "desktop state is still loading"))
            .and_then(|session| session.begin_import(name));
        self.dispatch_result(result, cx);
    }

    fn create_recovery_draft(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &mut self.session else {
            return;
        };
        if let Selection::RecordSet(id) = session.selection() {
            if session.is_dirty(id) {
                self.ui_error = Some(AppError::new(
                    "dirty_confirmation_required",
                    "save or discard the current draft before recovering an import",
                ));
                cx.notify();
                return;
            }
        }
        let Some(content) = session.import_draft().map(str::to_owned) else {
            self.ui_error = Some(AppError::new(
                "import_draft_missing",
                "there is no failed import source to recover",
            ));
            cx.notify();
            return;
        };
        let existing_ids = session
            .snapshot()
            .config
            .sets
            .iter()
            .map(|set| set.id.clone())
            .collect();
        let command = match session.begin_create("Recovered import".into()) {
            Ok(command) => command,
            Err(error) => {
                self.ui_error = Some(error);
                cx.notify();
                return;
            }
        };
        let Some(request_id) = session.active_request_id() else {
            self.ui_error = Some(AppError::new(
                "request_not_active",
                "recovery creation did not activate a service request",
            ));
            cx.notify();
            return;
        };
        match self.worker.send(Request::Change {
            id: request_id,
            command,
        }) {
            Ok(()) => {
                self.pending_recovery = Some(PendingRecovery {
                    request_id,
                    existing_ids,
                    content,
                });
                self.ui_error = None;
            }
            Err(error) => session.complete(request_id, Err(error), None),
        }
        cx.notify();
    }

    fn reapply(&mut self, cx: &mut Context<Self>) {
        let result = self
            .session
            .as_mut()
            .ok_or_else(|| AppError::new("not_ready", "desktop state is still loading"))
            .and_then(Session::begin_reapply);
        self.dispatch_result(result, cx);
    }

    fn reorder(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let result = self
            .session
            .as_mut()
            .ok_or_else(|| AppError::new("not_ready", "desktop state is still loading"))
            .and_then(|session| session.begin_reorder(ids));
        self.dispatch_result(result, cx);
    }

    fn move_selected(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            return;
        };
        let Selection::RecordSet(selected) = session.selection() else {
            return;
        };
        let ids = session
            .snapshot()
            .config
            .sets
            .iter()
            .map(|set| set.id.clone())
            .collect::<Vec<_>>();
        if let Some(reordered) = ordering::move_by(&ids, selected, delta) {
            self.reorder(reordered, cx);
        }
    }

    fn dispatch_result(
        &mut self,
        result: Result<CommandEnvelope, AppError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(command) => {
                self.ui_error = None;
                self.dispatch_change(command, cx);
            }
            Err(error) => {
                self.ui_error = Some(error);
                cx.notify();
            }
        }
    }

    fn request_quit(&mut self, cx: &mut Context<Self>) {
        let result = self
            .session
            .as_mut()
            .ok_or_else(|| AppError::new("not_ready", "desktop state is still loading"))
            .and_then(Session::request_close);
        match result {
            Ok(true) => cx.quit(),
            Ok(false) => cx.notify(),
            Err(error) => {
                self.ui_error = Some(error);
                cx.notify();
            }
        }
    }

    fn confirm_primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(intent) = self
            .session
            .as_ref()
            .and_then(Session::confirmation)
            .cloned()
        else {
            return;
        };
        let Some(session) = &mut self.session else {
            return;
        };
        let result = match intent {
            ConfirmationIntent::DirtySelection { .. } | ConfirmationIntent::DirtyClose => {
                session.confirm_dirty_save()
            }
            ConfirmationIntent::Delete { .. } => session.confirm_delete(),
            ConfirmationIntent::EmptyOutput { .. } => session.confirm_empty(),
        };
        self.dispatch_result(result, cx);
        self.sync_editor(window, cx);
    }

    fn confirm_secondary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &mut self.session else {
            return;
        };
        let previous_selection = session.selection().clone();
        let result = session.confirm_dirty_discard();
        match result {
            Ok(true) => cx.quit(),
            Ok(false) => {
                if self
                    .session
                    .as_ref()
                    .is_some_and(|session| session.selection() != &previous_selection)
                {
                    self.show_import_recovery = false;
                }
                self.sync_name(window, cx);
                self.sync_editor(window, cx);
                cx.notify();
            }
            Err(error) => {
                self.ui_error = Some(error);
                cx.notify();
            }
        }
    }

    fn cancel_confirmation(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.session {
            session.cancel_confirmation();
        }
        cx.notify();
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(session) = &self.session else {
            return v_flex()
                .w(px(300.))
                .p_4()
                .child("正在读取 Current…")
                .into_any_element();
        };
        let busy = session.is_busy();
        let current_selected = matches!(session.selection(), Selection::Current);
        let ids = session
            .snapshot()
            .config
            .sets
            .iter()
            .map(|set| set.id.clone())
            .collect::<Vec<_>>();
        let rows = session
            .snapshot()
            .config
            .sets
            .iter()
            .enumerate()
            .map(|(index, set)| {
                let id = set.id.clone();
                let select_id = id.clone();
                let toggle_id = id.clone();
                let delete_id = id.clone();
                let drop_target = id.clone();
                let selected =
                    matches!(session.selection(), Selection::RecordSet(value) if value == &id);
                let drag = sidebar::DraggedSet {
                    id: id.clone(),
                    name: set.name.clone().into(),
                };
                let ids = ids.clone();
                div()
                    .id(("record-set", index))
                    .relative()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_2()
                    .rounded(cx.theme().radius)
                    .when(selected, |row| row.bg(cx.theme().accent))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select(Selection::RecordSet(select_id.clone()), window, cx)
                    }))
                    .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                    .on_drop(cx.listener(move |this, drag: &sidebar::DraggedSet, _, cx| {
                        if let Some(reordered) = ordering::move_before(&ids, &drag.id, &drop_target)
                        {
                            this.reorder(reordered, cx);
                        }
                    }))
                    .child(div().flex_1().overflow_x_hidden().child(set.name.clone()))
                    .child(
                        Switch::new(("enabled", index))
                            .accessibility_label(format!("启用 {}", set.name))
                            .checked(set.enabled)
                            .disabled(busy)
                            .on_change(cx.listener(move |this, checked: &bool, _, cx| {
                                this.toggle(toggle_id.clone(), *checked, cx)
                            })),
                    )
                    .child(
                        Button::new(("delete", index))
                            .small()
                            .danger()
                            .label("删除")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.request_delete(delete_id.clone(), cx)
                            })),
                    )
            })
            .collect::<Vec<_>>();
        let terminal_ids = ids.clone();

        v_flex()
            .w(px(320.))
            .min_w(px(280.))
            .h_full()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .p_3()
                    .justify_between()
                    .child(div().font_semibold().child("My Hosts"))
                    .child(
                        Button::new("quit")
                            .small()
                            .outline()
                            .label("退出")
                            .on_click(cx.listener(|this, _, _, cx| this.request_quit(cx))),
                    ),
            )
            .child(
                div()
                    .id("current-row")
                    .mx_2()
                    .px_2()
                    .py_2()
                    .rounded(cx.theme().radius)
                    .when(current_selected, |row| row.bg(cx.theme().accent))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select(Selection::Current, window, cx)
                    }))
                    .child("Current"),
            )
            .child(
                h_flex()
                    .p_2()
                    .gap_2()
                    .child(div().font_semibold().child("RecordSets"))
                    .child(div().text_xs().child("拖放或 Alt+↑/↓ 调整优先级")),
            )
            .child(
                v_flex()
                    .flex_1()
                    .overflow_y_scroll()
                    .px_2()
                    .gap_1()
                    .children(rows)
                    .child(
                        div()
                            .id("record-set-terminal-drop")
                            .h(px(24.))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("拖到此处移至末尾")
                            .on_drop(cx.listener(
                                move |this, drag: &sidebar::DraggedSet, _, cx| {
                                    if let Some(reordered) =
                                        ordering::move_to_end(&terminal_ids, &drag.id)
                                    {
                                        this.reorder(reordered, cx);
                                    }
                                },
                            )),
                    ),
            )
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(Input::new(&self.name_state).disabled(busy))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("create")
                                    .small()
                                    .label("新建")
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _, cx| this.create(cx))),
                            )
                            .child(
                                Button::new("rename")
                                    .small()
                                    .outline()
                                    .label("重命名")
                                    .disabled(busy || current_selected)
                                    .on_click(cx.listener(|this, _, _, cx| this.rename(cx))),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_content(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(session) = &self.session else {
            let message = self
                .startup_error
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| "正在后台初始化 Store 和 Current…".into());
            return v_flex().flex_1().p_6().child(message).into_any_element();
        };
        let document = editor::document(session, self.show_import_recovery);
        let busy = session.is_busy();
        let status = current::status_label(&session.snapshot().status, session.is_current_stale());
        let error = self.ui_error.as_ref().or_else(|| session.last_error());
        let diagnostics = session.snapshot().diagnostics.iter().filter(|diagnostic| {
            matches!(&document.key, editor::DocumentKey::RecordSet(id) if id == &diagnostic.set_id)
        });

        v_flex()
            .flex_1()
            .h_full()
            .child(
                h_flex()
                    .p_3()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().font_semibold().child(document.title))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(status),
                    )
                    .when(busy, |bar| bar.child("正在等待授权或后台操作…"))
                    .child(div().flex_1())
                    .child(
                        Button::new("refresh")
                            .small()
                            .outline()
                            .label("刷新")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.begin_refresh(cx))),
                    )
                    .child(
                        Button::new("import")
                            .small()
                            .outline()
                            .label("导入 Current")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.import_external(cx))),
                    )
                    .child(
                        Button::new("reapply")
                            .small()
                            .outline()
                            .label("重新应用")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.reapply(cx))),
                    )
                    .child(
                        Button::new("save")
                            .small()
                            .primary()
                            .label("保存")
                            .disabled(document.readonly || busy)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    )
                    .when(self.show_import_recovery, |bar| {
                        bar.child(
                            Button::new("recover-import")
                                .small()
                                .primary()
                                .label("转为可编辑 RecordSet")
                                .disabled(busy)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.create_recovery_draft(cx)),
                                ),
                        )
                    }),
            )
            .child(
                Editor::new(&self.editor_state)
                    .h(relative(0.62))
                    .readonly(document.readonly || busy),
            )
            .child(
                v_flex()
                    .flex_1()
                    .overflow_y_scroll()
                    .p_3()
                    .gap_2()
                    .when_some(error, |panel, error| {
                        panel.child(
                            v_flex()
                                .p_2()
                                .rounded(cx.theme().radius)
                                .bg(cx.theme().danger.opacity(0.12))
                                .child(format!("{}: {}", error.code, error.message))
                                .children(error.diagnostics.iter().map(|diagnostic| {
                                    div().text_sm().child(format!(
                                        "第 {} 行：{}",
                                        diagnostic.line, diagnostic.message
                                    ))
                                })),
                        )
                    })
                    .children(diagnostics.map(|diagnostic| {
                        div().text_sm().child(format!(
                            "诊断 · 第 {} 行 · {}",
                            diagnostic.line, diagnostic.message
                        ))
                    }))
                    .children(session.snapshot().overrides.iter().map(|item| {
                        div().text_sm().child(format!(
                            "覆盖 {}：{} 第 {} 行 ({}) 胜过 {} 第 {} 行 ({})",
                            item.domain,
                            item.winner.set_name,
                            item.winner.line,
                            item.winner.ip,
                            item.loser.set_name,
                            item.loser.line,
                            item.loser.ip
                        ))
                    })),
            )
            .into_any_element()
    }

    fn render_confirmation(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let intent = self.session.as_ref()?.confirmation()?;
        let copy = dialogs::copy(intent);
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui_kit::black().opacity(0.45))
                .child(
                    v_flex()
                        .w(px(460.))
                        .gap_3()
                        .p_5()
                        .rounded(cx.theme().radius_lg)
                        .bg(cx.theme().background)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(div().text_lg().font_semibold().child(copy.title))
                        .child(copy.message)
                        .child(
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(
                                    Button::new("dialog-cancel")
                                        .outline()
                                        .label("取消")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cancel_confirmation(cx)
                                        })),
                                )
                                .when_some(copy.secondary, |footer, label| {
                                    footer.child(
                                        Button::new("dialog-secondary")
                                            .outline()
                                            .label(label)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.confirm_secondary(window, cx)
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("dialog-confirm")
                                        .label(copy.confirm)
                                        .when(copy.destructive, |button| button.danger())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.confirm_primary(window, cx)
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

impl Focusable for HostsDesktop {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for HostsDesktop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("hosts-desktop")
            .key_context("HostsDesktop")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .on_action(cx.listener(|this, _: &Save, _, cx| this.save(cx)))
            .on_action(cx.listener(|this, _: &MoveUp, _, cx| this.move_selected(-1, cx)))
            .on_action(cx.listener(|this, _: &MoveDown, _, cx| this.move_selected(1, cx)))
            .on_action(cx.listener(|this, _: &Quit, _, cx| this.request_quit(cx)))
            .child(
                h_flex()
                    .size_full()
                    .child(self.render_sidebar(cx))
                    .child(self.render_content(cx)),
            )
            .children(self.render_confirmation(cx))
    }
}

pub(crate) fn run() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1180.), px(760.)), cx)),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                window.set_window_title("My Hosts");
                cx.new(|cx| HostsDesktop::new(window, cx))
            })
            .expect("failed to open My Hosts window");
        });
}
