//! Errors from the log writer and export.

use std::path::PathBuf;

/// Failure while opening, writing, compressing or exporting logs.
#[derive(Debug, thiserror::Error)]
pub enum LogError {
    /// Creating the logs folder or a log file failed.
    #[error("{path}: {source}")]
    Io {
        /// Path that failed.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// A log line was not valid JSON.
    #[error("{path}: invalid JSON log line: {source}")]
    Json {
        /// File that contained the line.
        path: PathBuf,
        /// JSON error.
        #[source]
        source: serde_json::Error,
    },
    /// The tracing subscriber was already installed.
    #[error("logging is already initialized")]
    AlreadyInitialized,
}

impl LogError {
    /// Build an I/O error for `path`.
    #[must_use]
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
