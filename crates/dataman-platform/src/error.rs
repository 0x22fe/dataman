//! Errors from the per-OS file layer.

use std::io;
use std::path::PathBuf;

/// Failure while talking to the operating system about files or devices.
#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    /// An I/O call failed.
    #[error("{path}: {source}")]
    Io {
        /// Path that failed.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: io::Error,
    },
    /// The destination already exists. dataman never overwrites.
    #[error("{path}: refusing to overwrite an existing file")]
    AlreadyExists {
        /// Destination that already exists.
        path: PathBuf,
    },
    /// The path is a cloud placeholder whose contents are not on this computer.
    #[error("{path}: online-only cloud file; contents were not downloaded")]
    CloudPlaceholder {
        /// Placeholder path.
        path: PathBuf,
    },
    /// A device query did not finish in time.
    #[error("{path}: device query timed out")]
    TimedOut {
        /// Path or mount that hung.
        path: PathBuf,
    },
    /// Trash is not available, or the OS would have deleted the file permanently.
    #[error("{path}: cannot move this file to the trash")]
    TrashUnavailable {
        /// File that could not be recycled.
        path: PathBuf,
    },
    /// A fault-injection rule fired.
    #[error("{path}: injected {kind} fault")]
    Injected {
        /// Path of the call.
        path: PathBuf,
        /// Fault kind: fail, hang or crash.
        kind: &'static str,
    },
}

impl PlatformError {
    /// Wrap an I/O error for `path`.
    #[must_use]
    pub fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    /// I/O error kind, when this is an [`PlatformError::Io`].
    #[must_use]
    pub fn io_kind(&self) -> Option<io::ErrorKind> {
        match self {
            Self::Io { source, .. } => Some(source.kind()),
            Self::AlreadyExists { .. } => Some(io::ErrorKind::AlreadyExists),
            _ => None,
        }
    }
}
