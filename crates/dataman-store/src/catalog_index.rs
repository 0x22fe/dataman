//! Catalog rows written by a scan: directories, entries, content and resume queries.

use dataman_model::{
    AnalysisState, EntryKind, FileClass, Origin, Presence, RawHashStatus, ScanState, Sensitivity,
    StoredPath, TypeHashStatus,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::catalog::CatalogReader;
use crate::error::StoreError;
use crate::keys::sha256_key;
use crate::sqlite::db_error;

/// One scan row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanRow {
    /// Scan id.
    pub id: i64,
    /// Scan state.
    pub state: ScanState,
    /// Config snapshot used for this scan.
    pub config_json: String,
    /// Files seen.
    pub files_seen: i64,
    /// Bytes seen.
    pub bytes_seen: i64,
    /// Bytes hashed.
    pub bytes_hashed: i64,
    /// Start time in milliseconds.
    pub started_ms: i64,
    /// Finish time in milliseconds, if the scan ended.
    pub finished_ms: Option<i64>,
}

/// One scan root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanRootRow {
    /// Scan that owns the root.
    pub scan_id: i64,
    /// Device that holds the root.
    pub device_id: i64,
    /// Root path.
    pub path: StoredPath,
}

/// One directory row to insert or update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryRow {
    /// Device that holds the folder. Empty for an archive folder.
    pub device_id: Option<i64>,
    /// Parent directory, empty for a scan root.
    pub parent_id: Option<i64>,
    /// Full path for a root, otherwise one name.
    pub name: StoredPath,
    /// Folder identity bytes, if known.
    pub file_id: Option<Vec<u8>>,
    /// Modified time in nanoseconds.
    pub mtime_ns: Option<i64>,
    /// Origin of the folder.
    pub origin: Origin,
}

/// One file-name row to insert or update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryRow {
    /// Parent directory.
    pub directory_id: i64,
    /// File name.
    pub name: StoredPath,
    /// Kind of this name.
    pub kind: EntryKind,
    /// Size in bytes.
    pub size: i64,
    /// Bytes really used on disk, when known.
    pub allocated: Option<i64>,
    /// Modified time in nanoseconds.
    pub mtime_ns: Option<i64>,
    /// Status-change time in nanoseconds.
    pub ctime_ns: Option<i64>,
    /// File identity bytes.
    pub file_id: Option<Vec<u8>>,
    /// Number of names for this file.
    pub link_count: Option<i64>,
    /// Unix mode bits.
    pub mode: Option<i64>,
    /// Flag bits: hidden, read-only, online-only, and the rest.
    pub flags: i64,
    /// Existing content row, when the file was unchanged.
    pub content_id: Option<i64>,
    /// MIME row, when known.
    pub mime_id: Option<i64>,
    /// File class.
    pub class: FileClass,
    /// Origin.
    pub origin: Origin,
    /// Sensitivity.
    pub sensitivity: Sensitivity,
    /// Analysis state.
    pub analysis_state: AnalysisState,
    /// Presence.
    pub presence: Presence,
    /// Scan that last saw this name.
    pub seen_scan_id: i64,
    /// Extra JSON, such as a symlink target.
    pub extra_json: Option<String>,
}

/// One stored entry, used to skip unchanged files and to resume analysis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredEntry {
    /// Row id.
    pub id: i64,
    /// Parent directory.
    pub directory_id: i64,
    /// File name bytes.
    pub name: Vec<u8>,
    /// Kind code.
    pub kind: i64,
    /// Size.
    pub size: i64,
    /// Modified time.
    pub mtime_ns: Option<i64>,
    /// Status-change time.
    pub ctime_ns: Option<i64>,
    /// File identity.
    pub file_id: Option<Vec<u8>>,
    /// Content row, if analyzed.
    pub content_id: Option<i64>,
    /// Analysis state code.
    pub analysis_state: i64,
    /// Flags.
    pub flags: i64,
}

/// Content analysis to store. Identical hashes share one row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentInsert {
    /// SHA-256 digest.
    pub sha256: [u8; 32],
    /// Size in bytes.
    pub size: i64,
    /// First 16 bytes.
    pub header: Vec<u8>,
    /// Entropy times 1000.
    pub entropy_milli: i64,
    /// Compression sample, per 1000.
    pub sample_permille: Option<i64>,
    /// Sniffed MIME name.
    pub mime: Option<String>,
    /// TLSH bytes.
    pub raw_hash: Option<Vec<u8>>,
    /// Raw hash status.
    pub raw_hash_status: RawHashStatus,
    /// Type-hash status.
    pub type_hash_status: TypeHashStatus,
    /// Analysis algorithm version.
    pub analysis_version: i64,
}

/// File waiting for content analysis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingEntry {
    /// Entry id.
    pub id: i64,
    /// Full path of this name.
    pub path: StoredPath,
    /// Device stable key.
    pub device_key: String,
    /// File identity, if known.
    pub file_id: Option<Vec<u8>>,
    /// Size in bytes.
    pub size: i64,
}

/// Comparable catalog contents after a finished scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogSnapshot {
    /// Present file names, sorted.
    pub files: Vec<SnapshotFile>,
}

/// One present file in a [`CatalogSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SnapshotFile {
    /// Path relative to its scan, as stored display bytes joined with `/`.
    pub path: String,
    /// Kind code.
    pub kind: i64,
    /// Size.
    pub size: i64,
    /// SHA-256 hex, when analyzed.
    pub sha256: Option<String>,
    /// Analysis state code.
    pub analysis_state: i64,
    /// Flags.
    pub flags: i64,
    /// File identity hex.
    pub file_id: Option<String>,
}

/// Scan counters to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanUpdate {
    /// Scan id.
    pub id: i64,
    /// New state.
    pub state: ScanState,
    /// Files seen.
    pub files_seen: i64,
    /// Bytes seen.
    pub bytes_seen: i64,
    /// Bytes hashed.
    pub bytes_hashed: i64,
    /// True when the scan has finished or stopped.
    pub finished: bool,
}

/// Attach analysis to one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryAnalysis {
    /// Entry id.
    pub entry_id: i64,
    /// Content row, if analysis produced one.
    pub content_id: Option<i64>,
    /// MIME row, if known.
    pub mime_id: Option<i64>,
    /// Analysis state.
    pub analysis_state: AnalysisState,
    /// Sensitivity after looking at the header.
    pub sensitivity: Sensitivity,
    /// File class.
    pub class: FileClass,
}

pub(crate) fn insert_scan_root(
    connection: &Connection,
    path: &std::path::Path,
    row: &ScanRootRow,
) -> Result<i64, StoreError> {
    connection
        .execute(
            "INSERT OR IGNORE INTO scan_root (scan_id, device_id, path) VALUES (?1, ?2, ?3)",
            params![row.scan_id, row.device_id, row.path.as_bytes()],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(row.scan_id)
}

pub(crate) fn update_scan(
    connection: &Connection,
    path: &std::path::Path,
    row: &ScanUpdate,
) -> Result<i64, StoreError> {
    let finished = if row.finished {
        Some(crate::sqlite::now_ms())
    } else {
        None
    };
    connection
        .execute(
            "UPDATE scan SET state = ?1, files_seen = ?2, bytes_seen = ?3, bytes_hashed = ?4,
                    finished_ms = CASE WHEN ?5 THEN ?6 ELSE finished_ms END
             WHERE id = ?7",
            params![
                row.state.code(),
                row.files_seen,
                row.bytes_seen,
                row.bytes_hashed,
                row.finished,
                finished,
                row.id,
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(row.id)
}

pub(crate) fn upsert_directory(
    connection: &Connection,
    path: &std::path::Path,
    row: &DirectoryRow,
) -> Result<i64, StoreError> {
    if let Some(id) = find_directory_id(connection, path, row)? {
        connection
            .execute(
                "UPDATE directory SET file_id = ?1, mtime_ns = ?2, origin = ?3 WHERE id = ?4",
                params![row.file_id, row.mtime_ns, row.origin.code(), id],
            )
            .map_err(|error| db_error(path, error))?;
        return Ok(id);
    }
    connection
        .execute(
            "INSERT INTO directory (device_id, parent_id, name, file_id, mtime_ns, origin)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                row.device_id,
                row.parent_id,
                row.name.as_bytes(),
                row.file_id,
                row.mtime_ns,
                row.origin.code(),
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(connection.last_insert_rowid())
}

fn find_directory_id(
    connection: &Connection,
    path: &std::path::Path,
    row: &DirectoryRow,
) -> Result<Option<i64>, StoreError> {
    if let Some(parent) = row.parent_id {
        connection
            .query_row(
                "SELECT id FROM directory WHERE parent_id = ?1 AND name = ?2",
                params![parent, row.name.as_bytes()],
                |result| result.get(0),
            )
            .optional()
            .map_err(|error| db_error(path, error))
    } else {
        connection
            .query_row(
                "SELECT id FROM directory WHERE parent_id IS NULL AND device_id = ?1 AND name = ?2",
                params![row.device_id, row.name.as_bytes()],
                |result| result.get(0),
            )
            .optional()
            .map_err(|error| db_error(path, error))
    }
}

pub(crate) fn mark_directory_listed(
    connection: &Connection,
    path: &std::path::Path,
    directory_id: i64,
    scan_id: i64,
) -> Result<i64, StoreError> {
    connection
        .execute(
            "UPDATE directory SET listed_scan_id = ?1 WHERE id = ?2",
            params![scan_id, directory_id],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(directory_id)
}

pub(crate) fn upsert_entry(
    connection: &Connection,
    path: &std::path::Path,
    row: &EntryRow,
) -> Result<i64, StoreError> {
    connection
        .execute(
            "INSERT INTO entry (
                directory_id, name, kind, size, allocated, mtime_ns, ctime_ns, file_id, link_count, mode,
                flags, content_id, mime_id, class, origin, sensitivity, analysis_state, presence,
                seen_scan_id, extra_json
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
             ON CONFLICT(directory_id, name) DO UPDATE SET
                kind = excluded.kind,
                size = excluded.size,
                allocated = excluded.allocated,
                mtime_ns = excluded.mtime_ns,
                ctime_ns = excluded.ctime_ns,
                file_id = excluded.file_id,
                link_count = excluded.link_count,
                mode = excluded.mode,
                flags = excluded.flags,
                content_id = excluded.content_id,
                mime_id = excluded.mime_id,
                class = excluded.class,
                origin = excluded.origin,
                sensitivity = excluded.sensitivity,
                analysis_state = excluded.analysis_state,
                presence = excluded.presence,
                seen_scan_id = excluded.seen_scan_id,
                extra_json = excluded.extra_json",
            params![
                row.directory_id,
                row.name.as_bytes(),
                row.kind.code(),
                row.size,
                row.allocated,
                row.mtime_ns,
                row.ctime_ns,
                row.file_id,
                row.link_count,
                row.mode,
                row.flags,
                row.content_id,
                row.mime_id,
                row.class.code(),
                row.origin.code(),
                row.sensitivity.code(),
                row.analysis_state.code(),
                row.presence.code(),
                row.seen_scan_id,
                row.extra_json,
            ],
        )
        .map_err(|error| db_error(path, error))?;
    connection
        .query_row(
            "SELECT id FROM entry WHERE directory_id = ?1 AND name = ?2",
            params![row.directory_id, row.name.as_bytes()],
            |result| result.get(0),
        )
        .map_err(|error| db_error(path, error))
}

pub(crate) fn upsert_mime(
    connection: &Connection,
    path: &std::path::Path,
    name: &str,
) -> Result<i64, StoreError> {
    connection
        .execute(
            "INSERT OR IGNORE INTO mime (name) VALUES (?1)",
            params![name],
        )
        .map_err(|error| db_error(path, error))?;
    connection
        .query_row(
            "SELECT id FROM mime WHERE name = ?1",
            params![name],
            |row| row.get(0),
        )
        .map_err(|error| db_error(path, error))
}

pub(crate) fn insert_content(
    connection: &Connection,
    path: &std::path::Path,
    row: &ContentInsert,
) -> Result<i64, StoreError> {
    let mime_id = match &row.mime {
        Some(name) => Some(upsert_mime(connection, path, name)?),
        None => None,
    };
    let key = sha256_key(&row.sha256);
    let inserted = connection.execute(
        "INSERT INTO content (
            sha256, sha256_key, size, header, entropy_milli, sample_permille, sniffed_mime_id,
            raw_hash, raw_hash_status, type_hash_status, analysis_version
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            row.sha256.as_slice(),
            key,
            row.size,
            row.header,
            row.entropy_milli,
            row.sample_permille,
            mime_id,
            row.raw_hash,
            row.raw_hash_status.code(),
            row.type_hash_status.code(),
            row.analysis_version,
        ],
    );
    match inserted {
        Ok(_) => Ok(connection.last_insert_rowid()),
        Err(_) => connection
            .query_row(
                "SELECT id FROM content WHERE sha256_key = ?1 AND sha256 = ?2",
                params![key, row.sha256.as_slice()],
                |result| result.get(0),
            )
            .map_err(|error| db_error(path, error)),
    }
}

pub(crate) fn apply_entry_analysis(
    connection: &Connection,
    path: &std::path::Path,
    row: &EntryAnalysis,
) -> Result<i64, StoreError> {
    connection
        .execute(
            "UPDATE entry SET content_id = ?1, mime_id = ?2, analysis_state = ?3,
                    sensitivity = ?4, class = ?5
             WHERE id = ?6",
            params![
                row.content_id,
                row.mime_id,
                row.analysis_state.code(),
                row.sensitivity.code(),
                row.class.code(),
                row.entry_id,
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(row.entry_id)
}

pub(crate) fn mark_unseen_in_directory(
    connection: &Connection,
    path: &std::path::Path,
    directory_id: i64,
    scan_id: i64,
) -> Result<i64, StoreError> {
    connection
        .execute(
            "UPDATE entry SET presence = ?1
             WHERE directory_id = ?2 AND seen_scan_id <> ?3 AND presence = ?4",
            params![
                Presence::Missing.code(),
                directory_id,
                scan_id,
                Presence::Present.code()
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(directory_id)
}

impl CatalogReader {
    /// Load one scan.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn scan(&self, id: i64) -> Result<Option<ScanRow>, StoreError> {
        self.connection
            .query_row(
                "SELECT id, state, config_json, files_seen, bytes_seen, bytes_hashed,
                        started_ms, finished_ms
                 FROM scan WHERE id = ?1",
                params![id],
                scan_from_row,
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
    }

    /// Latest scan that did not finish, if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn unfinished_scan(&self) -> Result<Option<ScanRow>, StoreError> {
        self.connection
            .query_row(
                "SELECT id, state, config_json, files_seen, bytes_seen, bytes_hashed,
                        started_ms, finished_ms
                 FROM scan WHERE state IN (0, 1, 3) ORDER BY id DESC LIMIT 1",
                [],
                scan_from_row,
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
    }

    /// Latest scan that finished, if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn latest_complete_scan(&self) -> Result<Option<ScanRow>, StoreError> {
        self.connection
            .query_row(
                "SELECT id, state, config_json, files_seen, bytes_seen, bytes_hashed,
                        started_ms, finished_ms
                 FROM scan WHERE state = 2 ORDER BY id DESC LIMIT 1",
                [],
                scan_from_row,
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
    }

    /// Roots of `scan_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn scan_roots(&self, scan_id: i64) -> Result<Vec<ScanRootRow>, StoreError> {
        let mut statement = self
            .connection
            .prepare("SELECT scan_id, device_id, path FROM scan_root WHERE scan_id = ?1")
            .map_err(|error| db_error(&self.path, error))?;
        let rows = statement
            .query_map(params![scan_id], |row| {
                let bytes: Vec<u8> = row.get(2)?;
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, bytes))
            })
            .map_err(|error| db_error(&self.path, error))?;
        let mut roots = Vec::new();
        for row in rows {
            let (scan_id, device_id, bytes) = row.map_err(|error| db_error(&self.path, error))?;
            let path =
                StoredPath::from_stored_bytes(bytes).map_err(|error| StoreError::Invalid {
                    path: self.path.clone(),
                    location: "scan_root.path".to_string(),
                    message: error.to_string(),
                })?;
            roots.push(ScanRootRow {
                scan_id,
                device_id,
                path,
            });
        }
        Ok(roots)
    }

    /// Directory id for a root path on `device_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn root_directory_id(
        &self,
        device_id: i64,
        name: &StoredPath,
    ) -> Result<Option<i64>, StoreError> {
        self.connection
            .query_row(
                "SELECT id FROM directory WHERE parent_id IS NULL AND device_id = ?1 AND name = ?2",
                params![device_id, name.as_bytes()],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
    }

    /// Child directory id.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn child_directory_id(
        &self,
        parent_id: i64,
        name: &StoredPath,
    ) -> Result<Option<i64>, StoreError> {
        self.connection
            .query_row(
                "SELECT id FROM directory WHERE parent_id = ?1 AND name = ?2",
                params![parent_id, name.as_bytes()],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
    }

    /// `listed_scan_id` of a directory.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn directory_listed_scan(&self, id: i64) -> Result<Option<i64>, StoreError> {
        self.connection
            .query_row(
                "SELECT listed_scan_id FROM directory WHERE id = ?1",
                params![id],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
            .map(|value| value.flatten())
    }

    /// Existing entry in `directory_id` named `name`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn entry_by_name(
        &self,
        directory_id: i64,
        name: &StoredPath,
    ) -> Result<Option<StoredEntry>, StoreError> {
        self.connection
            .query_row(
                "SELECT id, directory_id, name, kind, size, mtime_ns, ctime_ns, file_id,
                        content_id, analysis_state, flags
                 FROM entry WHERE directory_id = ?1 AND name = ?2",
                params![directory_id, name.as_bytes()],
                stored_entry_from_row,
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
    }

    /// MIME id for `name`, if present.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn mime_id(&self, name: &str) -> Result<Option<i64>, StoreError> {
        self.connection
            .query_row(
                "SELECT id FROM mime WHERE name = ?1",
                params![name],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
    }

    /// Content id for `sha256`, if present.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn content_id_by_sha256(&self, sha256: &[u8; 32]) -> Result<Option<i64>, StoreError> {
        self.connection
            .query_row(
                "SELECT id FROM content WHERE sha256_key = ?1 AND sha256 = ?2",
                params![sha256_key(sha256), sha256.as_slice()],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
    }

    /// Entries still waiting for analysis in `scan_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn pending_entries(&self, scan_id: i64) -> Result<Vec<PendingEntry>, StoreError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT entry.id, entry.file_id, entry.size, entry.name, directory.id
                 FROM entry
                 JOIN directory ON directory.id = entry.directory_id
                 WHERE entry.seen_scan_id = ?1 AND entry.analysis_state = 0 AND entry.kind = 0
                   AND entry.presence = 0",
            )
            .map_err(|error| db_error(&self.path, error))?;
        let rows = statement
            .query_map(params![scan_id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<Vec<u8>>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })
            .map_err(|error| db_error(&self.path, error))?;
        let mut pending = Vec::new();
        for row in rows {
            let (id, file_id, size, name, directory_id) =
                row.map_err(|error| db_error(&self.path, error))?;
            let (path, device_key) = self.entry_path(directory_id, &name)?;
            pending.push(PendingEntry {
                id,
                path,
                device_key,
                file_id,
                size,
            });
        }
        Ok(pending)
    }

    /// Snapshot of present files, for comparing two scans.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn snapshot(&self) -> Result<CatalogSnapshot, StoreError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT entry.directory_id, entry.name, entry.kind, entry.size, entry.analysis_state,
                        entry.flags, entry.file_id, content.sha256
                 FROM entry
                 LEFT JOIN content ON content.id = entry.content_id
                 WHERE entry.presence = 0
                 ORDER BY entry.id",
            )
            .map_err(|error| db_error(&self.path, error))?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, Option<Vec<u8>>>(6)?,
                    row.get::<_, Option<Vec<u8>>>(7)?,
                ))
            })
            .map_err(|error| db_error(&self.path, error))?;
        let mut files = Vec::new();
        for row in rows {
            let (directory_id, name, kind, size, analysis_state, flags, file_id, sha256) =
                row.map_err(|error| db_error(&self.path, error))?;
            let (path, _) = self.entry_path(directory_id, &name)?;
            files.push(SnapshotFile {
                path: path.to_display_string(),
                kind,
                size,
                sha256: sha256.map(hex_bytes),
                analysis_state,
                flags,
                file_id: file_id.map(|bytes| hex_bytes(&bytes)),
            });
        }
        files.sort();
        Ok(CatalogSnapshot { files })
    }

    /// Count present entries.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn present_entry_count(&self) -> Result<i64, StoreError> {
        self.connection
            .query_row("SELECT COUNT(*) FROM entry WHERE presence = 0", [], |row| {
                row.get(0)
            })
            .map_err(|error| db_error(&self.path, error))
    }

    /// Count content rows.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn content_count(&self) -> Result<i64, StoreError> {
        self.connection
            .query_row("SELECT COUNT(*) FROM content", [], |row| row.get(0))
            .map_err(|error| db_error(&self.path, error))
    }

    /// Full path of a name in `directory_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn path_of_entry(
        &self,
        directory_id: i64,
        name: &[u8],
    ) -> Result<(StoredPath, String), StoreError> {
        self.entry_path(directory_id, name)
    }

    fn entry_path(
        &self,
        directory_id: i64,
        name: &[u8],
    ) -> Result<(StoredPath, String), StoreError> {
        let mut parts = vec![name.to_vec()];
        let mut current = directory_id;
        let mut device_key = String::new();
        loop {
            let row: (Option<i64>, Vec<u8>, Option<i64>) = self
                .connection
                .query_row(
                    "SELECT parent_id, name, device_id FROM directory WHERE id = ?1",
                    params![current],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .map_err(|error| db_error(&self.path, error))?;
            if row.0.is_none() {
                parts.push(row.1);
                if let Some(device_id) = row.2 {
                    device_key = self
                        .connection
                        .query_row(
                            "SELECT stable_key FROM device WHERE id = ?1",
                            params![device_id],
                            |result| result.get(0),
                        )
                        .unwrap_or_default();
                }
                break;
            }
            parts.push(row.1);
            current = row.0.unwrap_or(current);
        }
        parts.reverse();
        let mut bytes = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            if index > 0 && !bytes.ends_with(std::path::MAIN_SEPARATOR_STR.as_bytes()) {
                bytes.push(std::path::MAIN_SEPARATOR as u8);
            }
            bytes.extend_from_slice(part);
        }
        let path = StoredPath::from_stored_bytes(bytes).map_err(|error| StoreError::Invalid {
            path: self.path.clone(),
            location: "entry.path".to_string(),
            message: error.to_string(),
        })?;
        Ok((path, device_key))
    }
}

fn scan_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ScanRow> {
    let state = ScanState::from_code(row.get(1)?).unwrap_or(ScanState::Failed);
    Ok(ScanRow {
        id: row.get(0)?,
        state,
        config_json: row.get(2)?,
        files_seen: row.get(3)?,
        bytes_seen: row.get(4)?,
        bytes_hashed: row.get(5)?,
        started_ms: row.get(6)?,
        finished_ms: row.get(7)?,
    })
}

fn stored_entry_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredEntry> {
    Ok(StoredEntry {
        id: row.get(0)?,
        directory_id: row.get(1)?,
        name: row.get(2)?,
        kind: row.get(3)?,
        size: row.get(4)?,
        mtime_ns: row.get(5)?,
        ctime_ns: row.get(6)?,
        file_id: row.get(7)?,
        content_id: row.get(8)?,
        analysis_state: row.get(9)?,
        flags: row.get(10)?,
    })
}

fn hex_bytes(bytes: impl AsRef<[u8]>) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let bytes = bytes.as_ref();
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}
