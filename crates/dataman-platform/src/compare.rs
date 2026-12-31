//! Compare recorded journal paths with the disk, as far as this layer can.

use std::path::{Path, PathBuf};

use crate::error::PlatformError;
use crate::fs::FileSystem;
use crate::identity::FileId;
use crate::meta::FileMeta;

/// One path recorded in the journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedPath {
    /// Path bytes already converted to an OS path.
    pub path: PathBuf,
    /// Recorded identity, if the journal stored one.
    pub file_id: Option<FileId>,
    /// Recorded size, if known.
    pub size: Option<u64>,
    /// Recorded mtime in nanoseconds, if known.
    pub mtime_ns: Option<i128>,
}

/// Result of looking up one recorded path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathObservation {
    /// Nothing exists at that path.
    Missing {
        /// Path that was checked.
        path: PathBuf,
    },
    /// Something exists. Identity, size and time are filled from disk.
    Present {
        /// Path that was checked.
        path: PathBuf,
        /// Current metadata.
        meta: FileMeta,
        /// True when a recorded identity was present and matches.
        identity_matches: Option<bool>,
        /// True when a recorded size was present and matches.
        size_matches: Option<bool>,
        /// True when a recorded mtime was present and matches.
        mtime_matches: Option<bool>,
    },
}

/// Observations for one file-change row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeObservation {
    /// Journal row id.
    pub change_id: i64,
    /// Old path, if recorded.
    pub old: Option<PathObservation>,
    /// New path, if recorded.
    pub new: Option<PathObservation>,
}

/// Disk comparison of a restored journal.
///
/// This layer reports what is on disk. Deciding retry, done or needs-attention
/// is the plan engine's job and is not done here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskComparison {
    /// One observation per file-change row that was supplied.
    pub changes: Vec<ChangeObservation>,
}

/// Look up `path` without following a final symlink.
///
/// # Errors
///
/// Returns [`PlatformError`] when metadata fails for a reason other than not found.
pub fn observe_path(
    fs: &dyn FileSystem,
    recorded: &RecordedPath,
) -> Result<PathObservation, PlatformError> {
    match fs.metadata(&recorded.path) {
        Ok(meta) => {
            let identity_matches = recorded
                .file_id
                .as_ref()
                .map(|expected| meta.file_id.as_ref().is_some_and(|found| found == expected));
            let size_matches = recorded.size.map(|expected| meta.size == expected);
            let mtime_matches = recorded
                .mtime_ns
                .map(|expected| meta.mtime_ns == Some(expected));
            Ok(PathObservation::Present {
                path: recorded.path.clone(),
                meta,
                identity_matches,
                size_matches,
                mtime_matches,
            })
        }
        Err(error) if error.io_kind() == Some(std::io::ErrorKind::NotFound) => {
            Ok(PathObservation::Missing {
                path: recorded.path.clone(),
            })
        }
        Err(error) => Err(error),
    }
}

/// Compare recorded old and new paths with the disk.
///
/// # Errors
///
/// Returns [`PlatformError`] when a path cannot be queried.
pub fn compare_recorded_change(
    fs: &dyn FileSystem,
    change_id: i64,
    old: Option<&RecordedPath>,
    new: Option<&RecordedPath>,
) -> Result<ChangeObservation, PlatformError> {
    Ok(ChangeObservation {
        change_id,
        old: match old {
            Some(path) => Some(observe_path(fs, path)?),
            None => None,
        },
        new: match new {
            Some(path) => Some(observe_path(fs, path)?),
            None => None,
        },
    })
}

/// True when `path` exists.
///
/// # Errors
///
/// Returns [`PlatformError`] when metadata fails for a reason other than not found.
pub fn path_exists(fs: &dyn FileSystem, path: &Path) -> Result<bool, PlatformError> {
    match fs.metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.io_kind() == Some(std::io::ErrorKind::NotFound) => Ok(false),
        Err(error) => Err(error),
    }
}
