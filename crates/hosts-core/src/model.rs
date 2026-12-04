use std::net::IpAddr;

use serde::{Deserialize, Serialize};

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
