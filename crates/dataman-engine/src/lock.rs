//! Exclusive catalog lock in the data folder.

use std::fs::{File, OpenOptions};
use std::path::Path;

use crate::error::EngineError;

/// Held catalog lock. Dropping the file releases it.
pub struct CatalogLock {
    _file: File,
}

/// Held commit lock. Dropping the file releases it.
pub struct CommitLock {
    _file: File,
}

impl CatalogLock {
    /// Take the catalog lock, or return [`EngineError::CatalogBusy`].
    ///
    /// # Errors
    ///
    /// Returns [`EngineError`] when the lock file cannot be created or is held.
    pub fn acquire(data_dir: &Path) -> Result<Self, EngineError> {
        let path = data_dir.join("catalog.lock");
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|source| EngineError::Io {
                path: path.clone(),
                source,
            })?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(_) => Err(EngineError::CatalogBusy),
        }
    }
}

impl CommitLock {
    /// Take the commit lock, or return [`EngineError::CommitBusy`].
    ///
    /// # Errors
    ///
    /// Returns [`EngineError`] when the lock file cannot be created or is held.
    pub fn acquire(data_dir: &Path) -> Result<Self, EngineError> {
        let path = data_dir.join("commit.lock");
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|source| EngineError::Io {
                path: path.clone(),
                source,
            })?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(_) => Err(EngineError::CommitBusy),
        }
    }
}
