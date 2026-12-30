use std::path::PathBuf;

use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),

    #[error("design {0} not found")]
    DesignNotFound(Uuid),

    #[error("no library location has been chosen yet")]
    NoLibrary,

    #[error("invalid library location {path}: {reason}")]
    InvalidLibrary { path: PathBuf, reason: String },

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("semantic search is unavailable: no embedding model is configured")]
    NoEmbedder,

    #[error("embedding failed: {0}")]
    Embedding(String),
}

pub type Result<T> = std::result::Result<T, Error>;
