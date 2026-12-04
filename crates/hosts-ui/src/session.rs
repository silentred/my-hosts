use std::collections::HashMap;

use hosts_core::{AppError, Change, CommandEnvelope, Snapshot};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    Current,
    RecordSet(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfirmationIntent {
    DirtySelection { target: Selection },
    DirtyClose,
    Delete { id: String },
    EmptyOutput { change: Change },
}

#[derive(Clone, Debug)]
enum ActiveRequest {
    Refresh,
    Change(CommandEnvelope),
}

#[derive(Clone, Debug)]
enum Transition {
    Select(Selection),
    Close,
}

#[derive(Clone, Debug)]
struct PendingTransition {
    transition: Transition,
    request_id: u64,
    save_id: String,
    save_content: String,
}

pub struct Session {
    selection: Selection,
    snapshot: Snapshot,
    drafts: HashMap<String, String>,
    next_request_id: u64,
    active: Option<(u64, ActiveRequest)>,
    current_stale: bool,
    last_error: Option<AppError>,
    confirmation: Option<ConfirmationIntent>,
    pending_transition: Option<PendingTransition>,
    close_ready: bool,
    import_draft: Option<String>,
}

impl Session {
    pub fn new(snapshot: Snapshot) -> Self {
        Self {
            selection: Selection::Current,
            snapshot,
            drafts: HashMap::new(),
            next_request_id: 1,
            active: None,
            current_stale: false,
            last_error: None,
            confirmation: None,
            pending_transition: None,
            close_ready: false,
            import_draft: None,
        }
    }

    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    pub fn select(&mut self, target: Selection) -> Result<(), AppError> {
        self.ensure_idle()?;
        self.validate_selection(&target)?;
        if target == self.selection {
            return Ok(());
        }
        if self.selected_is_dirty() {
            self.confirmation = Some(ConfirmationIntent::DirtySelection { target });
            return Err(AppError::new(
                "dirty_confirmation_required",
                "save or discard the current draft before changing selection",
            ));
        }
        self.confirmation = None;
        self.selection = target;
        Ok(())
    }

    pub fn edit(&mut self, content: String) -> Result<(), AppError> {
        self.ensure_idle()?;
        let Selection::RecordSet(id) = &self.selection else {
            return Err(AppError::new("read_only", "Current is read-only"));
        };
        if matches!(
            self.confirmation,
            Some(ConfirmationIntent::EmptyOutput { .. })
        ) {
            self.confirmation = None;
            self.pending_transition = None;
        }
        self.drafts.insert(id.clone(), content);
        self.last_error = None;
        Ok(())
    }

    pub fn begin_save(&mut self) -> Result<CommandEnvelope, AppError> {
        let Selection::RecordSet(id) = &self.selection else {
            return Err(AppError::new("read_only", "Current is read-only"));
        };
        let content = self
            .drafts
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::new("no_draft", "the selected record set has no draft"))?;
        self.begin_change(Change::Save {
            id: id.clone(),
            content,
        })
    }

    pub fn begin_create(&mut self, name: String) -> Result<CommandEnvelope, AppError> {
        self.begin_change(Change::Create { name })
    }

    pub fn begin_rename(&mut self, id: String, name: String) -> Result<CommandEnvelope, AppError> {
        self.begin_change(Change::Rename { id, name })
    }

    pub fn begin_toggle(&mut self, id: String, enabled: bool) -> Result<CommandEnvelope, AppError> {
        self.begin_change(Change::Toggle { id, enabled })
    }

    pub fn begin_reorder(&mut self, ids: Vec<String>) -> Result<CommandEnvelope, AppError> {
        self.begin_change(Change::Reorder { ids })
    }

    pub fn begin_reapply(&mut self) -> Result<CommandEnvelope, AppError> {
        self.begin_change(Change::Reapply)
    }

    pub fn begin_import(&mut self, name: String) -> Result<CommandEnvelope, AppError> {
        self.begin_change(Change::ImportExternal { name })
    }

    pub fn request_delete(&mut self, id: String) -> Result<(), AppError> {
        self.ensure_idle()?;
        if !self.snapshot.config.sets.iter().any(|set| set.id == id) {
            return Err(AppError::new(
                "record_set_not_found",
                format!("record set {id:?} was not found"),
            ));
        }
        self.confirmation = Some(ConfirmationIntent::Delete { id });
        Ok(())
    }

    pub fn confirm_delete(&mut self) -> Result<CommandEnvelope, AppError> {
        self.ensure_idle()?;
        let Some(ConfirmationIntent::Delete { id }) = self.confirmation.take() else {
            return Err(AppError::new(
                "confirmation_not_pending",
                "no record set deletion is awaiting confirmation",
            ));
        };
        self.begin_change(Change::Delete { id })
    }

    pub fn confirm_empty(&mut self) -> Result<CommandEnvelope, AppError> {
        self.ensure_idle()?;
        let Some(ConfirmationIntent::EmptyOutput { change }) = self.confirmation.take() else {
            return Err(AppError::new(
                "confirmation_not_pending",
                "no empty-output change is awaiting confirmation",
            ));
        };
        let command = self.begin_change_with_confirmation(change)?;
        self.rebind_pending_transition(&command);
        Ok(command)
    }

    pub fn begin_refresh(&mut self) -> Result<u64, AppError> {
        self.ensure_idle()?;
        let id = self.allocate_request_id();
        self.active = Some((id, ActiveRequest::Refresh));
        self.last_error = None;
        Ok(id)
    }

    pub fn active_request_id(&self) -> Option<u64> {
        self.active.as_ref().map(|(id, _)| *id)
    }

    pub fn complete(
        &mut self,
        request_id: u64,
        result: Result<Snapshot, AppError>,
        observed: Option<Snapshot>,
    ) {
        if self.active_request_id() != Some(request_id) {
            return;
        }
        let (_, request) = self.active.take().expect("active request ID was checked");
        match result {
            Ok(snapshot) => {
                self.snapshot = snapshot;
                self.current_stale = false;
                self.last_error = None;
                self.clear_invalid_pending_transition();
                self.finish_success(request_id, &request);
            }
            Err(error) => {
                if let Some(snapshot) = observed {
                    self.snapshot = snapshot;
                    self.current_stale = false;
                    self.clear_invalid_pending_transition();
                } else {
                    self.current_stale = true;
                }
                if let Some(draft) = &error.draft {
                    self.import_draft = Some(draft.clone());
                }
                if error.code == "empty_confirmation_required" {
                    if let ActiveRequest::Change(command) = &request {
                        self.confirmation = Some(ConfirmationIntent::EmptyOutput {
                            change: command.change.clone(),
                        });
                    }
                } else {
                    self.restore_dirty_confirmation();
                }
                self.last_error = Some(error);
            }
        }
    }

    pub fn draft(&self, id: &str) -> Option<&str> {
        self.drafts.get(id).map(String::as_str)
    }

    pub fn discard_draft(&mut self, id: &str) -> Result<(), AppError> {
        if !self.snapshot.config.sets.iter().any(|set| set.id == id) {
            return Err(AppError::new(
                "record_set_not_found",
                format!("record set {id:?} was not found"),
            ));
        }
        self.drafts.remove(id);
        Ok(())
    }

    pub fn is_dirty(&self, id: &str) -> bool {
        let Some(draft) = self.drafts.get(id) else {
            return false;
        };
        self.snapshot
            .config
            .sets
            .iter()
            .find(|set| set.id == id)
            .is_some_and(|set| set.content != *draft)
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    pub fn is_busy(&self) -> bool {
        self.active.is_some()
    }

    pub fn is_current_stale(&self) -> bool {
        self.current_stale
    }

    pub fn last_error(&self) -> Option<&AppError> {
        self.last_error.as_ref()
    }

    pub fn confirmation(&self) -> Option<&ConfirmationIntent> {
        self.confirmation.as_ref()
    }

    pub fn import_draft(&self) -> Option<&str> {
        self.import_draft.as_deref()
    }

    pub fn cancel_confirmation(&mut self) {
        self.confirmation = None;
        self.pending_transition = None;
    }

    pub fn confirm_dirty_discard(&mut self) -> Result<bool, AppError> {
        self.ensure_idle()?;
        let transition = match self.confirmation.take() {
            Some(ConfirmationIntent::DirtySelection { target }) => Transition::Select(target),
            Some(ConfirmationIntent::DirtyClose) => Transition::Close,
            other => {
                self.confirmation = other;
                return Err(AppError::new(
                    "confirmation_not_pending",
                    "no dirty draft decision is awaiting confirmation",
                ));
            }
        };
        if !self.transition_is_valid(&transition) {
            self.pending_transition = None;
            return Err(AppError::new(
                "record_set_not_found",
                "the requested selection target no longer exists",
            ));
        }
        if let Selection::RecordSet(id) = &self.selection {
            self.drafts.remove(id);
        }
        Ok(self.apply_transition(transition))
    }

    pub fn confirm_dirty_save(&mut self) -> Result<CommandEnvelope, AppError> {
        self.ensure_idle()?;
        let transition = match self.confirmation.take() {
            Some(ConfirmationIntent::DirtySelection { target }) => Transition::Select(target),
            Some(ConfirmationIntent::DirtyClose) => Transition::Close,
            other => {
                self.confirmation = other;
                return Err(AppError::new(
                    "confirmation_not_pending",
                    "no dirty draft decision is awaiting confirmation",
                ));
            }
        };
        let command = self.begin_save()?;
        let Change::Save { id, content } = &command.change else {
            unreachable!("begin_save always creates a Save change");
        };
        self.pending_transition = Some(PendingTransition {
            transition,
            request_id: self
                .active_request_id()
                .expect("begin_save activates a request"),
            save_id: id.clone(),
            save_content: content.clone(),
        });
        Ok(command)
    }

    pub fn request_close(&mut self) -> Result<bool, AppError> {
        self.ensure_idle()?;
        if self.selected_is_dirty() {
            self.confirmation = Some(ConfirmationIntent::DirtyClose);
            Ok(false)
        } else {
            Ok(true)
        }
    }

    pub fn take_close_ready(&mut self) -> bool {
        std::mem::take(&mut self.close_ready)
    }

    fn begin_change(&mut self, change: Change) -> Result<CommandEnvelope, AppError> {
        self.ensure_idle()?;
        let command = CommandEnvelope {
            expected_revision: self.snapshot.config.revision,
            confirm_empty: false,
            change,
        };
        self.activate_change(command.clone());
        Ok(command)
    }

    fn begin_change_with_confirmation(
        &mut self,
        change: Change,
    ) -> Result<CommandEnvelope, AppError> {
        let command = CommandEnvelope {
            expected_revision: self.snapshot.config.revision,
            confirm_empty: true,
            change,
        };
        self.activate_change(command.clone());
        Ok(command)
    }

    fn activate_change(&mut self, command: CommandEnvelope) {
        let id = self.allocate_request_id();
        self.active = Some((id, ActiveRequest::Change(command)));
        self.last_error = None;
    }

    fn allocate_request_id(&mut self) -> u64 {
        let id = self.next_request_id;
        self.next_request_id = self.next_request_id.checked_add(1).unwrap_or(1);
        id
    }

    fn ensure_idle(&self) -> Result<(), AppError> {
        if self.is_busy() {
            Err(AppError::new(
                "request_in_progress",
                "another service request is already in progress",
            ))
        } else {
            Ok(())
        }
    }

    fn validate_selection(&self, selection: &Selection) -> Result<(), AppError> {
        let Selection::RecordSet(id) = selection else {
            return Ok(());
        };
        if self.snapshot.config.sets.iter().any(|set| set.id == *id) {
            Ok(())
        } else {
            Err(AppError::new(
                "record_set_not_found",
                format!("record set {id:?} was not found"),
            ))
        }
    }

    fn selected_is_dirty(&self) -> bool {
        match &self.selection {
            Selection::Current => false,
            Selection::RecordSet(id) => self.is_dirty(id),
        }
    }

    fn finish_success(&mut self, request_id: u64, request: &ActiveRequest) {
        let completes_transition = self.pending_transition_matches(request_id, request);
        if let ActiveRequest::Change(command) = request {
            match &command.change {
                Change::Save { id, content } => {
                    if self.drafts.get(id) == Some(content) {
                        self.drafts.remove(id);
                    }
                }
                Change::Delete { id } => {
                    self.drafts.remove(id);
                    if self.selection == Selection::RecordSet(id.clone()) {
                        self.selection = Selection::Current;
                    }
                }
                Change::ImportExternal { .. } => self.import_draft = None,
                _ => {}
            }
        }
        if completes_transition {
            let pending = self
                .pending_transition
                .take()
                .expect("matching pending transition was checked");
            self.confirmation = None;
            self.apply_transition(pending.transition);
        } else if self.pending_transition.is_some() && self.confirmation.is_none() {
            self.restore_dirty_confirmation();
        }
    }

    fn restore_dirty_confirmation(&mut self) {
        self.confirmation =
            self.pending_transition
                .as_ref()
                .map(|pending| match &pending.transition {
                    Transition::Select(target) => ConfirmationIntent::DirtySelection {
                        target: target.clone(),
                    },
                    Transition::Close => ConfirmationIntent::DirtyClose,
                });
    }

    fn apply_transition(&mut self, transition: Transition) -> bool {
        self.pending_transition = None;
        match transition {
            Transition::Select(target) => {
                self.selection = target;
                false
            }
            Transition::Close => {
                self.close_ready = true;
                true
            }
        }
    }

    fn pending_transition_matches(&self, request_id: u64, request: &ActiveRequest) -> bool {
        let Some(pending) = &self.pending_transition else {
            return false;
        };
        let ActiveRequest::Change(CommandEnvelope {
            change: Change::Save { id, content },
            ..
        }) = request
        else {
            return false;
        };
        pending.request_id == request_id
            && pending.save_id == *id
            && pending.save_content == *content
            && self.drafts.get(id) == Some(content)
            && self.transition_is_valid(&pending.transition)
    }

    fn rebind_pending_transition(&mut self, command: &CommandEnvelope) {
        let Change::Save { id, content } = &command.change else {
            return;
        };
        let Some(pending) = &mut self.pending_transition else {
            return;
        };
        if pending.save_id == *id && pending.save_content == *content {
            pending.request_id = self
                .active
                .as_ref()
                .map(|(request_id, _)| *request_id)
                .expect("confirmed empty change activates a request");
        }
    }

    fn clear_invalid_pending_transition(&mut self) {
        let invalid = self
            .pending_transition
            .as_ref()
            .is_some_and(|pending| !self.transition_is_valid(&pending.transition));
        if !invalid {
            return;
        }
        self.pending_transition = None;
        if matches!(
            self.confirmation,
            Some(ConfirmationIntent::DirtySelection { .. })
        ) {
            self.confirmation = None;
        }
    }

    fn transition_is_valid(&self, transition: &Transition) -> bool {
        match transition {
            Transition::Select(target) => self.validate_selection(target).is_ok(),
            Transition::Close => true,
        }
    }
}
