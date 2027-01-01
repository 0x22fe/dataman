//! Catalog reads used by stats, find and exact dedupe.

use dataman_model::StoredPath;
use rusqlite::params;

use crate::catalog::CatalogReader;
use crate::error::StoreError;
use crate::sqlite::db_error;

/// One present catalog name, with the fields stats and find need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogFile {
    /// Entry id.
    pub id: i64,
    /// Parent directory id.
    pub directory_id: i64,
    /// Full path.
    pub path: StoredPath,
    /// Device stable key, if known.
    pub device_key: String,
    /// Device label, if any.
    pub device_label: Option<String>,
    /// Device class code.
    pub device_class: i64,
    /// Kind code.
    pub kind: i64,
    /// Size in bytes.
    pub size: i64,
    /// Bytes really used on disk, when known.
    pub allocated: Option<i64>,
    /// File identity bytes.
    pub file_id: Option<Vec<u8>>,
    /// Number of names for this file.
    pub link_count: Option<i64>,
    /// MIME name, if known.
    pub mime: Option<String>,
    /// File class code.
    pub class: i64,
    /// Origin code.
    pub origin: i64,
    /// Sensitivity code.
    pub sensitivity: i64,
    /// Analysis state code.
    pub analysis_state: i64,
    /// Content row, if analyzed.
    pub content_id: Option<i64>,
    /// Compression sample, per 1000.
    pub sample_permille: Option<i64>,
    /// Entropy times 1000.
    pub entropy_milli: Option<i64>,
    /// Flag bits: hidden, read-only, online-only.
    pub flags: i64,
    /// Modified time in nanoseconds, when known.
    pub mtime_ns: Option<i64>,
    /// SHA-256 of the contents, when analyzed.
    pub sha256: Option<Vec<u8>>,
    /// Media tags JSON, such as the date taken.
    pub media_json: Option<String>,
}

/// One catalog folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogFolder {
    /// Directory id.
    pub id: i64,
    /// Parent directory, empty for a root.
    pub parent_id: Option<i64>,
    /// Full path.
    pub path: StoredPath,
}

/// One catalog issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogIssue {
    /// Scan that found the issue.
    pub scan_id: i64,
    /// Path that failed.
    pub path: StoredPath,
    /// Issue code.
    pub code: i64,
    /// Message.
    pub message: String,
}

/// One confirmed near-duplicate pair already stored in the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimilarPairRow {
    /// First content id.
    pub content_a: i64,
    /// Second content id.
    pub content_b: i64,
    /// Size of the first content, in bytes.
    pub size_a: i64,
    /// Size of the second content, in bytes.
    pub size_b: i64,
}

impl CatalogReader {
    /// Present names, with MIME, device and compression fields.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn present_files(&self) -> Result<Vec<CatalogFile>, StoreError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT entry.id, entry.directory_id, entry.name, entry.kind, entry.size,
                        entry.allocated, entry.file_id, entry.link_count, entry.class, entry.origin,
                        entry.sensitivity, entry.analysis_state, entry.content_id,
                        mime.name, content.sample_permille, content.entropy_milli,
                        entry.flags, entry.mtime_ns, content.sha256, content.media_json
                 FROM entry
                 LEFT JOIN mime ON mime.id = entry.mime_id
                 LEFT JOIN content ON content.id = entry.content_id
                 WHERE entry.presence = 0
                 ORDER BY entry.id",
            )
            .map_err(|error| db_error(&self.path, error))?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, Option<Vec<u8>>>(6)?,
                    row.get::<_, Option<i64>>(7)?,
                    row.get::<_, i64>(8)?,
                    row.get::<_, i64>(9)?,
                    row.get::<_, i64>(10)?,
                    row.get::<_, i64>(11)?,
                    row.get::<_, Option<i64>>(12)?,
                    row.get::<_, Option<String>>(13)?,
                    row.get::<_, Option<i64>>(14)?,
                    row.get::<_, Option<i64>>(15)?,
                    row.get::<_, i64>(16)?,
                    row.get::<_, Option<i64>>(17)?,
                    row.get::<_, Option<Vec<u8>>>(18)?,
                    row.get::<_, Option<String>>(19)?,
                ))
            })
            .map_err(|error| db_error(&self.path, error))?;
        let mut files = Vec::new();
        for row in rows {
            let (
                id,
                directory_id,
                name,
                kind,
                size,
                allocated,
                file_id,
                link_count,
                class,
                origin,
                sensitivity,
                analysis_state,
                content_id,
                mime,
                sample_permille,
                entropy_milli,
                flags,
                mtime_ns,
                sha256,
                media_json,
            ) = row.map_err(|error| db_error(&self.path, error))?;
            let (path, device_key) = self.path_of_entry(directory_id, &name)?;
            let (device_label, device_class) = self.device_for_directory(directory_id)?;
            files.push(CatalogFile {
                id,
                directory_id,
                path,
                device_key,
                device_label,
                device_class,
                kind,
                size,
                allocated,
                file_id,
                link_count,
                mime,
                class,
                origin,
                sensitivity,
                analysis_state,
                content_id,
                sample_permille,
                entropy_milli,
                flags,
                mtime_ns,
                sha256,
                media_json,
            });
        }
        Ok(files)
    }

    /// Every catalog folder, with its full path.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn folders(&self) -> Result<Vec<CatalogFolder>, StoreError> {
        let mut statement = self
            .connection
            .prepare("SELECT id, parent_id, name FROM directory ORDER BY id")
            .map_err(|error| db_error(&self.path, error))?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                ))
            })
            .map_err(|error| db_error(&self.path, error))?;
        let mut folders = Vec::new();
        for row in rows {
            let (id, parent_id, name) = row.map_err(|error| db_error(&self.path, error))?;
            let path = if let Some(parent) = parent_id {
                self.path_of_entry(parent, &name)?.0
            } else {
                StoredPath::from_stored_bytes(name).map_err(|error| StoreError::Invalid {
                    path: self.path.clone(),
                    location: "directory.name".to_string(),
                    message: error.to_string(),
                })?
            };
            folders.push(CatalogFolder {
                id,
                parent_id,
                path,
            });
        }
        Ok(folders)
    }

    /// Issues from the latest scan, or from every scan when none has finished.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn latest_issues(&self) -> Result<Vec<CatalogIssue>, StoreError> {
        let scan_id: Option<i64> = self
            .connection
            .query_row("SELECT MAX(id) FROM scan", [], |row| row.get(0))
            .map_err(|error| db_error(&self.path, error))?;
        let Some(scan_id) = scan_id else {
            return Ok(Vec::new());
        };
        let mut statement = self
            .connection
            .prepare(
                "SELECT scan_id, path, code, message FROM issue WHERE scan_id = ?1 ORDER BY id",
            )
            .map_err(|error| db_error(&self.path, error))?;
        let rows = statement
            .query_map(params![scan_id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(|error| db_error(&self.path, error))?;
        let mut issues = Vec::new();
        for row in rows {
            let (scan_id, path, code, message) =
                row.map_err(|error| db_error(&self.path, error))?;
            let path =
                StoredPath::from_stored_bytes(path).map_err(|error| StoreError::Invalid {
                    path: self.path.clone(),
                    location: "issue.path".to_string(),
                    message: error.to_string(),
                })?;
            issues.push(CatalogIssue {
                scan_id,
                path,
                code,
                message,
            });
        }
        Ok(issues)
    }

    /// Near-duplicate pairs already stored in the catalog.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn similar_pairs(&self) -> Result<Vec<SimilarPairRow>, StoreError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT similar_pair.content_a, similar_pair.content_b, a.size, b.size
                 FROM similar_pair
                 JOIN content a ON a.id = similar_pair.content_a
                 JOIN content b ON b.id = similar_pair.content_b",
            )
            .map_err(|error| db_error(&self.path, error))?;
        let rows = statement
            .query_map([], |row| {
                Ok(SimilarPairRow {
                    content_a: row.get(0)?,
                    content_b: row.get(1)?,
                    size_a: row.get(2)?,
                    size_b: row.get(3)?,
                })
            })
            .map_err(|error| db_error(&self.path, error))?;
        let mut pairs = Vec::new();
        for row in rows {
            pairs.push(row.map_err(|error| db_error(&self.path, error))?);
        }
        Ok(pairs)
    }

    /// Latest scan id, if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn latest_scan_id(&self) -> Result<Option<i64>, StoreError> {
        let value: Option<i64> = self
            .connection
            .query_row("SELECT MAX(id) FROM scan", [], |row| row.get(0))
            .map_err(|error| db_error(&self.path, error))?;
        Ok(value)
    }

    fn device_for_directory(&self, directory_id: i64) -> Result<(Option<String>, i64), StoreError> {
        let mut current = directory_id;
        loop {
            let row: (Option<i64>, Option<i64>) = self
                .connection
                .query_row(
                    "SELECT parent_id, device_id FROM directory WHERE id = ?1",
                    params![current],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .map_err(|error| db_error(&self.path, error))?;
            if let Some(device_id) = row.1 {
                return self
                    .connection
                    .query_row(
                        "SELECT label, class FROM device WHERE id = ?1",
                        params![device_id],
                        |result| Ok((result.get(0)?, result.get(1)?)),
                    )
                    .map_err(|error| db_error(&self.path, error));
            }
            match row.0 {
                Some(parent) => current = parent,
                None => return Ok((None, 0)),
            }
        }
    }
}
