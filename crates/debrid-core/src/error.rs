use thiserror::Error;

#[derive(Debug, Error)]
pub enum DebridError {
    #[error("Network request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("Database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("{}", crate::debrid::friendly_provider_error(.provider, .message))]
    Api { provider: String, message: String },

    #[error("{}", crate::debrid::friendly_provider_error(.provider, .message))]
    Auth { provider: String, message: String },

    #[error("No active debrid account configured. Add an API key in Settings.")]
    NoActiveAccount,

    #[error("Not found: {0}")]
    NotFound(String),

    #[error("Invalid input: {0}")]
    InvalidInput(String),

    #[error("Unsupported operation: {0}")]
    Unsupported(String),

    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, DebridError>;
