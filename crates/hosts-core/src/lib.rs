mod error;
#[cfg(target_os = "macos")]
pub mod macos_security;
mod merge;
mod model;
mod parse;
mod service;
mod store;

pub use error::AppError;
pub use merge::{OriginIndex, OriginKey, merge, merge_with_origins, origin_key};
pub use model::{
    Change, CommandEnvelope, Config, Diagnostic, MergeResult, Origin, Override, ParsedLine,
    ParsedRecord, ParsedSet, Pending, RecordSet, Snapshot, SyncStatus,
};
pub use parse::parse;
pub use service::{HostsAccess, Service};
pub use store::{DEFAULT_RECORD_SET_NAME, Store};

use sha2::{Digest, Sha256};

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
