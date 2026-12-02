pub mod blocks;
pub mod error;
pub mod glob;
pub mod inheritance;
pub mod inspector;
pub mod model;
pub mod path_ref;
pub mod planner;
pub mod protocol;
mod scan;
pub mod schema;

pub use blocks::*;
pub use error::AdapterError;
pub use glob::GlobPattern;
pub use inheritance::*;
pub use inspector::*;
pub use model::*;
pub use path_ref::{FilePathRef, PathRef, is_slug, resolve_path_ref};
pub use planner::*;
pub use protocol::*;
pub use scan::ScanLimits;
pub use schema::*;

use serde::Serialize;
use sha2::{Digest as ShaDigest, Sha256};

pub fn digest_bytes(bytes: &[u8]) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
}

pub fn digest_json<T: Serialize + ?Sized>(value: &T) -> Result<String, AdapterError> {
    let bytes = serde_jcs::to_vec(value)
        .map_err(|_| AdapterError::bad_input("Value cannot be canonicalized"))?;
    Ok(digest_bytes(&bytes))
}

pub fn is_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    })
}
