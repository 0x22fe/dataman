//! `catalog.db`: rebuildable index, one writer, batched inserts.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use dataman_model::{DeviceClass, IssueCode, ScanState, StoredPath};
use rusqlite::{Connection, OptionalExtension, params};

use crate::catalog_index::{
    ContentInsert, DirectoryRow, EntryAnalysis, EntryRow, ScanRootRow, ScanUpdate,
    apply_entry_analysis, insert_content, insert_scan_root, mark_directory_listed,
    mark_unseen_in_directory, update_scan, upsert_directory, upsert_entry, upsert_mime,
};
use crate::catalog_similarity::{
    SimilarPairInsert, SimilarityInsert, TypeHashUpdate, clear_similar_pairs, update_type_hash,
    upsert_similar_pair, upsert_similarity,
};
use crate::error::StoreError;
use crate::sqlite::{
    CATALOG_SCHEMA_VERSION, DatabaseKind, database_file_exists, db_error, ensure_fresh_schema,
    now_ms, open_connection, open_reader, quick_check_ok, sqlite_version, sqlite_version_ok,
    user_version,
};

/// Catalog schema SQL.
pub const CATALOG_SCHEMA_SQL: &str = include_str!("../sql/catalog.sql");

/// Default catalog batch: 20,000 rows or one second, as the plan requires.
pub const CATALOG_BATCH_ROWS: usize = 20_000;
/// Default catalog batch interval.
pub const CATALOG_BATCH_INTERVAL: Duration = Duration::from_secs(1);
/// Bounded writer queue.
pub const WRITER_QUEUE_CAPACITY: usize = 1024;

/// Options for opening the catalog.
#[derive(Debug, Clone)]
pub struct CatalogOptions {
    /// Rows per writer batch.
    pub batch_rows: usize,
    /// Longest a batch waits before it is committed.
    pub batch_interval: Duration,
    /// Writer queue capacity.
    pub queue_capacity: usize,
}

impl Default for CatalogOptions {
    fn default() -> Self {
        Self {
            batch_rows: CATALOG_BATCH_ROWS,
            batch_interval: CATALOG_BATCH_INTERVAL,
            queue_capacity: WRITER_QUEUE_CAPACITY,
        }
    }
}

/// One device row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRow {
    /// Filesystem UUID, volume GUID, or a derived key.
    pub stable_key: String,
    /// Optional label.
    pub label: Option<String>,
    /// Device class.
    pub class: DeviceClass,
    /// Filesystem type.
    pub fs_type: String,
    /// Mount path.
    pub mount_path: StoredPath,
    /// Capability bits.
    pub capabilities: i64,
    /// Total bytes, if known.
    pub total_bytes: Option<i64>,
    /// Free bytes, if known.
    pub free_bytes: Option<i64>,
}

/// One scan row to insert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanInsert {
    /// Scan state.
    pub state: ScanState,
    /// Config snapshot.
    pub config_json: String,
    /// Application version.
    pub app_version: String,
}

/// One issue row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueRow {
    /// Scan that found the issue.
    pub scan_id: i64,
    /// Path that failed.
    pub path: StoredPath,
    /// Issue code.
    pub code: IssueCode,
    /// Message.
    pub message: String,
}

/// Typed catalog write.
#[derive(Debug, Clone)]
pub enum CatalogWrite {
    /// Insert or update a device by `stable_key`.
    UpsertDevice(DeviceRow),
    /// Insert a scan and return... handled separately because it needs an id.
    InsertScan(ScanInsert),
    /// Insert one issue.
    InsertIssue(IssueRow),
    /// Record a scan root.
    InsertScanRoot(ScanRootRow),
    /// Update scan state and counters.
    UpdateScan(ScanUpdate),
    /// Insert or update a directory.
    UpsertDirectory(DirectoryRow),
    /// Mark a folder as fully listed by `scan_id`.
    MarkDirectoryListed {
        /// Directory id.
        directory_id: i64,
        /// Scan that finished listing the folder.
        scan_id: i64,
    },
    /// Insert or update one file name.
    UpsertEntry(EntryRow),
    /// Insert a MIME name.
    UpsertMime(String),
    /// Insert content, or return the existing row for the same hash.
    InsertContent(ContentInsert),
    /// Attach analysis to an entry.
    ApplyEntryAnalysis(EntryAnalysis),
    /// Mark names in one folder that this scan did not see as missing.
    MarkUnseenInDirectory {
        /// Folder that was listed.
        directory_id: i64,
        /// Scan that listed the folder.
        scan_id: i64,
    },
    /// Store type-hash status and media fields.
    UpdateTypeHash(TypeHashUpdate),
    /// Store or replace a type-specific hash.
    UpsertSimilarity(SimilarityInsert),
    /// Store or replace a confirmed near-duplicate pair.
    UpsertSimilarPair(SimilarPairInsert),
    /// Drop stored near-duplicate pairs before a new search.
    ClearSimilarPairs,
}

impl CatalogWrite {
    fn row_count(&self) -> usize {
        1
    }
}

enum CatalogMsg {
    Queue {
        write: CatalogWrite,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    Write {
        write: CatalogWrite,
        reply: mpsc::Sender<Result<i64, StoreError>>,
    },
    Flush {
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    Shutdown,
}

/// Open catalog database.
pub struct CatalogDb {
    path: PathBuf,
    writer: SyncSender<CatalogMsg>,
    join: Option<JoinHandle<()>>,
}

impl CatalogDb {
    /// Create or open `catalog.db` at `path`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::CatalogDamaged`] when the file fails `quick_check`,
    /// or [`StoreError::Database`] for other SQLite failures.
    pub fn open(path: impl Into<PathBuf>, options: CatalogOptions) -> Result<Self, StoreError> {
        let path = path.into();
        let existed = database_file_exists(&path);
        let connection = match open_connection(&path, DatabaseKind::Catalog) {
            Ok(connection) => connection,
            Err(_) if existed => return Err(StoreError::CatalogDamaged { path }),
            Err(error) => return Err(error),
        };
        let version = match sqlite_version(&connection, &path) {
            Ok(version) => version,
            Err(_) if existed => return Err(StoreError::CatalogDamaged { path }),
            Err(error) => return Err(error),
        };
        if !sqlite_version_ok(&version) {
            return Err(StoreError::Database {
                path: path.clone(),
                message: format!(
                    "SQLite {version} is older than {}",
                    crate::sqlite::MIN_SQLITE_VERSION
                ),
            });
        }
        if existed && !quick_check_ok(&connection) {
            return Err(StoreError::CatalogDamaged { path });
        }
        if let Err(error) = migrate_catalog(&connection, &path) {
            if existed {
                return Err(StoreError::CatalogDamaged { path });
            }
            return Err(error);
        }
        if !quick_check_ok(&connection) {
            return Err(StoreError::CatalogDamaged { path });
        }
        drop(connection);

        let (tx, rx) = mpsc::sync_channel(options.queue_capacity.max(1));
        let writer_path = path.clone();
        let join = thread::Builder::new()
            .name("dataman-catalog-writer".to_string())
            .spawn(move || catalog_writer_loop(writer_path, rx, options))
            .map_err(|source| StoreError::Io {
                path: path.clone(),
                source,
            })?;
        Ok(Self {
            path,
            writer: tx,
            join: Some(join),
        })
    }

    /// Database path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Queue a write without waiting for the batch to commit.
    ///
    /// The row is durable only after [`CatalogDb::flush`] or the batch limit.
    /// Killing the writer before that commit loses at most this uncommitted batch.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the writer has stopped.
    pub fn queue(&self, write: CatalogWrite) -> Result<(), StoreError> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.writer
            .send(CatalogMsg::Queue {
                write,
                reply: reply_tx,
            })
            .map_err(|_| StoreError::WriterStopped)?;
        reply_rx.recv().map_err(|_| StoreError::WriterStopped)?
    }

    /// Queue a write and wait until its batch is committed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the writer rejects the row.
    pub fn write(&self, write: CatalogWrite) -> Result<i64, StoreError> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.writer
            .send(CatalogMsg::Write {
                write,
                reply: reply_tx,
            })
            .map_err(|_| StoreError::WriterStopped)?;
        reply_rx.recv().map_err(|_| StoreError::WriterStopped)?
    }

    /// Commit every queued catalog write.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the commit fails.
    pub fn flush(&self) -> Result<(), StoreError> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.writer
            .send(CatalogMsg::Flush { reply: reply_tx })
            .map_err(|_| StoreError::WriterStopped)?;
        reply_rx.recv().map_err(|_| StoreError::WriterStopped)?
    }

    /// Open a separate reader connection.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the reader cannot open.
    pub fn reader(&self) -> Result<CatalogReader, StoreError> {
        Ok(CatalogReader {
            path: self.path.clone(),
            connection: open_reader(&self.path, DatabaseKind::Catalog)?,
        })
    }
}

impl Drop for CatalogDb {
    fn drop(&mut self) {
        let _ = self.writer.send(CatalogMsg::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// Read-only catalog connection.
pub struct CatalogReader {
    pub(crate) path: PathBuf,
    pub(crate) connection: Connection,
}

impl CatalogReader {
    /// Number of rows in `issue`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn issue_count(&self) -> Result<i64, StoreError> {
        self.connection
            .query_row("SELECT COUNT(*) FROM issue", [], |row| row.get(0))
            .map_err(|error| db_error(&self.path, error))
    }

    /// Device id for `stable_key`, if present.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn device_id(&self, stable_key: &str) -> Result<Option<i64>, StoreError> {
        self.connection
            .query_row(
                "SELECT id FROM device WHERE stable_key = ?1",
                params![stable_key],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
    }

    /// Mount path bytes of a device.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn device_mount_path(&self, id: i64) -> Result<Option<Vec<u8>>, StoreError> {
        self.connection
            .query_row(
                "SELECT mount_path FROM device WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
    }

    /// Names of user tables.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn table_names(&self) -> Result<Vec<String>, StoreError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
            )
            .map_err(|error| db_error(&self.path, error))?;
        let rows = statement
            .query_map([], |row| row.get(0))
            .map_err(|error| db_error(&self.path, error))?;
        let mut names = Vec::new();
        for row in rows {
            names.push(row.map_err(|error| db_error(&self.path, error))?);
        }
        Ok(names)
    }

    /// True when `table` is declared `STRICT`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn table_is_strict(&self, table: &str) -> Result<bool, StoreError> {
        let sql: String = self
            .connection
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1",
                params![table],
                |row| row.get(0),
            )
            .map_err(|error| db_error(&self.path, error))?;
        Ok(sql.to_ascii_uppercase().contains("STRICT"))
    }

    /// SQLite library version.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the version cannot be read.
    pub fn sqlite_version(&self) -> Result<String, StoreError> {
        sqlite_version(&self.connection, &self.path)
    }
}

fn migrate_catalog(connection: &Connection, path: &Path) -> Result<(), StoreError> {
    let version = user_version(connection, path)?;
    if version > CATALOG_SCHEMA_VERSION {
        return Err(StoreError::Database {
            path: path.to_path_buf(),
            message: format!("catalog schema {version} is newer than {CATALOG_SCHEMA_VERSION}"),
        });
    }
    if version == 0 {
        ensure_fresh_schema(
            connection,
            path,
            CATALOG_SCHEMA_SQL,
            CATALOG_SCHEMA_VERSION,
            "watch_state",
        )?;
    }
    Ok(())
}

fn catalog_writer_loop(path: PathBuf, rx: Receiver<CatalogMsg>, options: CatalogOptions) {
    let connection = match open_connection(&path, DatabaseKind::Catalog) {
        Ok(connection) => connection,
        Err(_) => return,
    };
    let mut pending: Vec<PendingWrite> = Vec::new();
    let mut pending_rows = 0_usize;
    let mut batch_started: Option<Instant> = None;

    loop {
        let timeout = match batch_started {
            Some(started) => options
                .batch_interval
                .saturating_sub(started.elapsed())
                .max(Duration::from_millis(1)),
            None => Duration::from_secs(60),
        };
        match rx.recv_timeout(timeout) {
            Ok(CatalogMsg::Queue { write, reply }) => {
                pending_rows += write.row_count();
                pending.push(PendingWrite::Queued { write });
                let _ = reply.send(Ok(()));
                if batch_started.is_none() {
                    batch_started = Some(Instant::now());
                }
                if pending_rows >= options.batch_rows.max(1) {
                    let _ = commit_catalog_batch(&connection, &path, &mut pending);
                    pending_rows = 0;
                    batch_started = None;
                }
            }
            Ok(CatalogMsg::Write { write, reply }) => {
                pending.push(PendingWrite::Awaited { write, reply });
                let _ = commit_catalog_batch(&connection, &path, &mut pending);
                pending_rows = 0;
                batch_started = None;
            }
            Ok(CatalogMsg::Flush { reply }) => {
                let result = commit_catalog_batch(&connection, &path, &mut pending);
                pending_rows = 0;
                batch_started = None;
                let _ = reply.send(result);
            }
            Ok(CatalogMsg::Shutdown) => {
                let _ = commit_catalog_batch(&connection, &path, &mut pending);
                break;
            }
            Err(RecvTimeoutError::Timeout) => {
                if !pending.is_empty() {
                    let _ = commit_catalog_batch(&connection, &path, &mut pending);
                    pending_rows = 0;
                    batch_started = None;
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = commit_catalog_batch(&connection, &path, &mut pending);
                break;
            }
        }
    }
}

/// One catalog write waiting in the current batch.
enum PendingWrite {
    Queued {
        write: CatalogWrite,
    },
    Awaited {
        write: CatalogWrite,
        reply: mpsc::Sender<Result<i64, StoreError>>,
    },
}

impl PendingWrite {
    fn write(&self) -> &CatalogWrite {
        match self {
            Self::Queued { write } | Self::Awaited { write, .. } => write,
        }
    }
}

fn commit_catalog_batch(
    connection: &Connection,
    path: &Path,
    pending: &mut Vec<PendingWrite>,
) -> Result<(), StoreError> {
    if pending.is_empty() {
        return Ok(());
    }
    let tx = match connection.unchecked_transaction() {
        Ok(tx) => tx,
        Err(error) => {
            let err = db_error(path, error);
            fail_pending(pending, &err);
            return Err(err);
        }
    };
    let mut ids = Vec::new();
    for item in pending.iter() {
        match apply_catalog_write(&tx, path, item.write()) {
            Ok(id) => ids.push(id),
            Err(error) => {
                let _ = tx.rollback();
                fail_pending(pending, &error);
                return Err(error);
            }
        }
    }
    match tx.commit() {
        Ok(()) => {
            for (item, id) in pending.drain(..).zip(ids) {
                if let PendingWrite::Awaited { reply, .. } = item {
                    let _ = reply.send(Ok(id));
                }
            }
            Ok(())
        }
        Err(error) => {
            let err = db_error(path, error);
            fail_pending(pending, &err);
            Err(err)
        }
    }
}

fn fail_pending(pending: &mut Vec<PendingWrite>, error: &StoreError) {
    for item in pending.drain(..) {
        if let PendingWrite::Awaited { reply, .. } = item {
            let _ = reply.send(Err(clone_store_error(error)));
        }
    }
}

fn apply_catalog_write(
    connection: &Connection,
    path: &Path,
    write: &CatalogWrite,
) -> Result<i64, StoreError> {
    match write {
        CatalogWrite::UpsertDevice(row) => upsert_device(connection, path, row),
        CatalogWrite::InsertScan(row) => insert_scan(connection, path, row),
        CatalogWrite::InsertIssue(row) => insert_issue(connection, path, row),
        CatalogWrite::InsertScanRoot(row) => insert_scan_root(connection, path, row),
        CatalogWrite::UpdateScan(row) => update_scan(connection, path, row),
        CatalogWrite::UpsertDirectory(row) => upsert_directory(connection, path, row),
        CatalogWrite::MarkDirectoryListed {
            directory_id,
            scan_id,
        } => mark_directory_listed(connection, path, *directory_id, *scan_id),
        CatalogWrite::UpsertEntry(row) => upsert_entry(connection, path, row),
        CatalogWrite::UpsertMime(name) => upsert_mime(connection, path, name),
        CatalogWrite::InsertContent(row) => insert_content(connection, path, row),
        CatalogWrite::ApplyEntryAnalysis(row) => apply_entry_analysis(connection, path, row),
        CatalogWrite::MarkUnseenInDirectory {
            directory_id,
            scan_id,
        } => mark_unseen_in_directory(connection, path, *directory_id, *scan_id),
        CatalogWrite::UpdateTypeHash(row) => update_type_hash(connection, path, row),
        CatalogWrite::UpsertSimilarity(row) => upsert_similarity(connection, path, row),
        CatalogWrite::UpsertSimilarPair(row) => upsert_similar_pair(connection, path, row),
        CatalogWrite::ClearSimilarPairs => clear_similar_pairs(connection, path),
    }
}

fn upsert_device(connection: &Connection, path: &Path, row: &DeviceRow) -> Result<i64, StoreError> {
    let now = now_ms();
    connection
        .execute(
            "INSERT INTO device (
                stable_key, label, class, fs_type, mount_path, capabilities,
                total_bytes, free_bytes, first_seen_ms, last_seen_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
             ON CONFLICT(stable_key) DO UPDATE SET
                label = excluded.label,
                class = excluded.class,
                fs_type = excluded.fs_type,
                mount_path = excluded.mount_path,
                capabilities = excluded.capabilities,
                total_bytes = excluded.total_bytes,
                free_bytes = excluded.free_bytes,
                last_seen_ms = excluded.last_seen_ms",
            params![
                row.stable_key,
                row.label,
                row.class.code(),
                row.fs_type,
                row.mount_path.as_bytes(),
                row.capabilities,
                row.total_bytes,
                row.free_bytes,
                now,
            ],
        )
        .map_err(|error| db_error(path, error))?;
    connection
        .query_row(
            "SELECT id FROM device WHERE stable_key = ?1",
            params![row.stable_key],
            |result| result.get(0),
        )
        .map_err(|error| db_error(path, error))
}

fn insert_scan(connection: &Connection, path: &Path, row: &ScanInsert) -> Result<i64, StoreError> {
    connection
        .execute(
            "INSERT INTO scan (started_ms, state, config_json, app_version)
             VALUES (?1, ?2, ?3, ?4)",
            params![now_ms(), row.state.code(), row.config_json, row.app_version],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(connection.last_insert_rowid())
}

fn insert_issue(connection: &Connection, path: &Path, row: &IssueRow) -> Result<i64, StoreError> {
    connection
        .execute(
            "INSERT INTO issue (scan_id, path, code, message, at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                row.scan_id,
                row.path.as_bytes(),
                row.code.code(),
                row.message,
                now_ms(),
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(connection.last_insert_rowid())
}

fn clone_store_error(error: &StoreError) -> StoreError {
    match error {
        StoreError::Io { path, source } => StoreError::Io {
            path: path.clone(),
            source: std::io::Error::new(source.kind(), source.to_string()),
        },
        StoreError::Syntax {
            path,
            line,
            column,
            message,
        } => StoreError::Syntax {
            path: path.clone(),
            line: *line,
            column: *column,
            message: message.clone(),
        },
        StoreError::Invalid {
            path,
            location,
            message,
        } => StoreError::Invalid {
            path: path.clone(),
            location: location.clone(),
            message: message.clone(),
        },
        StoreError::NewerSchema {
            path,
            found,
            supported,
        } => StoreError::NewerSchema {
            path: path.clone(),
            found: *found,
            supported: *supported,
        },
        StoreError::RefusingToReplace { path } => {
            StoreError::RefusingToReplace { path: path.clone() }
        }
        StoreError::Database { path, message } => StoreError::Database {
            path: path.clone(),
            message: message.clone(),
        },
        StoreError::CatalogDamaged { path } => StoreError::CatalogDamaged { path: path.clone() },
        StoreError::JournalReadOnly { path, reason } => StoreError::JournalReadOnly {
            path: path.clone(),
            reason: reason.clone(),
        },
        StoreError::WriterStopped => StoreError::WriterStopped,
        StoreError::OperationNotRecorded => StoreError::OperationNotRecorded,
    }
}
