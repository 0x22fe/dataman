//! Patch rows that warn before a keeper is removed.

use std::path::Path;

use dataman_model::StoredPath;
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::StoreError;
use crate::sqlite::{db_error, now_ms};

/// One stored patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchRow {
    /// Row id.
    pub id: i64,
    /// Patch file path.
    pub patch_path: StoredPath,
    /// Keeper path.
    pub keeper_path: StoredPath,
    /// Keeper hash.
    pub keeper_sha256: Vec<u8>,
    /// Original hash.
    pub original_sha256: Vec<u8>,
    /// Protected clone, if the filesystem allowed one.
    pub keeper_clone: Option<StoredPath>,
    /// Last successful verify time.
    pub verified_ms: i64,
}

/// Insert or replace a patch row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchInsert {
    /// Patch file path.
    pub patch_path: StoredPath,
    /// Keeper path.
    pub keeper_path: StoredPath,
    /// Keeper hash.
    pub keeper_sha256: Vec<u8>,
    /// Original hash.
    pub original_sha256: Vec<u8>,
    /// Protected clone, if any.
    pub keeper_clone: Option<StoredPath>,
}

pub(crate) fn upsert_patch(
    connection: &Connection,
    path: &Path,
    insert: &PatchInsert,
) -> Result<i64, StoreError> {
    connection
        .execute(
            "INSERT INTO patch (patch_path, keeper_path, keeper_sha256, original_sha256, keeper_clone, verified_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(patch_path) DO UPDATE SET
               keeper_path = excluded.keeper_path,
               keeper_sha256 = excluded.keeper_sha256,
               original_sha256 = excluded.original_sha256,
               keeper_clone = excluded.keeper_clone,
               verified_ms = excluded.verified_ms",
            params![
                insert.patch_path.as_bytes(),
                insert.keeper_path.as_bytes(),
                insert.keeper_sha256,
                insert.original_sha256,
                insert.keeper_clone.as_ref().map(StoredPath::as_bytes),
                now_ms(),
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(connection.last_insert_rowid())
}

pub(crate) fn delete_patch(
    connection: &Connection,
    path: &Path,
    patch_path: &StoredPath,
) -> Result<(), StoreError> {
    connection
        .execute(
            "DELETE FROM patch WHERE patch_path = ?1",
            params![patch_path.as_bytes()],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(())
}

pub(crate) fn list_patches(
    connection: &Connection,
    path: &Path,
) -> Result<Vec<PatchRow>, StoreError> {
    let mut statement = connection
        .prepare(
            "SELECT id, patch_path, keeper_path, keeper_sha256, original_sha256, keeper_clone, verified_ms
             FROM patch ORDER BY id",
        )
        .map_err(|error| db_error(path, error))?;
    let rows = statement
        .query_map([], patch_from_row)
        .map_err(|error| db_error(path, error))?;
    let mut patches = Vec::new();
    for row in rows {
        patches.push(row.map_err(|error| db_error(path, error))?);
    }
    Ok(patches)
}

pub(crate) fn patches_for_keeper(
    connection: &Connection,
    path: &Path,
    keeper_path: &StoredPath,
) -> Result<Vec<PatchRow>, StoreError> {
    let mut statement = connection
        .prepare(
            "SELECT id, patch_path, keeper_path, keeper_sha256, original_sha256, keeper_clone, verified_ms
             FROM patch WHERE keeper_path = ?1 ORDER BY id",
        )
        .map_err(|error| db_error(path, error))?;
    let rows = statement
        .query_map(params![keeper_path.as_bytes()], patch_from_row)
        .map_err(|error| db_error(path, error))?;
    let mut patches = Vec::new();
    for row in rows {
        patches.push(row.map_err(|error| db_error(path, error))?);
    }
    Ok(patches)
}

pub(crate) fn patch_by_path(
    connection: &Connection,
    path: &Path,
    patch_path: &StoredPath,
) -> Result<Option<PatchRow>, StoreError> {
    connection
        .query_row(
            "SELECT id, patch_path, keeper_path, keeper_sha256, original_sha256, keeper_clone, verified_ms
             FROM patch WHERE patch_path = ?1",
            params![patch_path.as_bytes()],
            patch_from_row,
        )
        .optional()
        .map_err(|error| db_error(path, error))
}

fn patch_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PatchRow> {
    let patch_path: Vec<u8> = row.get(1)?;
    let keeper_path: Vec<u8> = row.get(2)?;
    let clone: Option<Vec<u8>> = row.get(5)?;
    let patch_path = StoredPath::from_stored_bytes(patch_path).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Blob, Box::new(error))
    })?;
    let keeper_path = StoredPath::from_stored_bytes(keeper_path).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Blob, Box::new(error))
    })?;
    let keeper_clone = match clone {
        Some(bytes) => Some(StoredPath::from_stored_bytes(bytes).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                5,
                rusqlite::types::Type::Blob,
                Box::new(error),
            )
        })?),
        None => None,
    };
    Ok(PatchRow {
        id: row.get(0)?,
        patch_path,
        keeper_path,
        keeper_sha256: row.get(3)?,
        original_sha256: row.get(4)?,
        keeper_clone,
        verified_ms: row.get(6)?,
    })
}
