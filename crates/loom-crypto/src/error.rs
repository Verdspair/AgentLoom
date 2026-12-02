use thiserror::Error;

pub type Result<T> = std::result::Result<T, CryptoError>;

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum CryptoError {
    #[error("invalid cryptographic input")]
    InvalidInput,
    #[error("invalid or non-deterministic encoding")]
    InvalidEncoding,
    #[error("unsupported version, algorithm, or parameters")]
    Unsupported,
    #[error("authentication failed")]
    Authentication,
    #[error("operation is not currently authorized")]
    Unauthorized,
    #[error("local cryptographic state is locked")]
    Locked,
    #[error("cryptographic state conflict")]
    Conflict,
    #[error("authorization is frozen because of a verified fork")]
    FrozenForFork,
    #[error("authorization rollback detected")]
    Rollback,
    #[error("native protected storage or durable state failed")]
    Storage,
    #[error("system randomness is unavailable")]
    Entropy,
}
