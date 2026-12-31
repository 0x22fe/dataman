//! Open both databases that live in the data folder.

use std::fs;
use std::path::PathBuf;

use crate::catalog::{CatalogDb, CatalogOptions};
use crate::data_dir::DataDir;
use crate::error::StoreError;
use crate::journal::{JournalDb, JournalOpen};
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
}

/// Opened catalog and journal.
pub struct Store {
    data_dir: DataDir,
    catalog: Option<CatalogDb>,
    catalog_health: CatalogHealth,
    journal: JournalDb,
    catalog_options: CatalogOptions,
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
        Ok(Self {
            data_dir,
            catalog,
            catalog_health,
            journal,
            catalog_options,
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
    /// Returns [`StoreError::CatalogDamaged`] when the catalog must be rebuilt.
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
