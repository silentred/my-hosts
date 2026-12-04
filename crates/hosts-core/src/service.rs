use std::collections::HashSet;

use crate::{
    AppError, Change, CommandEnvelope, Config, Diagnostic, MergeResult, ParsedLine, Pending,
    RecordSet, Snapshot, Store, SyncStatus, digest, merge, parse,
};

pub trait HostsAccess {
    fn read(&self) -> Result<Vec<u8>, AppError>;
    fn apply(&self, expected_digest: &str, content: &str) -> Result<(), AppError>;
}

pub struct Service<H: HostsAccess> {
    store: Store,
    hosts: H,
}

impl<H: HostsAccess> Service<H> {
    pub fn open(store: Store, hosts: H) -> Result<Self, AppError> {
        let current = hosts.read()?;
        if store.load()?.is_none() {
            store.initialize(&current)?;
        }
        let service = Self { store, hosts };
        service.reconcile_pending(&current)?;
        Ok(service)
    }

    pub fn snapshot(&mut self) -> Result<Snapshot, AppError> {
        let current = self.hosts.read()?;
        self.reconcile_pending(&current)?;
        self.snapshot_from(current)
    }

    pub fn change(&mut self, command: CommandEnvelope) -> Result<Snapshot, AppError> {
        let current = self.hosts.read()?;
        let unresolved = self.reconcile_pending(&current)? == Recovery::Unresolved;
        let config = self.load_config()?;
        if command.expected_revision != config.revision {
            return Err(AppError::new(
                "stale_revision",
                format!(
                    "configuration revision {} is stale; current revision is {}",
                    command.expected_revision, config.revision
                ),
            ));
        }

        let explicit = matches!(
            command.change,
            Change::Reapply | Change::ImportExternal { .. }
        );
        if unresolved && !explicit {
            return Err(AppError::new(
                "recovery_required",
                "a previous hosts update must be resolved before making another change",
            ));
        }

        let current_digest = digest(&current);
        let external = current_digest != config.applied_digest;
        let (mut candidate, mode) = self.build_candidate(&config, &current, command.change)?;
        candidate.revision = config.revision.checked_add(1).ok_or_else(|| {
            AppError::new(
                "revision_overflow",
                "configuration revision cannot be incremented",
            )
        })?;

        match mode {
            ChangeMode::Local => self.commit_local(candidate),
            ChangeMode::System { explicit } => {
                let merged = merge(&candidate.sets).map_err(validation_error)?;
                if !has_mapping(&merged) && !command.confirm_empty {
                    return Err(AppError::new(
                        "empty_confirmation_required",
                        "this change would remove every hosts mapping",
                    ));
                }
                if external && !explicit {
                    return Err(AppError::new(
                        "external_change",
                        "the system hosts file changed outside this application",
                    ));
                }
                self.commit_system(
                    config,
                    candidate,
                    current,
                    current_digest,
                    merged,
                    unresolved,
                )
            }
        }
    }

    fn build_candidate(
        &self,
        config: &Config,
        current: &[u8],
        change: Change,
    ) -> Result<(Config, ChangeMode), AppError> {
        let mut candidate = config.clone();
        let mode = match change {
            Change::Create { name } => {
                candidate.sets.push(RecordSet {
                    id: next_id(config, "set"),
                    name: valid_name(name)?,
                    content: String::new(),
                    enabled: false,
                });
                ChangeMode::Local
            }
            Change::Rename { id, name } => {
                find_set_mut(&mut candidate, &id)?.name = valid_name(name)?;
                ChangeMode::Local
            }
            Change::Save { id, content } => {
                let set = find_set_mut(&mut candidate, &id)?;
                let enabled = set.enabled;
                let mut edited = set.clone();
                edited.content = content;
                if let Err(diagnostics) = parse(&edited) {
                    return Err(validation_error(diagnostics));
                }
                *set = edited;
                if enabled {
                    ChangeMode::System { explicit: false }
                } else {
                    ChangeMode::Local
                }
            }
            Change::Toggle { id, enabled } => {
                find_set_mut(&mut candidate, &id)?.enabled = enabled;
                ChangeMode::System { explicit: false }
            }
            Change::Delete { id } => {
                let index = find_set_index(&candidate, &id)?;
                let enabled = candidate.sets[index].enabled;
                candidate.sets.remove(index);
                if enabled {
                    ChangeMode::System { explicit: false }
                } else {
                    ChangeMode::Local
                }
            }
            Change::Reorder { ids } => {
                validate_reorder(&candidate, &ids)?;
                let old_merged = merge(&candidate.sets).map_err(validation_error)?;
                candidate.sets.sort_by_key(|set| {
                    ids.iter()
                        .position(|id| id == &set.id)
                        .expect("reorder IDs were validated")
                });
                let new_merged = merge(&candidate.sets).map_err(validation_error)?;
                if old_merged.content == new_merged.content {
                    ChangeMode::Local
                } else {
                    ChangeMode::System { explicit: false }
                }
            }
            Change::Reapply => ChangeMode::System { explicit: true },
            Change::ImportExternal { name } => {
                let content = decode_current(current)?;
                let imported = RecordSet {
                    id: next_id(config, "import"),
                    name: valid_name(name)?,
                    content: content.clone(),
                    enabled: true,
                };
                if let Err(diagnostics) = parse(&imported) {
                    return Err(validation_error(diagnostics).with_draft(content));
                }
                candidate.sets.insert(0, imported);
                ChangeMode::System { explicit: true }
            }
        };
        Ok((candidate, mode))
    }

    fn commit_local(&mut self, candidate: Config) -> Result<Snapshot, AppError> {
        if let Err(error) = self.store.save(&candidate)
            && self.store.load()?.as_ref() != Some(&candidate)
        {
            return Err(error);
        }
        self.snapshot()
    }

    fn commit_system(
        &mut self,
        before: Config,
        mut candidate: Config,
        current: Vec<u8>,
        before_digest: String,
        merged: MergeResult,
        replace_pending: bool,
    ) -> Result<Snapshot, AppError> {
        let target_digest = digest(merged.content.as_bytes());
        candidate.applied_digest = target_digest.clone();

        let pending = Pending {
            before,
            candidate: candidate.clone(),
            before_digest: before_digest.clone(),
            target_digest: target_digest.clone(),
            target_content: merged.content.clone(),
        };

        if current == merged.content.as_bytes() {
            if replace_pending {
                self.store.save_pending(&pending)?;
                let after = self.hosts.read()?;
                if digest(&after) != target_digest {
                    return Err(AppError::new(
                        "recovery_required",
                        "the hosts file changed while committing a byte-identical recovery",
                    ));
                }
                self.store.save(&candidate)?;
                self.store.clear_pending()?;
                return self.snapshot_from(after);
            }
            return self.commit_local(candidate);
        }

        self.store.save_pending(&pending)?;

        if let Err(apply_error) = self.hosts.apply(&before_digest, &merged.content) {
            let after = self.hosts.read()?;
            return match digest(&after) {
                actual if actual == target_digest => {
                    self.store.save(&candidate)?;
                    self.store.clear_pending()?;
                    self.snapshot_from(after)
                }
                actual if actual == before_digest => {
                    self.store.clear_pending()?;
                    Err(apply_error)
                }
                _ => Err(AppError::new(
                    "recovery_required",
                    "the hosts file changed while an update outcome was uncertain",
                )),
            };
        }

        let after = self.hosts.read()?;
        if digest(&after) != target_digest {
            return Err(AppError::new(
                "recovery_required",
                "the hosts file did not match the verified update after apply",
            ));
        }
        self.store.save(&candidate)?;
        self.store.clear_pending()?;
        self.snapshot_from(after)
    }

    fn snapshot_from(&self, current: Vec<u8>) -> Result<Snapshot, AppError> {
        let config = self.load_config()?;
        let pending = self.store.load_pending()?;
        let current_digest = digest(&current);
        let status = if pending.is_some() {
            SyncStatus::RecoveryRequired
        } else if current_digest == config.applied_digest {
            SyncStatus::Synced
        } else {
            SyncStatus::ExternalChange
        };
        let (overrides, diagnostics) = match merge(&config.sets) {
            Ok(result) => (result.overrides, Vec::new()),
            Err(diagnostics) => (Vec::new(), diagnostics),
        };
        Ok(Snapshot {
            config,
            current: decode_current(&current)?,
            status,
            overrides,
            diagnostics,
        })
    }

    fn reconcile_pending(&self, current: &[u8]) -> Result<Recovery, AppError> {
        let Some(pending) = self.store.load_pending()? else {
            return Ok(Recovery::None);
        };
        validate_pending(&pending)?;
        let durable = self.load_config()?;
        if durable != pending.before && durable != pending.candidate {
            return Err(AppError::new(
                "invalid_pending",
                "pending transaction does not match the durable configuration",
            ));
        }

        let actual = digest(current);
        if actual == pending.target_digest {
            if durable != pending.candidate {
                self.store.save(&pending.candidate)?;
            }
            self.store.clear_pending()?;
            Ok(Recovery::Completed)
        } else if actual == pending.before_digest {
            if durable == pending.candidate {
                return Err(AppError::new(
                    "recovery_required",
                    "the candidate configuration was committed but hosts contains the prior bytes",
                ));
            }
            self.store.clear_pending()?;
            Ok(Recovery::Abandoned)
        } else {
            Ok(Recovery::Unresolved)
        }
    }

    fn load_config(&self) -> Result<Config, AppError> {
        self.store.load()?.ok_or_else(|| {
            AppError::new(
                "missing_config",
                "the hosts configuration has not been initialized",
            )
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Recovery {
    None,
    Completed,
    Abandoned,
    Unresolved,
}

enum ChangeMode {
    Local,
    System { explicit: bool },
}

fn validation_error(diagnostics: Vec<Diagnostic>) -> AppError {
    AppError::with_diagnostics(
        "invalid_hosts",
        "one or more record sets contain invalid hosts entries",
        diagnostics,
    )
}

fn valid_name(name: String) -> Result<String, AppError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AppError::new(
            "invalid_name",
            "record set names must not be empty",
        ));
    }
    Ok(trimmed.to_owned())
}

fn find_set_mut<'a>(config: &'a mut Config, id: &str) -> Result<&'a mut RecordSet, AppError> {
    config
        .sets
        .iter_mut()
        .find(|set| set.id == id)
        .ok_or_else(|| {
            AppError::new(
                "record_set_not_found",
                format!("record set not found: {id}"),
            )
        })
}

fn find_set_index(config: &Config, id: &str) -> Result<usize, AppError> {
    config
        .sets
        .iter()
        .position(|set| set.id == id)
        .ok_or_else(|| {
            AppError::new(
                "record_set_not_found",
                format!("record set not found: {id}"),
            )
        })
}

fn validate_reorder(config: &Config, ids: &[String]) -> Result<(), AppError> {
    let expected: HashSet<_> = config.sets.iter().map(|set| set.id.as_str()).collect();
    let actual: HashSet<_> = ids.iter().map(String::as_str).collect();
    if ids.len() != config.sets.len() || actual.len() != ids.len() || actual != expected {
        return Err(AppError::new(
            "invalid_reorder",
            "reorder IDs must be an exact permutation of all record sets",
        ));
    }
    Ok(())
}

fn next_id(config: &Config, prefix: &str) -> String {
    let revision = config.revision.saturating_add(1);
    let mut suffix = 0_u64;
    loop {
        let id = if suffix == 0 {
            format!("{prefix}-{revision}")
        } else {
            format!("{prefix}-{revision}-{suffix}")
        };
        if config.sets.iter().all(|set| set.id != id) {
            return id;
        }
        suffix += 1;
    }
}

fn decode_current(bytes: &[u8]) -> Result<String, AppError> {
    String::from_utf8(bytes.to_vec()).map_err(|error| {
        AppError::new(
            "invalid_hosts_encoding",
            format!("system hosts content is not UTF-8: {error}"),
        )
    })
}

fn has_mapping(merged: &MergeResult) -> bool {
    let rendered = RecordSet {
        id: "rendered".to_owned(),
        name: "Rendered".to_owned(),
        content: merged.content.clone(),
        enabled: true,
    };
    parse(&rendered).is_ok_and(|parsed| {
        parsed
            .lines
            .iter()
            .any(|line| matches!(line, ParsedLine::Record(_)))
    })
}

fn validate_pending(pending: &Pending) -> Result<(), AppError> {
    let valid_revision = pending.before.revision.checked_add(1) == Some(pending.candidate.revision);
    let valid_target = digest(pending.target_content.as_bytes()) == pending.target_digest;
    let valid_digests = is_sha256_digest(&pending.before_digest)
        && pending.candidate.applied_digest == pending.target_digest;
    let valid_content =
        merge(&pending.candidate.sets).is_ok_and(|merged| merged.content == pending.target_content);
    if valid_revision && valid_target && valid_digests && valid_content {
        Ok(())
    } else {
        Err(AppError::new(
            "invalid_pending",
            "pending transaction fields are inconsistent",
        ))
    }
}

fn is_sha256_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
