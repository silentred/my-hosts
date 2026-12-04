use std::net::IpAddr;

use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordSet {
    pub id: String,
    pub name: String,
    pub content: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    pub revision: u64,
    pub sets: Vec<RecordSet>,
    pub applied_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Pending {
    pub before: Config,
    pub candidate: Config,
    pub before_digest: String,
    pub target_digest: String,
    pub target_content: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub set_id: String,
    pub line: usize,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    pub set_id: String,
    pub set_name: String,
    pub line: usize,
    pub ip: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Override {
    pub domain: String,
    pub winner: Origin,
    pub loser: Origin,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeResult {
    pub content: String,
    pub overrides: Vec<Override>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommandEnvelope {
    pub expected_revision: u64,
    pub confirm_empty: bool,
    pub change: Change,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Change {
    Create { name: String },
    Rename { id: String, name: String },
    Save { id: String, content: String },
    Toggle { id: String, enabled: bool },
    Delete { id: String },
    Reorder { ids: Vec<String> },
    Reapply,
    ImportExternal { name: String },
}

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum StrictChange {
    Create { name: String },
    Rename { id: String, name: String },
    Save { id: String, content: String },
    Toggle { id: String, enabled: bool },
    Delete { id: String },
    Reorder { ids: Vec<String> },
    Reapply {},
    ImportExternal { name: String },
}

impl<'de> Deserialize<'de> for Change {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(match StrictChange::deserialize(deserializer)? {
            StrictChange::Create { name } => Self::Create { name },
            StrictChange::Rename { id, name } => Self::Rename { id, name },
            StrictChange::Save { id, content } => Self::Save { id, content },
            StrictChange::Toggle { id, enabled } => Self::Toggle { id, enabled },
            StrictChange::Delete { id } => Self::Delete { id },
            StrictChange::Reorder { ids } => Self::Reorder { ids },
            StrictChange::Reapply {} => Self::Reapply,
            StrictChange::ImportExternal { name } => Self::ImportExternal { name },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncStatus {
    Synced,
    ExternalChange,
    RecoveryRequired,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Snapshot {
    pub config: Config,
    pub current: String,
    pub status: SyncStatus,
    pub overrides: Vec<Override>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedSet {
    pub lines: Vec<ParsedLine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParsedLine {
    Blank { line: usize },
    Comment { line: usize, comment: String },
    Record(ParsedRecord),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedRecord {
    pub line: usize,
    pub ip: IpAddr,
    pub domains: Vec<String>,
    pub comment: Option<String>,
}
