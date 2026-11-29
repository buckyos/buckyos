use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FeedError {
    #[error("invalid data: {0}")]
    InvalidData(String),
    #[error("io error: {0}")]
    Io(String),
    #[error("rejected: {0}")]
    Rejected(String),
    #[error("settings unavailable: {0}")]
    Settings(String),
    #[error("validation failed: {0}")]
    Validation(String),
    #[error("local layer failed: {0}")]
    LocalLayer(String),
}

pub type Result<T> = std::result::Result<T, FeedError>;

impl From<std::io::Error> for FeedError {
    fn from(err: std::io::Error) -> Self {
        FeedError::Io(err.to_string())
    }
}

pub(crate) fn invalid(msg: impl Into<String>) -> FeedError {
    FeedError::InvalidData(msg.into())
}
