//! Errors from the data folder, JSON files and SQLite databases.

use std::path::PathBuf;

/// Failure while reading or writing a dataman JSON file or database.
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
    /// SQLite reported an error.
    #[error("{path}: {message}")]
    Database {
        /// Database file.
        path: PathBuf,
        /// SQLite or store message.
        message: String,
    },
    /// The catalog is damaged and must be rebuilt before it can be used.
    #[error("{path}: the catalog is damaged and can be rebuilt by scanning again")]
    CatalogDamaged {
        /// Damaged catalog file.
        path: PathBuf,
    },
    /// The journal cannot accept writes.
    #[error("{path}: the journal is not writable: {reason}")]
    JournalReadOnly {
        /// Journal file.
        path: PathBuf,
        /// Why writes are refused.
        reason: String,
    },
    /// The writer thread is gone.
    #[error("the database writer stopped")]
    WriterStopped,
    /// A changing command cannot start because the journal cannot record it.
    #[error("cannot record this operation in the journal")]
    OperationNotRecorded,
}
