//! Open the catalog and journal databases that live in the data folder.

use std::fs;
use std::path::PathBuf;

use dataman_model::StoredPath;
use dataman_platform::{DiskComparison, FileSystem, RealFs, RecordedPath, compare_recorded_change};

use crate::catalog::{CatalogDb, CatalogOptions};
use crate::data_dir::DataDir;
use crate::error::StoreError;
use crate::journal::{FileChangeRow, JournalDb, JournalOpen};
use crate::sqlite::{shm_path, wal_path};

/// Health of the catalog after [`Store::open`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogHealth {
    /// Catalog opened normally.
    Ok,
    /// Catalog is damaged. Scanning again rebuilds it. User files are not at risk.
    Damaged {
        /// Damaged catalog path.
        path: PathBuf,
    },
    /// Catalog was not opened. [`Store::open_journal`] leaves it closed.
    NotOpened,
}

/// Opened catalog and journal.
pub struct Store {
    data_dir: DataDir,
    catalog: Option<CatalogDb>,
    catalog_health: CatalogHealth,
    journal: JournalDb,
    catalog_options: CatalogOptions,
    disk_comparison: Option<DiskComparison>,
}

impl Store {
    /// Open `catalog.db` and `journal.db` in `data_dir`.
    ///
    /// A damaged catalog is reported and left in place. A damaged journal is kept,
    /// the last backup is restored when one exists, and file changes stay blocked
    /// until a later disk comparison.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the journal cannot be opened at all.
    pub fn open(data_dir: DataDir) -> Result<Self, StoreError> {
        Self::open_with(data_dir, CatalogOptions::default())
    }

    /// Open both databases with catalog writer options.
    ///
    /// # Errors
    ///
    /// Same as [`Store::open`].
    pub fn open_with(
        data_dir: DataDir,
        catalog_options: CatalogOptions,
    ) -> Result<Self, StoreError> {
        let catalog_path = data_dir.catalog_path();
        let (catalog, catalog_health) =
            match CatalogDb::open(&catalog_path, catalog_options.clone()) {
                Ok(catalog) => (Some(catalog), CatalogHealth::Ok),
                Err(StoreError::CatalogDamaged { path }) => (None, CatalogHealth::Damaged { path }),
                Err(error) => return Err(error),
            };
        let journal = JournalDb::open(data_dir.journal_path(), data_dir.backups_path())?;
        Self::from_parts(data_dir, catalog, catalog_health, journal, catalog_options)
    }

    /// Open `journal.db` without opening `catalog.db`.
    ///
    /// Plan commit, resume and crash-test relocate use the journal only.
    /// [`Store::catalog`] stays unavailable until a later [`Store::open`]
    /// or [`Store::rebuild_catalog`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the journal cannot be opened at all.
    pub fn open_journal(data_dir: DataDir) -> Result<Self, StoreError> {
        let journal = JournalDb::open(data_dir.journal_path(), data_dir.backups_path())?;
        Self::from_parts(
            data_dir,
            None,
            CatalogHealth::NotOpened,
            journal,
            CatalogOptions::default(),
        )
    }

    fn from_parts(
        data_dir: DataDir,
        catalog: Option<CatalogDb>,
        catalog_health: CatalogHealth,
        journal: JournalDb,
        catalog_options: CatalogOptions,
    ) -> Result<Self, StoreError> {
        let disk_comparison = if journal.open_status().needs_disk_comparison {
            Some(compare_journal_with_disk(&journal)?)
        } else {
            None
        };
        Ok(Self {
            data_dir,
            catalog,
            catalog_health,
            journal,
            catalog_options,
            disk_comparison,
        })
    }

    /// Data folder.
    #[must_use]
    pub fn data_dir(&self) -> &DataDir {
        &self.data_dir
    }

    /// Catalog health.
    #[must_use]
    pub fn catalog_health(&self) -> &CatalogHealth {
        &self.catalog_health
    }

    /// Journal health.
    #[must_use]
    pub fn journal_health(&self) -> JournalOpen {
        self.journal.open_status()
    }

    /// Catalog, when it opened cleanly.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::CatalogDamaged`] when the catalog must be rebuilt
    /// or was not opened.
    pub fn catalog(&self) -> Result<&CatalogDb, StoreError> {
        self.catalog
            .as_ref()
            .ok_or_else(|| StoreError::CatalogDamaged {
                path: self.data_dir.catalog_path(),
            })
    }

    /// Journal.
    #[must_use]
    pub fn journal(&self) -> &JournalDb {
        &self.journal
    }

    /// Disk comparison after a journal restore, when one was needed.
    ///
    /// This records what the platform layer can see. Recovery decisions still
    /// belong to the plan engine.
    #[must_use]
    pub fn disk_comparison(&self) -> Option<&DiskComparison> {
        self.disk_comparison.as_ref()
    }

    /// Delete a damaged catalog and create an empty one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the new catalog cannot be created.
    pub fn rebuild_catalog(&mut self) -> Result<(), StoreError> {
        self.catalog.take();
        let path = self.data_dir.catalog_path();
        for candidate in [path.clone(), wal_path(&path), shm_path(&path)] {
            if candidate.exists() {
                fs::remove_file(&candidate).map_err(|source| StoreError::Io {
                    path: candidate,
                    source,
                })?;
            }
        }
        let catalog = CatalogDb::open(&path, self.catalog_options.clone())?;
        self.catalog = Some(catalog);
        self.catalog_health = CatalogHealth::Ok;
        Ok(())
    }
}

fn compare_journal_with_disk(journal: &JournalDb) -> Result<DiskComparison, StoreError> {
    let reader = journal.reader()?;
    let rows = reader.all_file_changes()?;
    let fs = RealFs::new();
    let mut changes = Vec::new();
    for row in rows {
        changes.push(compare_row(&fs, &row)?);
    }
    Ok(DiskComparison { changes })
}

fn compare_row(
    fs: &dyn FileSystem,
    row: &FileChangeRow,
) -> Result<dataman_platform::ChangeObservation, StoreError> {
    let old = recorded_path(row.old_path.as_deref())?;
    let new = recorded_path(row.new_path.as_deref())?;
    compare_recorded_change(fs, row.id, old.as_ref(), new.as_ref()).map_err(|error| {
        StoreError::Database {
            path: PathBuf::from("disk-comparison"),
            message: error.to_string(),
        }
    })
}

fn recorded_path(bytes: Option<&[u8]>) -> Result<Option<RecordedPath>, StoreError> {
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let stored =
        StoredPath::from_stored_bytes(bytes.to_vec()).map_err(|error| StoreError::Invalid {
            path: PathBuf::from("journal"),
            location: "file_change.path".to_string(),
            message: error.to_string(),
        })?;
    let path = stored.to_path_buf().map_err(|error| StoreError::Invalid {
        path: PathBuf::from("journal"),
        location: "file_change.path".to_string(),
        message: error.to_string(),
    })?;
    Ok(Some(RecordedPath {
        path,
        file_id: None,
        size: None,
        mtime_ns: None,
    }))
}
