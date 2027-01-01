//! Type hashes and confirmed near-duplicate pairs.

use dataman_model::{SimilarityAlgorithm, StoredPath, TypeHashStatus};
use rusqlite::{Connection, OptionalExtension, params};

use crate::catalog::CatalogReader;
use crate::error::StoreError;
use crate::sqlite::db_error;

/// One type-specific hash to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimilarityInsert {
    /// Content row.
    pub content_id: i64,
    /// Algorithm.
    pub algorithm: SimilarityAlgorithm,
    /// Algorithm version.
    pub algo_version: i64,
    /// Quality, when the algorithm has one.
    pub quality: Option<i64>,
    /// Hash bytes.
    pub hash: Vec<u8>,
}

/// Type-hash status and media fields for one content row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeHashUpdate {
    /// Content row.
    pub content_id: i64,
    /// Status after hashing.
    pub status: TypeHashStatus,
    /// Media JSON, when hashing produced it.
    pub media_json: Option<String>,
}

/// One confirmed near-duplicate pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimilarPairInsert {
    /// Smaller content id.
    pub content_a: i64,
    /// Larger content id.
    pub content_b: i64,
    /// Algorithm.
    pub algorithm: SimilarityAlgorithm,
    /// Distance or inverse overlap.
    pub distance: i64,
}

/// Content waiting for a type-specific hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingTypeHash {
    /// Content id.
    pub content_id: i64,
    /// One present path for that content.
    pub path: StoredPath,
    /// MIME name.
    pub mime: Option<String>,
    /// Size in bytes.
    pub size: i64,
    /// Current type-hash status.
    pub status: TypeHashStatus,
}

/// One hashed content row used for near-duplicate search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimilarityRow {
    /// Content id.
    pub content_id: i64,
    /// Algorithm.
    pub algorithm: SimilarityAlgorithm,
    /// Quality, when present.
    pub quality: Option<i64>,
    /// Hash bytes.
    pub hash: Vec<u8>,
    /// Size in bytes.
    pub size: i64,
    /// MIME name.
    pub mime: Option<String>,
    /// Media JSON.
    pub media_json: Option<String>,
    /// TLSH bytes.
    pub raw_hash: Option<Vec<u8>>,
}

pub(crate) fn update_type_hash(
    connection: &Connection,
    path: &std::path::Path,
    row: &TypeHashUpdate,
) -> Result<i64, StoreError> {
    connection
        .execute(
            "UPDATE content SET type_hash_status = ?1, media_json = ?2 WHERE id = ?3",
            params![row.status.code(), row.media_json, row.content_id],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(row.content_id)
}

pub(crate) fn upsert_similarity(
    connection: &Connection,
    path: &std::path::Path,
    row: &SimilarityInsert,
) -> Result<i64, StoreError> {
    connection
        .execute(
            "INSERT INTO similarity (content_id, algorithm, part, algo_version, quality, hash)
             VALUES (?1, ?2, 0, ?3, ?4, ?5)
             ON CONFLICT(content_id, algorithm, part) DO UPDATE SET
                algo_version = excluded.algo_version,
                quality = excluded.quality,
                hash = excluded.hash",
            params![
                row.content_id,
                row.algorithm.code(),
                row.algo_version,
                row.quality,
                row.hash,
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(row.content_id)
}

pub(crate) fn upsert_similar_pair(
    connection: &Connection,
    path: &std::path::Path,
    row: &SimilarPairInsert,
) -> Result<i64, StoreError> {
    let (content_a, content_b) = if row.content_a < row.content_b {
        (row.content_a, row.content_b)
    } else {
        (row.content_b, row.content_a)
    };
    connection
        .execute(
            "INSERT INTO similar_pair (content_a, content_b, algorithm, distance)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(content_a, content_b, algorithm) DO UPDATE SET
                distance = excluded.distance",
            params![content_a, content_b, row.algorithm.code(), row.distance],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(content_a)
}

pub(crate) fn clear_similar_pairs(
    connection: &Connection,
    path: &std::path::Path,
) -> Result<i64, StoreError> {
    connection
        .execute("DELETE FROM similar_pair", [])
        .map_err(|error| db_error(path, error))?;
    Ok(0)
}

impl CatalogReader {
    /// Content rows whose type hash is still pending or too large to keep.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn pending_type_hashes(&self) -> Result<Vec<PendingTypeHash>, StoreError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT content.id, directory.id, entry.name, mime.name, content.size,
                        content.type_hash_status
                 FROM content
                 JOIN entry ON entry.content_id = content.id
                 JOIN directory ON directory.id = entry.directory_id
                 LEFT JOIN mime ON mime.id = content.sniffed_mime_id
                 WHERE entry.presence = 0
                   AND content.type_hash_status IN (1, 4)
                 GROUP BY content.id
                 ORDER BY content.id",
            )
            .map_err(|error| db_error(&self.path, error))?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            })
            .map_err(|error| db_error(&self.path, error))?;
        let mut pending = Vec::new();
        for row in rows {
            let (content_id, directory_id, name, mime, size, status) =
                row.map_err(|error| db_error(&self.path, error))?;
            let (path, _) = self.path_of_entry(directory_id, &name)?;
            pending.push(PendingTypeHash {
                content_id,
                path,
                mime,
                size,
                status: TypeHashStatus::from_code(status).unwrap_or(TypeHashStatus::Pending),
            });
        }
        Ok(pending)
    }

    /// Finished type hashes, with the fields matching needs.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn similarity_rows(&self) -> Result<Vec<SimilarityRow>, StoreError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT similarity.content_id, similarity.algorithm, similarity.quality,
                        similarity.hash, content.size, mime.name, content.media_json,
                        content.raw_hash
                 FROM similarity
                 JOIN content ON content.id = similarity.content_id
                 LEFT JOIN mime ON mime.id = content.sniffed_mime_id
                 WHERE content.type_hash_status = 2
                 ORDER BY similarity.content_id",
            )
            .map_err(|error| db_error(&self.path, error))?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<Vec<u8>>>(7)?,
                ))
            })
            .map_err(|error| db_error(&self.path, error))?;
        let mut hashed = Vec::new();
        for row in rows {
            let (content_id, algorithm, quality, hash, size, mime, media_json, raw_hash) =
                row.map_err(|error| db_error(&self.path, error))?;
            hashed.push(SimilarityRow {
                content_id,
                algorithm: SimilarityAlgorithm::from_code(algorithm)
                    .unwrap_or(SimilarityAlgorithm::MinHash),
                quality,
                hash,
                size,
                mime,
                media_json,
                raw_hash,
            });
        }
        Ok(hashed)
    }

    /// Type-hash status of one content row.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn type_hash_status(&self, content_id: i64) -> Result<Option<TypeHashStatus>, StoreError> {
        let status = self
            .connection
            .query_row(
                "SELECT type_hash_status FROM content WHERE id = ?1",
                params![content_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))?;
        Ok(status.and_then(TypeHashStatus::from_code))
    }
}
