use std::{fs, path::PathBuf, time::Duration};

#[cfg(not(feature = "e2e"))]
use std::cell::RefCell;

use gpui_kit::base::SelectableText;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Editor, EditorState, Input, InputEvent, InputState},
    select::{SelectEvent, SelectState},
    switch::Switch,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyBinding, ParentElement, Render, Role,
    StatefulInteractiveElement, Styled, Subscription, Task, TestSupportExt as _, Window,
    WindowBounds, WindowOptions, actions, div, px, relative, size,
};
use hosts_core::{AppError, CommandEnvelope, HostsAccess, Store};
#[cfg(not(feature = "e2e"))]
use hosts_helper::production_hosts_path;
#[cfg(not(feature = "e2e"))]
use hosts_platform::SystemHosts;
use hosts_ui::{ConfirmationIntent, Request, Response, Selection, Session, Worker};

#[cfg(not(feature = "e2e"))]
use crate::paths;
use crate::{current, dialogs, editor, language::Language, ordering, sidebar, state};
mod navigation;
mod workspace;

actions!(hosts_desktop, [Save, MoveUp, MoveDown, Quit]);

enum DesktopHosts {
    #[cfg(not(feature = "e2e"))]
    Production {
        target_path: PathBuf,
        helper_path: PathBuf,
        system: RefCell<Option<SystemHosts>>,
    },
    #[cfg(any(test, feature = "e2e"))]
    Fixture {
        target_path: PathBuf,
        apply: FixtureApply,
    },
}

#[cfg(any(test, feature = "e2e"))]
enum FixtureApply {
    Write,
    #[cfg(test)]
    Fail,
    #[cfg(test)]
    Panic,
}

struct PendingCreation {
    request_id: u64,
    existing_ids: Vec<String>,
    recovered_content: Option<String>,
}

impl DesktopHosts {
    #[cfg(not(feature = "e2e"))]
    fn new(helper_path: PathBuf, target_path: PathBuf) -> Self {
        Self::Production {
            target_path,
            helper_path,
            system: RefCell::new(None),
        }
    }

    #[cfg(any(test, feature = "e2e"))]
    fn fixture(target_path: PathBuf) -> Self {
        Self::Fixture {
            target_path,
            apply: FixtureApply::Write,
        }
    }

    #[cfg(test)]
    fn failing_fixture(target_path: PathBuf) -> Self {
        Self::Fixture {
            target_path,
            apply: FixtureApply::Fail,
        }
    }

    #[cfg(test)]
    fn panicking_fixture(target_path: PathBuf) -> Self {
        Self::Fixture {
            target_path,
            apply: FixtureApply::Panic,
        }
    }
}

impl HostsAccess for DesktopHosts {
    fn read(&self) -> Result<Vec<u8>, AppError> {
        let target_path = match self {
            #[cfg(not(feature = "e2e"))]
            Self::Production { target_path, .. } => target_path,
            #[cfg(any(test, feature = "e2e"))]
            Self::Fixture { target_path, .. } => target_path,
        };
        fs::read(target_path).map_err(|error| {
            AppError::new(
                "hosts_read_failed",
                format!("cannot read hosts file: {error}"),
            )
        })
    }

    fn apply(&self, expected_digest: &str, content: &str) -> Result<(), AppError> {
        match self {
            #[cfg(not(feature = "e2e"))]
            Self::Production {
                helper_path,
                system,
                ..
            } => {
                // Validate lazily, but retain the authorized session for this GUI lifetime.
                let mut system = system.borrow_mut();
                if system.is_none() {
                    *system = Some(SystemHosts::new(helper_path.clone())?);
                }
                system.as_ref().unwrap().apply(expected_digest, content)
            }
            #[cfg(any(test, feature = "e2e"))]
            Self::Fixture { target_path, apply } => {
                match apply {
                    FixtureApply::Write => {}
                    #[cfg(test)]
                    FixtureApply::Fail => {
                        return Err(AppError::new(
                            "fixture_apply_failed",
                            "fixture apply failed",
                        ));
                    }
                    #[cfg(test)]
                    FixtureApply::Panic => panic!("fixture worker disconnected"),
                }
                let current = fs::read(target_path).map_err(|error| {
                    AppError::new(
                        "hosts_read_failed",
                        format!("cannot read fixture hosts: {error}"),
                    )
                })?;
                if hosts_core::digest(&current) != expected_digest {
                    return Err(AppError::new(
                        "external_change",
                        "fixture Current changed before apply",
                    ));
                }
                fs::write(target_path, content).map_err(|error| {
                    AppError::new(
                        "hosts_write_failed",
                        format!("cannot write fixture hosts: {error}"),
                    )
                })
            }
        }
    }
}

pub(crate) struct HostsDesktop {
    language: Language,
    language_select: Entity<SelectState<Vec<Language>>>,
    language_path: Option<PathBuf>,
    focus_handle: FocusHandle,
    worker: Worker<DesktopHosts>,
    session: Option<Session>,
    startup_error: Option<AppError>,
    ui_error: Option<AppError>,
    editor_state: Entity<EditorState>,
    target_path: Option<PathBuf>,
    filter_state: Entity<InputState>,
    mappings: Option<current::CurrentProjection>,
    show_raw: bool,
    rendered_document: Option<editor::Document>,
    show_import_recovery: bool,
    pending_creation: Option<PendingCreation>,
    worker_failed: bool,
    _subscriptions: Vec<Subscription>,
    _poll_task: Option<Task<()>>,
}

impl HostsDesktop {
    #[cfg(not(feature = "e2e"))]
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let target_path = production_hosts_path();
        let worker_path = target_path.clone();
        let worker = Worker::spawn_with(move || {
            let store_dir = paths::app_data_dir().map_err(|error| {
                AppError::new(
                    "app_data_path_failed",
                    format!("cannot resolve private application data directory: {error}"),
                )
            })?;
            let helper_path = paths::installed_application_path().map_err(|error| {
                AppError::new(
                    "helper_path_failed",
                    format!("cannot resolve installed helper path: {error}"),
                )
            })?;
            Ok((
                Store::open(store_dir)?,
                DesktopHosts::new(helper_path, worker_path?),
            ))
        });
        let language_path = paths::app_data_dir().ok().map(|dir| dir.join("language"));
        Self::with_worker(window, cx, worker, target_path.ok(), language_path)
    }

    fn with_worker(
        window: &mut Window,
        cx: &mut Context<Self>,
        worker: Worker<DesktopHosts>,
        target_path: Option<PathBuf>,
        language_path: Option<PathBuf>,
    ) -> Self {
        let language = language_path
            .as_deref()
            .map(Language::load)
            .unwrap_or_default();
        gpui_kit::component::set_locale(language.tag());
        let language_select = cx.new(|cx| {
            let mut select =
                SelectState::new(vec![Language::English, Language::Chinese], None, window, cx);
            select.set_selected_value(&language, window, cx);
            select
        });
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
        let filter_state =
            cx.new(|cx| InputState::new(window, cx).placeholder(language.filter_hint()));

        let editor_for_subscription = editor_state.clone();
        let subscriptions = vec![
            cx.subscribe_in(
                &language_select,
                window,
                |this, _, event: &SelectEvent<Vec<Language>>, window, cx| {
                    if let SelectEvent::Confirm(Some(language)) = event {
                        this.set_language(*language, window, cx);
                    }
                },
            ),
            cx.subscribe(&filter_state, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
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

        let poll_task = if cfg!(test) {
            None
        } else {
            Some(cx.spawn_in(window, async move |view, window| {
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
            }))
        };

        Self {
            language,
            language_select,
            language_path,
            focus_handle: cx.focus_handle(),
            worker,
            session: None,
            startup_error: None,
            ui_error: None,
            editor_state,
            target_path,
            filter_state,
            mappings: None,
            show_raw: false,
            rendered_document: None,
            show_import_recovery: false,
            pending_creation: None,
            worker_failed: false,
            _subscriptions: subscriptions,
            _poll_task: poll_task,
        }
    }

    fn set_language(&mut self, language: Language, window: &mut Window, cx: &mut Context<Self>) {
        if self.language == language {
            return;
        }
        self.language = language;
        gpui_kit::component::set_locale(language.tag());
        self.filter_state.update(cx, |input, cx| {
            input.set_placeholder(language.filter_hint(), window, cx)
        });
        if let Some(session) = &self.session {
            self.mappings = Some(current::CurrentProjection::from_snapshot(
                session.snapshot(),
                language,
            ));
            if let Some(document) = &mut self.rendered_document {
                document.title =
                    editor::document(session, self.show_import_recovery, language).title;
            }
        }
        if let Some(path) = &self.language_path {
            match language.save(path) {
                Err(error) => {
                    self.ui_error = Some(AppError::new("language_save_failed", error.to_string()))
                }
                Ok(())
                    if self
                        .ui_error
                        .as_ref()
                        .is_some_and(|e| e.code == "language_save_failed") =>
                {
                    self.ui_error = None
                }
                Ok(()) => {}
            }
        }
        cx.refresh_windows();
        cx.notify();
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
                                .pending_creation
                                .as_ref()
                                .is_some_and(|pending| pending.request_id == id)
                            {
                                self.pending_creation = None;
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
                    self.mappings = Some(current::CurrentProjection::from_snapshot(
                        &snapshot,
                        self.language,
                    ));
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
            .pending_creation
            .as_ref()
            .is_some_and(|pending| pending.request_id == response.id)
            && let Some(pending) = self.pending_creation.take()
            && succeeded
        {
            let new_id = self.session.as_ref().and_then(|session| {
                session
                    .snapshot()
                    .config
                    .sets
                    .iter()
                    .find(|set| !pending.existing_ids.contains(&set.id))
                    .map(|set| set.id.clone())
            });
            if let (Some(session), Some(new_id)) = (&mut self.session, new_id)
                && session.select(Selection::RecordSet(new_id)).is_ok()
            {
                if let Some(content) = pending.recovered_content
                    && let Err(error) = session.edit(content)
                {
                    self.ui_error = Some(error);
                }
                self.show_import_recovery = false;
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
        if let Some(session) = &self.session {
            self.mappings = Some(current::CurrentProjection::from_snapshot(
                session.snapshot(),
                self.language,
            ));
        }
        self.sync_editor(window, cx);
        cx.notify();
    }

    fn sync_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            return;
        };
        let document = editor::document(session, self.show_import_recovery, self.language);
        let actual_content = self.editor_state.read(cx).value().to_string();
        if editor::needs_reset(self.rendered_document.as_ref(), &actual_content, &document) {
            self.editor_state.update(cx, |state, cx| {
                state.set_value(document.content.clone(), window, cx);
            });
        }
        self.rendered_document = Some(document);
    }

    fn dispatch_change(&mut self, command: CommandEnvelope, cx: &mut Context<Self>) {
        let Some(id) = self.session.as_ref().and_then(Session::active_request_id) else {
            return;
        };
        if let Err(error) = self.worker.send(Request::Change { id, command })
            && let Some(session) = &mut self.session
        {
            session.complete(id, Err(error), None);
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
            self.sync_editor(window, cx);
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if !self
            .session
            .as_ref()
            .is_some_and(|session| state::can_save(session, self.show_import_recovery))
        {
            return;
        }
        let result = self
            .session
            .as_mut()
            .ok_or_else(|| AppError::new("not_ready", "desktop state is still loading"))
            .and_then(Session::begin_save);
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
        if let Some(session) = &mut self.session
            && let Err(error) = session.request_delete(id)
        {
            self.ui_error = Some(error);
        }
        cx.notify();
    }

    fn create_recovery_draft(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &mut self.session else {
            return;
        };
        if let Selection::RecordSet(id) = session.selection()
            && session.is_dirty(id)
        {
            self.ui_error = Some(AppError::new(
                "dirty_confirmation_required",
                "save or discard the current draft before recovering an import",
            ));
            cx.notify();
            return;
        }
        let Some(content) = session.import_draft().map(str::to_owned) else {
            self.ui_error = Some(AppError::new(
                "import_draft_missing",
                "there is no failed import source to recover",
            ));
            cx.notify();
            return;
        };
        self.create_set(
            self.language.text("Recovered import", "恢复的导入").into(),
            Some(content),
            cx,
        );
    }

    fn create_set(
        &mut self,
        name: String,
        recovered_content: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = &mut self.session else {
            return false;
        };
        let existing_ids = session
            .snapshot()
            .config
            .sets
            .iter()
            .map(|set| set.id.clone())
            .collect();
        let command = match session.begin_create(name) {
            Ok(command) => command,
            Err(error) => {
                self.ui_error = Some(error);
                cx.notify();
                return false;
            }
        };
        let Some(request_id) = session.active_request_id() else {
            self.ui_error = Some(AppError::new(
                "request_not_active",
                "record set creation did not activate a service request",
            ));
            cx.notify();
            return false;
        };
        match self.worker.send(Request::Change {
            id: request_id,
            command,
        }) {
            Ok(()) => {
                self.pending_creation = Some(PendingCreation {
                    request_id,
                    existing_ids,
                    recovered_content,
                });
                self.ui_error = None;
            }
            Err(error) => session.complete(request_id, Err(error), None),
        }
        cx.notify();
        self.pending_creation.is_some()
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

    fn window_should_close(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = &mut self.session else {
            return true;
        };
        let result = session.request_close();
        match result {
            Ok(close) => {
                if !close {
                    cx.notify();
                }
                close
            }
            Err(error) => {
                self.ui_error = Some(error);
                cx.notify();
                false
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

    fn render_confirmation(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let intent = self.session.as_ref()?.confirmation()?;
        let copy = dialogs::copy(intent, self.language);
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
                                        .label(self.language.text("Cancel", "取消"))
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

#[cfg(not(feature = "e2e"))]
pub(crate) fn run() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            workspace::init(cx);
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
                let view = cx.new(|cx| HostsDesktop::new(window, cx));
                install_close_handler(window, cx, &view);
                view
            })
            .expect("failed to open My Hosts window");
        });
}

#[cfg(feature = "e2e")]
pub fn run_fixture(temp_root: PathBuf) -> Result<(), AppError> {
    let temp_root = validate_fixture_root(temp_root)?;
    let current_path = temp_root.join("current-hosts");
    let store = Store::open(temp_root.join("store"))?;
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            workspace::init(cx);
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
            let worker = Worker::spawn(store, DesktopHosts::fixture(current_path.clone()));
            gpui_kit::open_window(options, cx, move |window, cx| {
                window.set_window_title("My Hosts — E2E Fixture");
                let view = cx.new(|cx| {
                    HostsDesktop::with_worker(
                        window,
                        cx,
                        worker,
                        Some(current_path),
                        Some(temp_root.join("language")),
                    )
                });
                install_close_handler(window, cx, &view);
                view
            })
            .expect("failed to open My Hosts fixture window");
        });
    Ok(())
}

#[cfg(feature = "e2e")]
fn validate_fixture_root(root: PathBuf) -> Result<PathBuf, AppError> {
    let root = root.canonicalize().map_err(|error| {
        AppError::new(
            "invalid_fixture_root",
            format!("fixture root must already exist: {error}"),
        )
    })?;
    let system_temp = std::env::temp_dir().canonicalize().map_err(|error| {
        AppError::new(
            "invalid_fixture_root",
            format!("cannot resolve system temporary directory: {error}"),
        )
    })?;
    if root == system_temp || !root.starts_with(&system_temp) {
        return Err(AppError::new(
            "unsafe_fixture_root",
            "fixture root must be a child of the system temporary directory",
        ));
    }
    let current_path = root.join("current-hosts");
    let metadata = fs::symlink_metadata(&current_path).map_err(|error| {
        AppError::new(
            "invalid_fixture_current",
            format!("fixture current-hosts must already exist: {error}"),
        )
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(AppError::new(
            "unsafe_fixture_current",
            "fixture current-hosts must be a regular, non-symlink file",
        ));
    }
    Ok(root)
}

fn install_close_handler(window: &mut Window, cx: &mut App, view: &Entity<HostsDesktop>) {
    let view = view.downgrade();
    window.on_window_should_close(cx, move |_, cx| {
        view.update(cx, |view, cx| view.window_should_close(cx))
            .unwrap_or(true)
    });
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
        time::Duration,
    };

    use gpui_kit::{
        Bounds, EntityId, Modifiers, MouseButton, Point, TestAppContext, VisualTestContext,
        WindowHandle, base::TextSelection, test::TestWindowExt as _,
    };

    use super::*;

    static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "my-hosts-gpui-{}-{}",
                std::process::id(),
                NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).expect("create fixture root");
            fs::write(root.join("current-hosts"), "127.0.0.1 localhost\n")
                .expect("write fixture Current");
            Self { root }
        }

        fn worker(&self) -> Worker<DesktopHosts> {
            let store = Store::open(self.root.join("store")).expect("open fixture Store");
            Worker::spawn(
                store,
                DesktopHosts::fixture(self.root.join("current-hosts")),
            )
        }

        fn failing_worker(&self) -> Worker<DesktopHosts> {
            let store = Store::open(self.root.join("store")).expect("open fixture Store");
            Worker::spawn(
                store,
                DesktopHosts::failing_fixture(self.root.join("current-hosts")),
            )
        }

        fn panicking_worker(&self) -> Worker<DesktopHosts> {
            let store = Store::open(self.root.join("store")).expect("open fixture Store");
            Worker::spawn(
                store,
                DesktopHosts::panicking_fixture(self.root.join("current-hosts")),
            )
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn open_fixture(
        cx: &mut TestAppContext,
        fixture: &Fixture,
    ) -> (WindowHandle<gpui_kit::base::Root>, Entity<HostsDesktop>) {
        open_worker_with_preference(cx, fixture.worker(), Some(fixture.root.join("language")))
    }

    fn open_worker(
        cx: &mut TestAppContext,
        worker: Worker<DesktopHosts>,
    ) -> (WindowHandle<gpui_kit::base::Root>, Entity<HostsDesktop>) {
        open_worker_with_preference(cx, worker, None)
    }

    fn open_worker_with_preference(
        cx: &mut TestAppContext,
        worker: Worker<DesktopHosts>,
        language_path: Option<PathBuf>,
    ) -> (WindowHandle<gpui_kit::base::Root>, Entity<HostsDesktop>) {
        cx.update(workspace::init);
        cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1180.), px(760.)),
                })),
                ..Default::default()
            };
            let (window, view) = gpui_kit::open_window(options, cx, |window, cx| {
                let view =
                    cx.new(|cx| HostsDesktop::with_worker(window, cx, worker, None, language_path));
                install_close_handler(window, cx, &view);
                view
            })
            .expect("open fixture window");
            (
                window
                    .downcast::<gpui_kit::base::Root>()
                    .expect("Base Root"),
                view,
            )
        })
    }

    fn editor_id(view: &Entity<HostsDesktop>, cx: &mut TestAppContext) -> (&'static str, EntityId) {
        cx.update(|cx| ("input", view.read(cx).editor_state.entity_id()))
    }

    fn replace_editor(
        window: WindowHandle<gpui_kit::base::Root>,
        editor: (&'static str, EntityId),
        value: &str,
        cx: &mut TestAppContext,
    ) {
        cx.update_window(window.into(), |_, window, cx| {
            window.click(editor, cx);
            window.press(
                if cfg!(target_os = "macos") {
                    "cmd-a"
                } else {
                    "ctrl-a"
                },
                cx,
            );
            window.input(value, cx);
        })
        .unwrap();
    }

    fn receive(
        window: WindowHandle<gpui_kit::base::Root>,
        view: &Entity<HostsDesktop>,
        cx: &mut TestAppContext,
    ) {
        cx.update_window(window.into(), |_, window, cx| {
            view.update(cx, |this, cx| {
                let response = this
                    .worker
                    .recv_timeout(Duration::from_secs(2))
                    .expect("worker response");
                this.apply_response(response, window, cx);
            });
            window.render_frame(cx);
        })
        .expect("update fixture window");
    }

    #[gpui_kit::test]
    fn gpui_starts_on_readonly_current_with_local_set(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        let (window, view) = open_fixture(cx, &fixture);
        receive(window, &view, cx);
        let editor = editor_id(&view, cx);

        cx.update_window(window.into(), |_, window, cx| {
            assert_eq!(window.find("current-row").label(), Some("系统 Hosts"));
            assert_eq!(window.find("current-row").role(), Some(Role::ListItem));
            assert!(window.find("hosts-filter").visible());
            assert!(window.find("reveal-hosts").visible());
            window.click("hosts-filter", cx);
            window.input("unmatched.example", cx);
            assert!(window.find("current-empty").visible());
            window.click("raw-tab", cx);
            assert_eq!(window.find(editor).label(), Some("Hosts 内容"));
            assert_eq!(window.find(editor).value(), Some("127.0.0.1 localhost\n"));
            window.click(editor, cx);
            window.input("blocked", cx);
            assert_eq!(window.find(editor).value(), Some("127.0.0.1 localhost\n"));
            assert!(window.find(("record-set", 0usize)).visible());
            assert_eq!(
                window.find(("record-set", 0usize)).label(),
                Some("本机配置")
            );
            assert_eq!(
                window.find(("record-set", 0usize)).role(),
                Some(Role::ListItem)
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn long_record_list_keeps_language_selector_in_footer(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        let store = Store::open(fixture.root.join("store")).unwrap();
        let mut config = store.initialize(b"127.0.0.1 localhost\n").unwrap();
        config.sets.extend((1..40).map(|i| hosts_core::RecordSet {
            id: format!("set-{i}"),
            name: format!("Set {i}"),
            content: String::new(),
            enabled: false,
        }));
        store.save(&config).unwrap();
        drop(store);
        let (window, view) = open_fixture(cx, &fixture);
        receive(window, &view, cx);
        cx.update_window(window.into(), |_, window, cx| {
            let selector = window.find("switch-language");
            let quit = window.find("quit").bounds();
            assert!(selector.visible());
            assert!(selector.bounds().right() < quit.left());
            assert!(selector.bounds().top() <= quit.center().y);
            assert!(selector.bounds().bottom() >= quit.center().y);
            assert!(selector.bounds().bottom() <= window.viewport_size().height);
            window.click("switch-language", cx);
            assert_eq!(window.find("switch-language").expanded(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn switching_languages_preserves_filter_and_dirty_editor(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        let (window, view) = open_fixture(cx, &fixture);
        receive(window, &view, cx);
        let editor = editor_id(&view, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.click("hosts-filter", cx);
            window.input("local", cx);
            window.click("switch-language", cx);
            assert_eq!(window.find("switch-language").expanded(), Some(true));
            assert_eq!(window.find("switch-language").value(), Some("中文"));
            window.press("escape", cx);
        })
        .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("switch-language").expanded(), Some(false));
            assert_eq!(view.read(cx).language, Language::Chinese);
            window.click("switch-language", cx);
            window.press("up", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("switch-language").value(), Some("English"));
            assert_eq!(window.find("current-row").label(), Some("System Hosts"));
            assert_eq!(window.find("hosts-filter").value(), Some("local"));
            assert_eq!(
                window.find(("record-set", 0usize)).label(),
                Some("Local configuration")
            );
            window.click(("record-set", 0usize), cx);
        })
        .unwrap();
        let preference = fixture.root.join("language");
        assert_eq!(Language::load(&preference), Language::English);
        let draft = "127.0.0.1  draft.example\n# 保留备注\n";
        replace_editor(window, editor, draft, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.click("switch-language", cx);
            window.press("down", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("switch-language").value(), Some("中文"));
            assert_eq!(window.find("current-row").label(), Some("系统 Hosts"));
            assert_eq!(window.find(editor).value(), Some(draft));
            assert_eq!(
                window.find(("record-set", 0usize)).label(),
                Some("本机配置")
            );
            assert_eq!(
                view.read(cx).session.as_ref().unwrap().draft("local"),
                Some(draft)
            );
        })
        .unwrap();
        assert_eq!(Language::load(&preference), Language::Chinese);
    }

    #[gpui_kit::test]
    fn startup_uses_saved_language_including_loading_view(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        Language::English
            .save(&fixture.root.join("language"))
            .unwrap();
        let (window, view) = open_fixture(cx, &fixture);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("switch-language").value(), Some("English"));
            assert_eq!(view.read(cx).language, Language::English);
        })
        .unwrap();
        receive(window, &view, cx);
        cx.update_window(window.into(), |_, window, _| {
            assert_eq!(window.find("current-row").label(), Some("System Hosts"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn gpui_create_then_clean_save_does_not_raise_no_draft(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        let (window, view) = open_fixture(cx, &fixture);
        receive(window, &view, cx);

        cx.update_window(window.into(), |_, window, cx| {
            window.click("open-create", cx);
            window.click("set-name", cx);
            window.input("Work", cx);
            window.click("name-submit", cx);
        })
        .unwrap();
        receive(window, &view, cx);
        cx.update_window(window.into(), |_, window, cx| {
            assert_eq!(window.find("set-status").label(), Some("已停用"));
            window.click("save", cx);
            window.press(
                if cfg!(target_os = "macos") {
                    "cmd-s"
                } else {
                    "ctrl-s"
                },
                cx,
            );
        })
        .unwrap();

        cx.update(|cx| {
            let app = view.read(cx);
            let session = app.session.as_ref().unwrap();
            assert_eq!(session.snapshot().config.sets[1].name, "Work");
            assert!(!session.is_busy());
            assert!(session.last_error().is_none());
            assert!(app.ui_error.is_none());
        });
    }

    #[gpui_kit::test]
    fn gpui_edit_and_save_persists_store_and_current(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        let (window, view) = open_fixture(cx, &fixture);
        receive(window, &view, cx);
        let editor = editor_id(&view, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.click(("record-set", 0usize), cx);
        })
        .unwrap();
        replace_editor(
            window,
            editor,
            "127.0.0.1 localhost\n10.0.0.8 dev.local\n",
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.press(
                if cfg!(target_os = "macos") {
                    "cmd-s"
                } else {
                    "ctrl-s"
                },
                cx,
            )
        })
        .unwrap();
        receive(window, &view, cx);

        let current = fs::read_to_string(fixture.root.join("current-hosts")).unwrap();
        assert_eq!(current, "127.0.0.1 localhost\n10.0.0.8 dev.local\n");
        let config = fs::read_to_string(fixture.root.join("store/config.json")).unwrap();
        assert!(config.contains("10.0.0.8 dev.local"));
        cx.update(|cx| {
            let session = view.read(cx).session.as_ref().unwrap();
            assert_eq!(session.snapshot().config.sets[0].content, current);
            assert!(!session.is_dirty("local"));
        });
    }

    #[gpui_kit::test]
    fn gpui_dirty_navigation_supports_cancel_discard_and_save(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        let (window, view) = open_fixture(cx, &fixture);
        receive(window, &view, cx);
        let editor = editor_id(&view, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.click(("record-set", 0usize), cx);
        })
        .unwrap();
        replace_editor(
            window,
            editor,
            "127.0.0.1 localhost\n10.0.0.1 cancel.test\n",
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.click("current-row", cx);
            assert!(window.find("dialog-cancel").visible());
            window.click("dialog-cancel", cx);
        })
        .unwrap();
        cx.update(|cx| {
            let session = view.read(cx).session.as_ref().unwrap();
            assert_eq!(session.selection(), &Selection::RecordSet("local".into()));
            assert!(session.is_dirty("local"));
        });

        cx.update_window(window.into(), |_, window, cx| {
            window.click("current-row", cx);
            window.click("dialog-secondary", cx);
        })
        .unwrap();
        cx.update(|cx| {
            let session = view.read(cx).session.as_ref().unwrap();
            assert_eq!(session.selection(), &Selection::Current);
            assert!(!session.is_dirty("local"));
        });

        cx.update_window(window.into(), |_, window, cx| {
            window.click(("record-set", 0usize), cx);
        })
        .unwrap();
        replace_editor(
            window,
            editor,
            "127.0.0.1 localhost\n10.0.0.2 saved.test\n",
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.click("current-row", cx);
            window.click("dialog-confirm", cx);
        })
        .unwrap();
        receive(window, &view, cx);
        cx.update(|cx| {
            let session = view.read(cx).session.as_ref().unwrap();
            assert_eq!(session.selection(), &Selection::Current);
            assert!(!session.is_dirty("local"));
            assert!(
                session.snapshot().config.sets[0]
                    .content
                    .contains("saved.test")
            );
        });
    }

    #[gpui_kit::test]
    fn gpui_failed_apply_preserves_draft_and_selection_and_clears_busy(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        let (window, view) = open_worker(cx, fixture.failing_worker());
        receive(window, &view, cx);
        let editor = editor_id(&view, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.click(("record-set", 0usize), cx);
        })
        .unwrap();
        let draft = "127.0.0.1 localhost\n10.0.0.3 retry.test\n";
        replace_editor(window, editor, draft, cx);
        cx.update_window(window.into(), |_, window, cx| window.click("save", cx))
            .unwrap();
        receive(window, &view, cx);

        cx.update(|cx| {
            let session = view.read(cx).session.as_ref().unwrap();
            assert_eq!(session.selection(), &Selection::RecordSet("local".into()));
            assert_eq!(session.draft("local"), Some(draft));
            assert!(!session.is_busy());
            assert_eq!(session.last_error().unwrap().code, "fixture_apply_failed");
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let label = window.find("error-panel").label().unwrap().to_owned();
            assert!(label.starts_with("fixture_apply_failed:"));
            assert!(label.contains("测试工作区"));
            assert!(label.contains("fixture apply failed"));
            assert_eq!(window.find("error-panel").role(), Some(Role::Alert));
            assert_eq!(window.find("copy-error").label(), Some("复制错误详情"));
            window.click("copy-error", cx);
        })
        .unwrap();
        cx.update(|cx| {
            let copied = cx.read_from_clipboard().unwrap().text().unwrap();
            assert!(copied.starts_with("fixture_apply_failed:"));
            assert!(copied.contains("fixture apply failed"));
        });

        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let bounds = visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.find("error-details").bounds()
        });
        let start = Point::new(bounds.left() + px(2.), bounds.top() + px(7.));
        let end = Point::new(bounds.left() + px(100.), bounds.top() + px(7.));
        visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        visual.update(|window, cx| window.draw(cx).clear(cx));

        let selected = visual.update(TextSelection::selected_text);
        assert!(!selected.is_empty());
        assert!(selected.len() < "fixture_apply_failed: fixture apply failed".len());
        visual.update(|_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string("not copied".into()));
        });
        visual.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-c"
        } else {
            "ctrl-c"
        });
        assert_eq!(
            visual.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap()),
            selected
        );
    }

    #[gpui_kit::test]
    fn gpui_worker_disconnect_preserves_draft_and_clears_busy(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        let (window, view) = open_worker(cx, fixture.panicking_worker());
        receive(window, &view, cx);
        let editor = editor_id(&view, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.click(("record-set", 0usize), cx);
        })
        .unwrap();
        let draft = "127.0.0.1 localhost\n10.0.0.10 disconnect.test\n";
        replace_editor(window, editor, draft, cx);
        cx.update_window(window.into(), |_, window, cx| window.click("save", cx))
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            let error = view
                .read(cx)
                .worker
                .recv_timeout(Duration::from_secs(2))
                .expect_err("worker response channel should disconnect");
            assert_eq!(error.code, "worker_stopped");
            view.update(cx, |app, cx| app.poll_worker(window, cx));
            window.render_frame(cx);
        })
        .unwrap();

        cx.update(|cx| {
            let app = view.read(cx);
            let session = app.session.as_ref().unwrap();
            assert_eq!(session.selection(), &Selection::RecordSet("local".into()));
            assert_eq!(session.draft("local"), Some(draft));
            assert!(!session.is_busy());
            assert!(app.worker_failed);
            assert_eq!(session.last_error().unwrap().code, "worker_stopped");
        });
    }

    #[gpui_kit::test]
    fn gpui_refresh_preserves_the_selected_draft(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        let (window, view) = open_fixture(cx, &fixture);
        receive(window, &view, cx);
        let editor = editor_id(&view, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.click(("record-set", 0usize), cx);
        })
        .unwrap();
        let draft = "127.0.0.1 localhost\n10.0.0.4 refresh.test\n";
        replace_editor(window, editor, draft, cx);
        let external = "127.0.0.1 localhost\n10.0.0.9 external.test\n";
        fs::write(fixture.root.join("current-hosts"), external).unwrap();
        cx.update_window(window.into(), |_, window, cx| window.click("refresh", cx))
            .unwrap();
        receive(window, &view, cx);

        cx.update(|cx| {
            let app = view.read(cx);
            let session = app.session.as_ref().unwrap();
            assert_eq!(session.selection(), &Selection::RecordSet("local".into()));
            assert_eq!(session.draft("local"), Some(draft));
            assert_eq!(session.snapshot().current, external);
            assert_eq!(app.editor_state.read(cx).value().as_ref(), draft);
            assert!(!session.is_busy());
        });
    }

    #[gpui_kit::test]
    fn gpui_enable_and_reorder_updates_current_precedence(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        let (window, view) = open_fixture(cx, &fixture);
        receive(window, &view, cx);
        let editor = editor_id(&view, cx);

        cx.update_window(window.into(), |_, window, cx| {
            window.click("open-create", cx);
            window.click("set-name", cx);
            window.input("Work", cx);
            window.click("name-submit", cx);
        })
        .unwrap();
        receive(window, &view, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.click(("record-set", 1usize), cx);
        })
        .unwrap();
        replace_editor(window, editor, "10.0.0.9 localhost\n", cx);
        cx.update_window(window.into(), |_, window, cx| window.click("save", cx))
            .unwrap();
        receive(window, &view, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.click(("enabled", 1usize), cx);
        })
        .unwrap();
        receive(window, &view, cx);
        cx.update(|cx| {
            let session = view.read(cx).session.as_ref().unwrap();
            assert!(session.snapshot().current.contains("127.0.0.1 localhost"));
        });

        cx.update_window(window.into(), |_, window, cx| {
            window.press("alt-up", cx);
        })
        .unwrap();
        receive(window, &view, cx);
        cx.update(|cx| {
            let session = view.read(cx).session.as_ref().unwrap();
            assert_eq!(session.snapshot().config.sets[0].name, "Work");
            assert!(session.snapshot().current.contains("10.0.0.9 localhost"));
        });
    }

    #[gpui_kit::test]
    fn gpui_dirty_delete_can_cancel_then_confirm(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        let (window, view) = open_fixture(cx, &fixture);
        receive(window, &view, cx);
        let editor = editor_id(&view, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.click(("record-set", 0usize), cx);
        })
        .unwrap();
        replace_editor(
            window,
            editor,
            "127.0.0.1 localhost\n10.0.0.7 dirty.test\n",
            cx,
        );

        cx.update_window(window.into(), |_, window, cx| {
            window.click("delete-set", cx);
            window.click("dialog-cancel", cx);
        })
        .unwrap();
        cx.update(|cx| {
            let session = view.read(cx).session.as_ref().unwrap();
            assert!(session.is_dirty("local"));
            assert_eq!(session.snapshot().config.sets.len(), 1);
        });

        cx.update_window(window.into(), |_, window, cx| {
            window.click("delete-set", cx);
            window.click("dialog-confirm", cx);
        })
        .unwrap();
        receive(window, &view, cx);
        cx.update_window(window.into(), |_, window, cx| {
            assert!(window.find("dialog-confirm").visible());
            window.click("dialog-confirm", cx);
        })
        .unwrap();
        receive(window, &view, cx);
        cx.update(|cx| {
            let session = view.read(cx).session.as_ref().unwrap();
            assert_eq!(session.selection(), &Selection::Current);
            assert!(session.snapshot().config.sets.is_empty());
            assert!(!session.is_busy());
        });
    }

    #[gpui_kit::test]
    fn gpui_rapid_save_clicks_dispatch_only_once(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        let (window, view) = open_fixture(cx, &fixture);
        receive(window, &view, cx);
        let editor = editor_id(&view, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.click(("record-set", 0usize), cx);
        })
        .unwrap();
        replace_editor(
            window,
            editor,
            "127.0.0.1 localhost\n10.0.0.6 once.test\n",
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.click("save", cx);
            window.click("save", cx);
        })
        .unwrap();
        receive(window, &view, cx);
        cx.update(|cx| {
            let app = view.read(cx);
            let session = app.session.as_ref().unwrap();
            assert_eq!(session.snapshot().config.revision, 1);
            assert!(!session.is_busy());
            assert!(matches!(app.worker.try_recv(), Ok(None)));
        });
    }

    #[gpui_kit::test]
    fn gpui_native_close_is_allowed_while_startup_is_still_loading(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        let (window, _view) = open_fixture(cx, &fixture);
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        assert!(visual.simulate_close());
    }

    #[gpui_kit::test]
    fn gpui_native_close_is_allowed_after_startup_failure(cx: &mut TestAppContext) {
        let worker = Worker::spawn_with(|| {
            Err(AppError::new(
                "fixture_startup_failed",
                "fixture startup failed",
            ))
        });
        let (window, view) = open_worker(cx, worker);
        receive(window, &view, cx);
        cx.update(|cx| {
            assert_eq!(
                view.read(cx).startup_error.as_ref().unwrap().code,
                "fixture_startup_failed"
            );
        });
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        assert!(visual.simulate_close());
    }

    #[gpui_kit::test]
    fn gpui_native_close_request_is_vetoed_while_dirty(cx: &mut TestAppContext) {
        let fixture = Fixture::new();
        let (window, view) = open_fixture(cx, &fixture);
        receive(window, &view, cx);
        let editor = editor_id(&view, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.click(("record-set", 0usize), cx);
        })
        .unwrap();
        replace_editor(
            window,
            editor,
            "127.0.0.1 localhost\n10.0.0.5 close.test\n",
            cx,
        );
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        assert!(!visual.simulate_close());
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("dialog-cancel").visible());
        })
        .unwrap();
        cx.update(|cx| {
            assert!(matches!(
                view.read(cx).session.as_ref().unwrap().confirmation(),
                Some(ConfirmationIntent::DirtyClose)
            ));
        });
    }
}
