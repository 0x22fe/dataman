//! Errors from engine commands.

use std::path::PathBuf;

/// Failure while running an engine command.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// The store failed.
    #[error(transparent)]
    Store(#[from] dataman_store::StoreError),
    /// The file layer failed.
    #[error(transparent)]
    Platform(#[from] dataman_platform::PlatformError),
    /// A path could not be stored exactly.
    #[error("{0}")]
    Path(#[from] dataman_model::PathError),
    /// JSON settings could not be written.
    #[error("{0}")]
    Json(#[from] serde_json::Error),
    /// Live cataloging is not in this revision.
    #[error("live cataloging is not available yet")]
    LiveUnavailable,
    /// `--resume` was given but no unfinished scan exists.
    #[error("there is no unfinished catalog to resume")]
    NothingToResume,
    /// Another catalog is already running.
    #[error("another catalog is already running")]
    CatalogBusy,
    /// A requested root does not exist.
    #[error("{path}: path does not exist")]
    MissingRoot {
        /// Root that was requested.
        path: PathBuf,
    },
    /// Cataloging was cancelled or interrupted.
    #[error("catalog interrupted")]
    Interrupted,
    /// The catalog database is damaged.
    #[error("the catalog is damaged and must be rebuilt")]
    CatalogDamaged,
    /// I/O outside the store.
    #[error("{path}: {source}")]
    Io {
        /// Path that failed.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
}

impl EngineError {
    /// Process exit code for this error.
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Interrupted => 130,
            _ => 1,
        }
    }
}
