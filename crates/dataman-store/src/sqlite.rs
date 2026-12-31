//! Shared SQLite helpers: open, pragmas, integrity, backup and file modes.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::backup::Backup;
use rusqlite::{Connection, OpenFlags, params};

use crate::error::StoreError;

/// Catalog schema version written by this build.
pub const CATALOG_SCHEMA_VERSION: i32 = 1;
/// Journal schema version written by this build.
pub const JOURNAL_SCHEMA_VERSION: i32 = 1;
/// Oldest bundled SQLite that includes the WAL-reset fix.
pub const MIN_SQLITE_VERSION: &str = "3.51.3";

/// Which database file is being opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseKind {
    /// Rebuildable catalog. WAL, `synchronous=NORMAL`.
    Catalog,
    /// History journal. WAL, `synchronous=FULL`, plus `fullfsync` on macOS.
    Journal,
}

/// Open a SQLite connection with the pragmas for `kind`.
///
/// # Errors
///
/// Returns [`StoreError::Database`] when the file cannot be opened or a pragma fails.
pub fn open_connection(path: &Path, kind: DatabaseKind) -> Result<Connection, StoreError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_FULL_MUTEX;
    let connection =
        Connection::open_with_flags(path, flags).map_err(|error| db_error(path, error))?;
    apply_pragmas(&connection, path, kind)?;
    set_private_file(path)?;
    set_private_file(&wal_path(path))?;
    set_private_file(&shm_path(path))?;
    Ok(connection)
}

/// Open an existing database read-only.
///
/// # Errors
///
/// Returns [`StoreError::Database`] when the file cannot be opened.
pub fn open_reader(path: &Path, kind: DatabaseKind) -> Result<Connection, StoreError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_FULL_MUTEX;
    let connection =
        Connection::open_with_flags(path, flags).map_err(|error| db_error(path, error))?;
    apply_pragmas(&connection, path, kind)?;
    Ok(connection)
}

fn apply_pragmas(
    connection: &Connection,
    path: &Path,
    kind: DatabaseKind,
) -> Result<(), StoreError> {
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(|error| db_error(path, error))?;
    connection
        .pragma_update(None, "foreign_keys", true)
        .map_err(|error| db_error(path, error))?;
    connection
        .pragma_update(None, "temp_store", "MEMORY")
        .map_err(|error| db_error(path, error))?;
    let mode: String = connection
        .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))
        .map_err(|error| db_error(path, error))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(StoreError::Database {
            path: path.to_path_buf(),
            message: format!("journal_mode is {mode}, expected WAL"),
        });
    }
    match kind {
        DatabaseKind::Catalog => {
            connection
                .pragma_update(None, "synchronous", "NORMAL")
                .map_err(|error| db_error(path, error))?;
        }
        DatabaseKind::Journal => {
            connection
                .pragma_update(None, "synchronous", "FULL")
                .map_err(|error| db_error(path, error))?;
            #[cfg(target_os = "macos")]
            connection
                .pragma_update(None, "fullfsync", true)
                .map_err(|error| db_error(path, error))?;
        }
    }
    Ok(())
}

/// SQLite library version string.
///
/// # Errors
///
/// Returns [`StoreError::Database`] when the version cannot be read.
pub fn sqlite_version(connection: &Connection, path: &Path) -> Result<String, StoreError> {
    connection
        .query_row("SELECT sqlite_version()", [], |row| row.get(0))
        .map_err(|error| db_error(path, error))
}

/// True when `version` is at least [`MIN_SQLITE_VERSION`].
#[must_use]
pub fn sqlite_version_ok(version: &str) -> bool {
    parse_version(version) >= parse_version(MIN_SQLITE_VERSION)
}

fn parse_version(version: &str) -> (u32, u32, u32) {
    let mut parts = version.split('.');
    let major = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

/// `PRAGMA user_version`.
///
/// # Errors
///
/// Returns [`StoreError::Database`] when the pragma cannot be read.
pub fn user_version(connection: &Connection, path: &Path) -> Result<i32, StoreError> {
    connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|error| db_error(path, error))
}

/// Set `PRAGMA user_version`.
///
/// # Errors
///
/// Returns [`StoreError::Database`] when the pragma cannot be written.
pub fn set_user_version(
    connection: &Connection,
    path: &Path,
    version: i32,
) -> Result<(), StoreError> {
    connection
        .pragma_update(None, "user_version", version)
        .map_err(|error| db_error(path, error))
}

/// Run `PRAGMA quick_check` and return true when the database reports `ok`.
pub fn quick_check_ok(connection: &Connection) -> bool {
    match connection.query_row("PRAGMA quick_check", [], |row| row.get::<_, String>(0)) {
        Ok(result) => result.eq_ignore_ascii_case("ok"),
        Err(_) => false,
    }
}

/// True when `path` exists and is not an empty placeholder.
#[must_use]
pub fn database_file_exists(path: &Path) -> bool {
    path.is_file()
        && fs::metadata(path)
            .map(|meta| meta.len() > 0)
            .unwrap_or(false)
}

/// Copy `source` to `dest` with the SQLite backup API.
///
/// The destination is a finished snapshot, so it uses a rollback journal rather
/// than WAL. That keeps one backup file and avoids extra sidecar flushes.
///
/// # Errors
///
/// Returns [`StoreError`] when the backup cannot be written.
pub fn backup_to(source: &Connection, dest: &Path, kind: DatabaseKind) -> Result<(), StoreError> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|source_error| StoreError::Io {
            path: parent.to_path_buf(),
            source: source_error,
        })?;
    }
    let mut destination = open_backup_destination(dest, kind)?;
    {
        let backup =
            Backup::new(source, &mut destination).map_err(|error| db_error(dest, error))?;
        backup
            .run_to_completion(100, Duration::from_millis(0), None)
            .map_err(|error| db_error(dest, error))?;
    }
    destination
        .close()
        .map_err(|(_, error)| db_error(dest, error))?;
    set_private_file(dest)?;
    Ok(())
}

fn open_backup_destination(path: &Path, kind: DatabaseKind) -> Result<Connection, StoreError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_FULL_MUTEX;
    let connection =
        Connection::open_with_flags(path, flags).map_err(|error| db_error(path, error))?;
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(|error| db_error(path, error))?;
    let mode: String = connection
        .pragma_update_and_check(None, "journal_mode", "DELETE", |row| row.get(0))
        .map_err(|error| db_error(path, error))?;
    if !mode.eq_ignore_ascii_case("delete") {
        return Err(StoreError::Database {
            path: path.to_path_buf(),
            message: format!("journal_mode is {mode}, expected DELETE"),
        });
    }
    match kind {
        DatabaseKind::Catalog => {
            connection
                .pragma_update(None, "synchronous", "NORMAL")
                .map_err(|error| db_error(path, error))?;
        }
        DatabaseKind::Journal => {
            connection
                .pragma_update(None, "synchronous", "FULL")
                .map_err(|error| db_error(path, error))?;
            #[cfg(target_os = "macos")]
            connection
                .pragma_update(None, "fullfsync", true)
                .map_err(|error| db_error(path, error))?;
        }
    }
    set_private_file(path)?;
    Ok(connection)
}

/// Apply `sql` as a schema script.
///
/// # Errors
///
/// Returns [`StoreError::Database`] when SQLite rejects the script.
pub fn apply_schema(connection: &Connection, path: &Path, sql: &str) -> Result<(), StoreError> {
    connection
        .execute_batch(sql)
        .map_err(|error| db_error(path, error))
}

/// Create schema `version` from `sql`, recovering a kill that left tables behind.
///
/// Schema creation and `user_version` run in one transaction. If `complete_table`
/// already exists while `user_version` is still 0, the version is stamped and the
/// existing tables are kept. A partial leftover schema is dropped and recreated.
///
/// # Errors
///
/// Returns [`StoreError::Database`] when SQLite rejects the schema or the version stamp.
pub(crate) fn ensure_fresh_schema(
    connection: &Connection,
    path: &Path,
    sql: &str,
    version: i32,
    complete_table: &str,
) -> Result<(), StoreError> {
    let tx = connection
        .unchecked_transaction()
        .map_err(|error| db_error(path, error))?;
    if table_exists(&tx, path, complete_table)? {
        set_user_version(&tx, path, version)?;
        tx.commit().map_err(|error| db_error(path, error))?;
        return Ok(());
    }
    if any_user_table(&tx, path)? {
        drop_user_schema(&tx, path)?;
    }
    apply_schema(&tx, path, sql)?;
    set_user_version(&tx, path, version)?;
    tx.commit().map_err(|error| db_error(path, error))?;
    Ok(())
}

fn table_exists(connection: &Connection, path: &Path, name: &str) -> Result<bool, StoreError> {
    let count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![name],
            |row| row.get(0),
        )
        .map_err(|error| db_error(path, error))?;
    Ok(count > 0)
}

fn any_user_table(connection: &Connection, path: &Path) -> Result<bool, StoreError> {
    let count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            [],
            |row| row.get(0),
        )
        .map_err(|error| db_error(path, error))?;
    Ok(count > 0)
}

fn drop_user_schema(connection: &Connection, path: &Path) -> Result<(), StoreError> {
    connection
        .pragma_update(None, "foreign_keys", false)
        .map_err(|error| db_error(path, error))?;
    let mut statement = connection
        .prepare(
            "SELECT type, name FROM sqlite_master
             WHERE name NOT LIKE 'sqlite_%' AND type IN ('trigger', 'view', 'table')",
        )
        .map_err(|error| db_error(path, error))?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|error| db_error(path, error))?;
    let mut objects = Vec::new();
    for row in rows {
        objects.push(row.map_err(|error| db_error(path, error))?);
    }
    drop(statement);
    for (kind, name) in objects {
        let sql = format!("DROP {kind} IF EXISTS \"{}\"", name.replace('"', "\"\""));
        connection
            .execute_batch(&sql)
            .map_err(|error| db_error(path, error))?;
    }
    connection
        .pragma_update(None, "foreign_keys", true)
        .map_err(|error| db_error(path, error))?;
    Ok(())
}

/// Convert a rusqlite error into [`StoreError::Database`].
#[must_use]
pub fn db_error(path: &Path, error: rusqlite::Error) -> StoreError {
    StoreError::Database {
        path: path.to_path_buf(),
        message: error.to_string(),
    }
}

/// WAL sidecar path.
#[must_use]
pub fn wal_path(path: &Path) -> PathBuf {
    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    PathBuf::from(wal)
}

/// Shared-memory sidecar path.
#[must_use]
pub fn shm_path(path: &Path) -> PathBuf {
    let mut shm = path.as_os_str().to_os_string();
    shm.push("-shm");
    PathBuf::from(shm)
}

/// Restrict a database file to the current user on Unix.
///
/// # Errors
///
/// Returns [`StoreError::Io`] when permissions cannot be set.
pub fn set_private_file(path: &Path) -> Result<(), StoreError> {
    if !path.exists() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(|source| {
            StoreError::Io {
                path: path.to_path_buf(),
                source,
            }
        })?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

/// Current time in milliseconds since the Unix epoch.
#[must_use]
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
