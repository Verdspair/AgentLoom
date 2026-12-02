use thiserror::Error;

#[derive(Debug, Error)]
pub enum NetError {
    #[error("invalid network input: {0}")]
    Invalid(&'static str),
    #[error("connection or operation is not permitted by local policy")]
    PolicyDenied,
    #[error("peer authentication failed")]
    Authentication,
    #[error("operation or invitation has expired")]
    Expired,
    #[error("replayed operation or invitation")]
    Replay,
    #[error("attempt or resource limit reached")]
    RateLimited,
    #[error("operation conflicts with existing state")]
    Conflict,
    #[error("requested network service is unavailable")]
    Unavailable,
    #[error("network operation timed out")]
    Timeout,
    #[error("invalid control protocol message")]
    Protocol,
    #[error("network I/O failed")]
    Io(#[from] std::io::Error),
    #[error("cryptographic validation failed")]
    Crypto(#[from] loom_crypto::CryptoError),
    #[error("TLS setup or validation failed")]
    Tls(#[from] rustls::Error),
    #[error("local REST request failed")]
    Http(#[from] reqwest::Error),
}

pub type Result<T> = std::result::Result<T, NetError>;
