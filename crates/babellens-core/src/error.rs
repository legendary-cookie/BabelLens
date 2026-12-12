use thiserror::Error;

#[derive(Debug, Error)]
pub enum BabelError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("provider '{provider}' error: {message}")]
    Provider { provider: String, message: String },

    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("model '{0}' is not installed locally")]
    ModelNotInstalled(String),

    #[error("checksum mismatch for {file}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        file: String,
        expected: String,
        actual: String,
    },

    #[error("capture error: {0}")]
    Capture(String),

    #[error("feature not enabled: {0}")]
    FeatureDisabled(String),
}

pub type Result<T> = std::result::Result<T, BabelError>;
