mod error;
mod merge;
mod model;
mod parse;
mod service;
mod store;

pub use error::AppError;
pub use merge::merge;
pub use model::{
    Change, CommandEnvelope, Config, Diagnostic, MergeResult, Origin, Override, ParsedLine,
    ParsedRecord, ParsedSet, Pending, RecordSet, Snapshot, SyncStatus,
};
pub use parse::parse;
pub use service::{HostsAccess, Service};
pub use store::Store;
#[cfg(windows)]
pub use store::{secure_current_user_path, validate_current_user_path};

use sha2::{Digest, Sha256};

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
