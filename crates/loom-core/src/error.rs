use loom_adapter::AdapterError;
use loom_crypto::{CryptoError, firewall::DeniedCategory};
use thiserror::Error;

pub type Result<T> = std::result::Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("io failure: {0}")]
    Io(#[from] std::io::Error),
    #[error("sqlite failure: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json serialization failure: {0}")]
    Json(#[from] serde_json::Error),
    #[error("crypto failure: {0}")]
    Crypto(#[from] CryptoError),
    #[error("adapter failure: {0}")]
    Adapter(#[from] AdapterError),
    #[error("secret firewall denied category: {0}")]
    SecretDenied(#[from] DeniedCategory),
    #[error("schema validation failed: {0}")]
    SchemaValidation(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("unauthorized operation: {0}")]
    Unauthorized(String),
    #[error("conflict detected: {0}")]
    Conflict(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("stale plan or baseline: {0}")]
    StalePlan(String),
    #[error("path boundary violation: {0}")]
    PathEscape(String),
    #[error("refinement blocked: {0}")]
    RefinementBlocked(String),
    #[error("network failure: {0}")]
    Network(String),
    #[error("invalid state transition: {0}")]
    State(String),
    #[error("storage error: {0}")]
    Storage(String),
    #[error("incomplete dependency closure: {0}")]
    IncompleteClosure(String),
}
