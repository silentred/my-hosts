mod error;
mod merge;
mod model;
mod parse;
mod store;

pub use error::AppError;
pub use merge::merge;
pub use model::{
    Config, Diagnostic, MergeResult, Origin, Override, ParsedLine, ParsedRecord, ParsedSet,
    Pending, RecordSet,
};
pub use parse::parse;
pub use store::Store;

use sha2::{Digest, Sha256};

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
