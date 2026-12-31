//! Errors from the data folder and JSON files.

use std::path::PathBuf;

/// Failure while reading or writing a dataman JSON file.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The file could not be read or written.
    #[error("{path}: {source}")]
    Io {
        /// File that failed.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// JSON syntax is invalid. The file is left unchanged.
    #[error("{path}:{line}:{column}: {message}")]
    Syntax {
        /// Damaged file.
        path: PathBuf,
        /// 1-based line.
        line: usize,
        /// 1-based column.
        column: usize,
        /// Parser message.
        message: String,
    },
    /// JSON parsed, but a field is wrong. The file is left unchanged.
    #[error("{path}: {location}: {message}")]
    Invalid {
        /// Damaged file.
        path: PathBuf,
        /// Field path such as `catalog.memory_limit_bytes`.
        location: String,
        /// What is wrong.
        message: String,
    },
    /// The file was written by a newer dataman and is open read-only.
    #[error("{path}: schema_version {found} is newer than {supported}; the file is read-only")]
    NewerSchema {
        /// File from a newer dataman.
        path: PathBuf,
        /// Version found in the file.
        found: u32,
        /// Version this build writes.
        supported: u32,
    },
    /// Saving was refused because the existing file is damaged or read-only.
    #[error("{path}: refusing to replace the existing file")]
    RefusingToReplace {
        /// File that was left unchanged.
        path: PathBuf,
    },
}
