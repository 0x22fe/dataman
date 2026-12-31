//! Errors from single-pass analysis.

use std::path::PathBuf;

use dataman_platform::PlatformError;

/// Failure while analyzing one file.
#[derive(Debug, thiserror::Error)]
pub enum AnalyzeError {
    /// The file layer failed.
    #[error(transparent)]
    Platform(#[from] PlatformError),
    /// Analysis was cancelled. Reads stop within one 1 MB block.
    #[error("{path}: analysis cancelled")]
    Cancelled {
        /// File that was being read.
        path: PathBuf,
    },
    /// The file changed during the read, including after one retry.
    #[error("{path}: file changed while it was being read")]
    Changed {
        /// File that changed.
        path: PathBuf,
    },
    /// The path is not a regular file.
    #[error("{path}: not a regular file")]
    NotAFile {
        /// Path that was skipped.
        path: PathBuf,
    },
}
