//! Plan, approval and file-change rows used by the plan engine.

use std::path::Path;

use dataman_model::{
    Approval, ApprovalChannel, ChangeKind, ChangeState, ClashStyle, PlanKind, PlanState,
    StoredPath, SuggestionSource, UndoState,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::StoreError;
use crate::keys::{file_key, path_key};
use crate::sqlite::{db_error, now_ms};

/// One stored plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRow {
    /// 16-byte plan id.
    pub id: [u8; 16],
    /// Plan kind.
    pub kind: i64,
    /// Plan state.
    pub state: i64,
    /// Revision. Goes up on every edit.
    pub revision: i64,
    /// Creation time.
    pub created_ms: i64,
    /// Catalog age.
    pub cataloged_ms: i64,
    /// Config snapshot.
    pub config_json: String,
    /// Application version.
    pub app_version: String,
}

/// Insert a plan group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanGroupInsert {
    /// Plan that owns the group.
    pub plan_id: [u8; 16],
    /// Title shown in review.
    pub title: String,
    /// Reason message code and values.
    pub reason: String,
    /// Who suggested the group.
    pub suggested_by: SuggestionSource,
    /// Confidence per 1000, if any.
    pub confidence: Option<i64>,
}

/// One stored plan group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanGroupRow {
    /// Group id.
    pub id: i64,
    /// Plan id.
    pub plan_id: Vec<u8>,
    /// Title.
    pub title: String,
    /// Reason.
    pub reason: String,
    /// Suggestion source.
    pub suggested_by: i64,
    /// Confidence per 1000.
    pub confidence: Option<i64>,
}

/// Full file-change insert used when a plan is built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChangeDraft {
    /// Plan that owns the change.
    pub plan_id: [u8; 16],
    /// Group, if any.
    pub group_id: Option<i64>,
    /// Sequence within the plan.
    pub sequence: i64,
    /// Another change this one waits for.
    pub depends_on: Option<i64>,
    /// Change kind.
    pub kind: ChangeKind,
    /// Approval.
    pub approval: Approval,
    /// State.
    pub state: ChangeState,
    /// Old path.
    pub old_path: Option<StoredPath>,
    /// New path.
    pub new_path: Option<StoredPath>,
    /// Old file identity.
    pub old_file_id: Option<Vec<u8>>,
    /// Old size.
    pub old_size: Option<i64>,
    /// Old mtime.
    pub old_mtime_ns: Option<i64>,
    /// Old SHA-256.
    pub old_sha256: Option<[u8; 32]>,
    /// Old metadata JSON.
    pub old_meta_json: Option<String>,
    /// Keeper path for a duplicate.
    pub keeper_path: Option<StoredPath>,
    /// Clash style, if renamed to avoid a clash.
    pub clash_style: Option<ClashStyle>,
    /// Volume stable key for the file key.
    pub volume_stable_key: Option<String>,
}

/// Full stored file change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanFileChange {
    /// Row id.
    pub id: i64,
    /// Plan id.
    pub plan_id: Vec<u8>,
    /// Operation id.
    pub operation_id: Option<i64>,
    /// Group id.
    pub group_id: Option<i64>,
    /// Sequence.
    pub sequence: i64,
    /// Depends on another change.
    pub depends_on: Option<i64>,
    /// Kind.
    pub kind: i64,
    /// Approval.
    pub approval: i64,
    /// State.
    pub state: i64,
    /// Old path bytes.
    pub old_path: Option<Vec<u8>>,
    /// New path bytes.
    pub new_path: Option<Vec<u8>>,
    /// Old identity.
    pub old_file_id: Option<Vec<u8>>,
    /// Old size.
    pub old_size: Option<i64>,
    /// Old mtime.
    pub old_mtime_ns: Option<i64>,
    /// Old hash.
    pub old_sha256: Option<Vec<u8>>,
    /// Old metadata JSON.
    pub old_meta_json: Option<String>,
    /// New identity.
    pub new_file_id: Option<Vec<u8>>,
    /// New size.
    pub new_size: Option<i64>,
    /// New mtime.
    pub new_mtime_ns: Option<i64>,
    /// New hash.
    pub new_sha256: Option<Vec<u8>>,
    /// Trash path.
    pub trash_path: Option<Vec<u8>>,
    /// Keeper path.
    pub keeper_path: Option<Vec<u8>>,
    /// Clash style.
    pub clash_style: Option<i64>,
    /// Undo state.
    pub undo_state: i64,
    /// Undo reason, if any.
    pub undo_reason: Option<i64>,
    /// Change that undid this one.
    pub undone_by: Option<i64>,
    /// Short key of the old path.
    pub old_path_key: Option<i64>,
    /// Short key of the new path.
    pub new_path_key: Option<i64>,
    /// Short key of volume plus file identity.
    pub file_key: Option<i64>,
    /// Error message.
    pub error_message: Option<String>,
}

/// Paths and disk snapshot written when a copied plan is pointed at a new home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChangeRetarget {
    /// Change id.
    pub id: i64,
    /// Old path after the copy.
    pub old_path: Option<StoredPath>,
    /// New path after the copy.
    pub new_path: Option<StoredPath>,
    /// Keeper path after the copy.
    pub keeper_path: Option<StoredPath>,
    /// Identity of the copied file.
    pub old_file_id: Option<Vec<u8>>,
    /// Size of the copied file.
    pub old_size: Option<i64>,
    /// Modification time of the copied file.
    pub old_mtime_ns: Option<i64>,
    /// Hash of the copied file.
    pub old_sha256: Option<[u8; 32]>,
    /// Metadata JSON of the copied file.
    pub old_meta_json: Option<String>,
    /// Volume stable key for the file key.
    pub volume_stable_key: Option<String>,
}

/// Fields written when a change starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChangeStart {
    /// Change id.
    pub id: i64,
    /// Operation carrying it out.
    pub operation_id: i64,
    /// Old path.
    pub old_path: Option<StoredPath>,
    /// Old identity.
    pub old_file_id: Option<Vec<u8>>,
    /// Old size.
    pub old_size: Option<i64>,
    /// Old mtime.
    pub old_mtime_ns: Option<i64>,
    /// Old hash.
    pub old_sha256: Option<[u8; 32]>,
    /// Old metadata JSON.
    pub old_meta_json: Option<String>,
}

/// Fields written when a change finishes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChangeDone {
    /// Change id.
    pub id: i64,
    /// Final state.
    pub state: ChangeState,
    /// New path.
    pub new_path: Option<StoredPath>,
    /// New identity.
    pub new_file_id: Option<Vec<u8>>,
    /// New size.
    pub new_size: Option<i64>,
    /// New mtime.
    pub new_mtime_ns: Option<i64>,
    /// New hash.
    pub new_sha256: Option<[u8; 32]>,
    /// Trash path.
    pub trash_path: Option<StoredPath>,
    /// Undo state after the change.
    pub undo_state: UndoState,
    /// Error message, if any.
    pub error_message: Option<String>,
}

/// Stored approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRow {
    /// Row id.
    pub id: i64,
    /// Plan id.
    pub plan_id: Vec<u8>,
    /// Revision that was approved.
    pub revision: i64,
    /// Digest of the exact plan.
    pub plan_digest: Vec<u8>,
    /// Channel.
    pub channel: i64,
    /// When it was given.
    pub given_ms: i64,
    /// When commit used it.
    pub used_ms: Option<i64>,
}

/// Insert an approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalInsert {
    /// Plan id.
    pub plan_id: [u8; 16],
    /// Revision.
    pub revision: i64,
    /// Digest.
    pub plan_digest: [u8; 32],
    /// Channel.
    pub channel: ApprovalChannel,
}

pub(crate) fn load_plan(
    connection: &Connection,
    path: &Path,
    id: &[u8; 16],
) -> Result<Option<PlanRow>, StoreError> {
    connection
        .query_row(
            "SELECT id, kind, state, revision, created_ms, cataloged_ms, config_json, app_version
             FROM plan WHERE id = ?1",
            params![id.as_slice()],
            plan_from_row,
        )
        .optional()
        .map_err(|error| db_error(path, error))
}

pub(crate) fn list_plans(connection: &Connection, path: &Path) -> Result<Vec<PlanRow>, StoreError> {
    let mut statement = connection
        .prepare(
            "SELECT id, kind, state, revision, created_ms, cataloged_ms, config_json, app_version
             FROM plan ORDER BY created_ms DESC",
        )
        .map_err(|error| db_error(path, error))?;
    let rows = statement
        .query_map([], plan_from_row)
        .map_err(|error| db_error(path, error))?;
    let mut plans = Vec::new();
    for row in rows {
        plans.push(row.map_err(|error| db_error(path, error))?);
    }
    Ok(plans)
}

pub(crate) fn unfinished_plans(
    connection: &Connection,
    path: &Path,
) -> Result<Vec<PlanRow>, StoreError> {
    let mut statement = connection
        .prepare(
            "SELECT id, kind, state, revision, created_ms, cataloged_ms, config_json, app_version
             FROM plan
             WHERE state IN (?1, ?2, ?3, ?4)
             ORDER BY created_ms DESC",
        )
        .map_err(|error| db_error(path, error))?;
    let rows = statement
        .query_map(
            params![
                PlanState::Ready.code(),
                PlanState::Committing.code(),
                PlanState::Paused.code(),
                PlanState::NeedsAttention.code(),
            ],
            plan_from_row,
        )
        .map_err(|error| db_error(path, error))?;
    let mut plans = Vec::new();
    for row in rows {
        plans.push(row.map_err(|error| db_error(path, error))?);
    }
    Ok(plans)
}

pub(crate) fn update_plan_state(
    connection: &Connection,
    path: &Path,
    id: &[u8; 16],
    state: PlanState,
) -> Result<(), StoreError> {
    connection
        .execute(
            "UPDATE plan SET state = ?1 WHERE id = ?2",
            params![state.code(), id.as_slice()],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(())
}

pub(crate) fn bump_plan_revision(
    connection: &Connection,
    path: &Path,
    id: &[u8; 16],
) -> Result<i64, StoreError> {
    connection
        .execute(
            "UPDATE plan SET revision = revision + 1, state = ?1 WHERE id = ?2",
            params![PlanState::Ready.code(), id.as_slice()],
        )
        .map_err(|error| db_error(path, error))?;
    connection
        .query_row(
            "SELECT revision FROM plan WHERE id = ?1",
            params![id.as_slice()],
            |row| row.get(0),
        )
        .map_err(|error| db_error(path, error))
}

pub(crate) fn insert_plan_group(
    connection: &Connection,
    path: &Path,
    group: &PlanGroupInsert,
) -> Result<i64, StoreError> {
    connection
        .execute(
            "INSERT INTO plan_group (plan_id, title, reason, suggested_by, confidence)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                group.plan_id.as_slice(),
                group.title,
                group.reason,
                group.suggested_by.code(),
                group.confidence,
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(connection.last_insert_rowid())
}

pub(crate) fn plan_groups(
    connection: &Connection,
    path: &Path,
    plan_id: &[u8; 16],
) -> Result<Vec<PlanGroupRow>, StoreError> {
    let mut statement = connection
        .prepare(
            "SELECT id, plan_id, title, reason, suggested_by, confidence
             FROM plan_group WHERE plan_id = ?1 ORDER BY id",
        )
        .map_err(|error| db_error(path, error))?;
    let rows = statement
        .query_map(params![plan_id.as_slice()], |row| {
            Ok(PlanGroupRow {
                id: row.get(0)?,
                plan_id: row.get(1)?,
                title: row.get(2)?,
                reason: row.get(3)?,
                suggested_by: row.get(4)?,
                confidence: row.get(5)?,
            })
        })
        .map_err(|error| db_error(path, error))?;
    let mut groups = Vec::new();
    for row in rows {
        groups.push(row.map_err(|error| db_error(path, error))?);
    }
    Ok(groups)
}

pub(crate) fn insert_file_change_draft(
    connection: &Connection,
    path: &Path,
    change: &FileChangeDraft,
) -> Result<i64, StoreError> {
    if change.old_path.is_none() && change.new_path.is_none() {
        return Err(StoreError::Invalid {
            path: path.to_path_buf(),
            location: "file_change".to_string(),
            message: "old_path or new_path is required".to_string(),
        });
    }
    let old_key = change
        .old_path
        .as_ref()
        .map(|path| path_key(path.as_bytes()));
    let new_key = change
        .new_path
        .as_ref()
        .map(|path| path_key(path.as_bytes()));
    let file = match (&change.volume_stable_key, &change.old_file_id) {
        (Some(volume), Some(file_id)) => Some(file_key(volume, file_id)),
        _ => None,
    };
    connection
        .execute(
            "INSERT INTO file_change (
                plan_id, group_id, sequence, depends_on, kind, approval, state,
                old_path, new_path, old_file_id, old_size, old_mtime_ns, old_sha256, old_meta_json,
                keeper_path, clash_style, old_path_key, new_path_key, file_key, undo_state
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
            params![
                change.plan_id.as_slice(),
                change.group_id,
                change.sequence,
                change.depends_on,
                change.kind.code(),
                change.approval.code(),
                change.state.code(),
                change.old_path.as_ref().map(StoredPath::as_bytes),
                change.new_path.as_ref().map(StoredPath::as_bytes),
                change.old_file_id.as_deref(),
                change.old_size,
                change.old_mtime_ns,
                change.old_sha256.as_ref().map(|hash| hash.as_slice()),
                change.old_meta_json,
                change.keeper_path.as_ref().map(StoredPath::as_bytes),
                change.clash_style.map(ClashStyle::code),
                old_key,
                new_key,
                file,
                UndoState::NotCarriedOut.code(),
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(connection.last_insert_rowid())
}

pub(crate) fn plan_file_changes(
    connection: &Connection,
    path: &Path,
    plan_id: &[u8; 16],
) -> Result<Vec<PlanFileChange>, StoreError> {
    let mut statement = connection
        .prepare(
            "SELECT id, plan_id, operation_id, group_id, sequence, depends_on, kind, approval, state,
                    old_path, new_path, old_file_id, old_size, old_mtime_ns, old_sha256, old_meta_json,
                    new_file_id, new_size, new_mtime_ns, new_sha256, trash_path, keeper_path,
                    clash_style, undo_state, undo_reason, undone_by, old_path_key, new_path_key,
                    file_key, error_message
             FROM file_change WHERE plan_id = ?1 ORDER BY sequence",
        )
        .map_err(|error| db_error(path, error))?;
    let rows = statement
        .query_map(params![plan_id.as_slice()], change_from_row)
        .map_err(|error| db_error(path, error))?;
    let mut changes = Vec::new();
    for row in rows {
        changes.push(row.map_err(|error| db_error(path, error))?);
    }
    Ok(changes)
}

pub(crate) fn open_file_changes(
    connection: &Connection,
    path: &Path,
    plan_id: &[u8; 16],
) -> Result<Vec<PlanFileChange>, StoreError> {
    Ok(plan_file_changes(connection, path, plan_id)?
        .into_iter()
        .filter(|change| {
            change.state == ChangeState::Started.code()
                || change.state == ChangeState::NeedsAttention.code()
        })
        .collect())
}

pub(crate) fn retarget_file_changes(
    connection: &Connection,
    path: &Path,
    changes: &[FileChangeRetarget],
) -> Result<(), StoreError> {
    let tx = connection
        .unchecked_transaction()
        .map_err(|error| db_error(path, error))?;
    for change in changes {
        if change.old_path.is_none() && change.new_path.is_none() {
            return Err(StoreError::Invalid {
                path: path.to_path_buf(),
                location: "file_change".to_string(),
                message: "old_path or new_path is required".to_string(),
            });
        }
        let old_key = change
            .old_path
            .as_ref()
            .map(|stored| path_key(stored.as_bytes()));
        let new_key = change
            .new_path
            .as_ref()
            .map(|stored| path_key(stored.as_bytes()));
        let file = match (&change.volume_stable_key, &change.old_file_id) {
            (Some(volume), Some(file_id)) => Some(file_key(volume, file_id)),
            _ => None,
        };
        tx.execute(
            "UPDATE file_change SET
                old_path = ?1,
                new_path = ?2,
                keeper_path = ?3,
                old_file_id = ?4,
                old_size = ?5,
                old_mtime_ns = ?6,
                old_sha256 = ?7,
                old_meta_json = ?8,
                old_path_key = ?9,
                new_path_key = ?10,
                file_key = ?11
             WHERE id = ?12",
            params![
                change.old_path.as_ref().map(StoredPath::as_bytes),
                change.new_path.as_ref().map(StoredPath::as_bytes),
                change.keeper_path.as_ref().map(StoredPath::as_bytes),
                change.old_file_id.as_deref(),
                change.old_size,
                change.old_mtime_ns,
                change.old_sha256.as_ref().map(|hash| hash.as_slice()),
                change.old_meta_json,
                old_key,
                new_key,
                file,
                change.id,
            ],
        )
        .map_err(|error| db_error(path, error))?;
    }
    tx.commit().map_err(|error| db_error(path, error))?;
    Ok(())
}

pub(crate) fn mark_change_started(
    connection: &Connection,
    path: &Path,
    start: &FileChangeStart,
) -> Result<(), StoreError> {
    connection
        .execute(
            "UPDATE file_change SET
                operation_id = ?1,
                state = ?2,
                old_path = COALESCE(?3, old_path),
                old_file_id = ?4,
                old_size = ?5,
                old_mtime_ns = ?6,
                old_sha256 = ?7,
                old_meta_json = ?8,
                started_ms = ?9
             WHERE id = ?10",
            params![
                start.operation_id,
                ChangeState::Started.code(),
                start.old_path.as_ref().map(StoredPath::as_bytes),
                start.old_file_id.as_deref(),
                start.old_size,
                start.old_mtime_ns,
                start.old_sha256.as_ref().map(|hash| hash.as_slice()),
                start.old_meta_json,
                now_ms(),
                start.id,
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(())
}

pub(crate) fn mark_change_finished(
    connection: &Connection,
    path: &Path,
    done: &FileChangeDone,
) -> Result<(), StoreError> {
    let new_key = done.new_path.as_ref().map(|path| path_key(path.as_bytes()));
    connection
        .execute(
            "UPDATE file_change SET
                state = ?1,
                new_path = COALESCE(?2, new_path),
                new_file_id = ?3,
                new_size = ?4,
                new_mtime_ns = ?5,
                new_sha256 = ?6,
                trash_path = ?7,
                undo_state = ?8,
                error_message = ?9,
                new_path_key = COALESCE(?10, new_path_key),
                finished_ms = ?11
             WHERE id = ?12",
            params![
                done.state.code(),
                done.new_path.as_ref().map(StoredPath::as_bytes),
                done.new_file_id.as_deref(),
                done.new_size,
                done.new_mtime_ns,
                done.new_sha256.as_ref().map(|hash| hash.as_slice()),
                done.trash_path.as_ref().map(StoredPath::as_bytes),
                done.undo_state.code(),
                done.error_message,
                new_key,
                now_ms(),
                done.id,
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(())
}

pub(crate) fn set_change_approval(
    connection: &Connection,
    path: &Path,
    id: i64,
    approval: Approval,
) -> Result<(), StoreError> {
    connection
        .execute(
            "UPDATE file_change SET approval = ?1 WHERE id = ?2",
            params![approval.code(), id],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(())
}

pub(crate) fn insert_approval(
    connection: &Connection,
    path: &Path,
    approval: &ApprovalInsert,
) -> Result<i64, StoreError> {
    connection
        .execute(
            "INSERT INTO approval (plan_id, revision, plan_digest, channel, given_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                approval.plan_id.as_slice(),
                approval.revision,
                approval.plan_digest.as_slice(),
                approval.channel.code(),
                now_ms(),
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(connection.last_insert_rowid())
}

pub(crate) fn latest_approval(
    connection: &Connection,
    path: &Path,
    plan_id: &[u8; 16],
) -> Result<Option<ApprovalRow>, StoreError> {
    connection
        .query_row(
            "SELECT id, plan_id, revision, plan_digest, channel, given_ms, used_ms
             FROM approval WHERE plan_id = ?1 ORDER BY id DESC LIMIT 1",
            params![plan_id.as_slice()],
            |row| {
                Ok(ApprovalRow {
                    id: row.get(0)?,
                    plan_id: row.get(1)?,
                    revision: row.get(2)?,
                    plan_digest: row.get(3)?,
                    channel: row.get(4)?,
                    given_ms: row.get(5)?,
                    used_ms: row.get(6)?,
                })
            },
        )
        .optional()
        .map_err(|error| db_error(path, error))
}

pub(crate) fn mark_approval_used(
    connection: &Connection,
    path: &Path,
    id: i64,
) -> Result<(), StoreError> {
    connection
        .execute(
            "UPDATE approval SET used_ms = ?1 WHERE id = ?2",
            params![now_ms(), id],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(())
}

pub(crate) fn cancel_approvals(
    connection: &Connection,
    path: &Path,
    plan_id: &[u8; 16],
) -> Result<(), StoreError> {
    connection
        .execute(
            "UPDATE approval SET used_ms = ?1 WHERE plan_id = ?2 AND used_ms IS NULL",
            params![now_ms(), plan_id.as_slice()],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(())
}

pub(crate) fn insert_stage(
    connection: &Connection,
    path: &Path,
    plan_id: &[u8; 16],
    volume_id: i64,
    stage_path: &StoredPath,
) -> Result<(), StoreError> {
    connection
        .execute(
            "INSERT OR IGNORE INTO stage (plan_id, volume_id, path) VALUES (?1, ?2, ?3)",
            params![plan_id.as_slice(), volume_id, stage_path.as_bytes()],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(())
}

pub(crate) fn upsert_volume(
    connection: &Connection,
    path: &Path,
    stable_key: &str,
    label: Option<&str>,
) -> Result<i64, StoreError> {
    connection
        .execute(
            "INSERT INTO volume (stable_key, label) VALUES (?1, ?2)
             ON CONFLICT(stable_key) DO UPDATE SET label = COALESCE(excluded.label, volume.label)",
            params![stable_key, label],
        )
        .map_err(|error| db_error(path, error))?;
    connection
        .query_row(
            "SELECT id FROM volume WHERE stable_key = ?1",
            params![stable_key],
            |row| row.get(0),
        )
        .map_err(|error| db_error(path, error))
}

fn plan_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PlanRow> {
    let id_bytes: Vec<u8> = row.get(0)?;
    let mut id = [0_u8; 16];
    if id_bytes.len() == 16 {
        id.copy_from_slice(&id_bytes);
    }
    Ok(PlanRow {
        id,
        kind: row.get(1)?,
        state: row.get(2)?,
        revision: row.get(3)?,
        created_ms: row.get(4)?,
        cataloged_ms: row.get(5)?,
        config_json: row.get(6)?,
        app_version: row.get(7)?,
    })
}

fn change_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PlanFileChange> {
    Ok(PlanFileChange {
        id: row.get(0)?,
        plan_id: row.get(1)?,
        operation_id: row.get(2)?,
        group_id: row.get(3)?,
        sequence: row.get(4)?,
        depends_on: row.get(5)?,
        kind: row.get(6)?,
        approval: row.get(7)?,
        state: row.get(8)?,
        old_path: row.get(9)?,
        new_path: row.get(10)?,
        old_file_id: row.get(11)?,
        old_size: row.get(12)?,
        old_mtime_ns: row.get(13)?,
        old_sha256: row.get(14)?,
        old_meta_json: row.get(15)?,
        new_file_id: row.get(16)?,
        new_size: row.get(17)?,
        new_mtime_ns: row.get(18)?,
        new_sha256: row.get(19)?,
        trash_path: row.get(20)?,
        keeper_path: row.get(21)?,
        clash_style: row.get(22)?,
        undo_state: row.get(23)?,
        undo_reason: row.get(24)?,
        undone_by: row.get(25)?,
        old_path_key: row.get(26)?,
        new_path_key: row.get(27)?,
        file_key: row.get(28)?,
        error_message: row.get(29)?,
    })
}

pub(crate) fn file_change(
    connection: &Connection,
    path: &Path,
    id: i64,
) -> Result<Option<PlanFileChange>, StoreError> {
    connection
        .query_row(
            "SELECT id, plan_id, operation_id, group_id, sequence, depends_on, kind, approval, state,
                    old_path, new_path, old_file_id, old_size, old_mtime_ns, old_sha256, old_meta_json,
                    new_file_id, new_size, new_mtime_ns, new_sha256, trash_path, keeper_path,
                    clash_style, undo_state, undo_reason, undone_by, old_path_key, new_path_key,
                    file_key, error_message
             FROM file_change WHERE id = ?1",
            params![id],
            change_from_row,
        )
        .optional()
        .map_err(|error| db_error(path, error))
}

pub(crate) fn later_changes_for_paths(
    connection: &Connection,
    path: &Path,
    after_id: i64,
    path_keys: &[i64],
) -> Result<Vec<PlanFileChange>, StoreError> {
    if path_keys.is_empty() {
        return Ok(Vec::new());
    }
    let mut statement = connection
        .prepare(
            "SELECT id, plan_id, operation_id, group_id, sequence, depends_on, kind, approval, state,
                    old_path, new_path, old_file_id, old_size, old_mtime_ns, old_sha256, old_meta_json,
                    new_file_id, new_size, new_mtime_ns, new_sha256, trash_path, keeper_path,
                    clash_style, undo_state, undo_reason, undone_by, old_path_key, new_path_key,
                    file_key, error_message
             FROM file_change
             WHERE id > ?1 AND state = ?2
             ORDER BY id",
        )
        .map_err(|error| db_error(path, error))?;
    let rows = statement
        .query_map(params![after_id, ChangeState::Done.code()], change_from_row)
        .map_err(|error| db_error(path, error))?;
    let mut changes = Vec::new();
    for row in rows {
        let change = row.map_err(|error| db_error(path, error))?;
        let hits = path_keys
            .iter()
            .any(|key| change.old_path_key == Some(*key) || change.new_path_key == Some(*key));
        if hits {
            changes.push(change);
        }
    }
    Ok(changes)
}

pub(crate) fn mark_undo_state(
    connection: &Connection,
    path: &Path,
    id: i64,
    undo_state: UndoState,
    undo_reason: Option<i64>,
    undone_by: Option<i64>,
) -> Result<(), StoreError> {
    connection
        .execute(
            "UPDATE file_change SET undo_state = ?1, undo_reason = ?2, undone_by = ?3 WHERE id = ?4",
            params![undo_state.code(), undo_reason, undone_by, id],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(())
}

/// Parse a 16-byte plan id from stored bytes.
#[must_use]
pub fn plan_id_from_bytes(bytes: &[u8]) -> Option<[u8; 16]> {
    if bytes.len() != 16 {
        return None;
    }
    let mut id = [0_u8; 16];
    id.copy_from_slice(bytes);
    Some(id)
}

/// Format a plan id as lowercase hex.
#[must_use]
pub fn plan_id_hex(id: &[u8; 16]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(32);
    for byte in id {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Parse a plan id from hex. Accepts 32 hex digits.
#[must_use]
pub fn parse_plan_id(text: &str) -> Option<[u8; 16]> {
    let text = text.trim();
    if text.len() != 32 {
        return None;
    }
    let mut id = [0_u8; 16];
    for (index, chunk) in text.as_bytes().chunks(2).enumerate() {
        let hex = std::str::from_utf8(chunk).ok()?;
        id[index] = u8::from_str_radix(hex, 16).ok()?;
    }
    Some(id)
}

/// Kind name for display and JSON.
#[must_use]
pub fn plan_kind_name(code: i64) -> &'static str {
    match PlanKind::from_code(code) {
        Some(PlanKind::Deduplicate) => "deduplicate",
        Some(PlanKind::Organize) => "organize",
        Some(PlanKind::Consolidate) => "consolidate",
        Some(PlanKind::PatchRestore) => "patch_restore",
        Some(PlanKind::Undo) => "undo",
        None => "unknown",
    }
}

/// State name for display and JSON.
#[must_use]
pub fn plan_state_name(code: i64) -> &'static str {
    match PlanState::from_code(code) {
        Some(PlanState::Draft) => "draft",
        Some(PlanState::Ready) => "ready",
        Some(PlanState::Committing) => "committing",
        Some(PlanState::Paused) => "paused",
        Some(PlanState::NeedsAttention) => "needs_attention",
        Some(PlanState::Committed) => "committed",
        Some(PlanState::Abandoned) => "abandoned",
        None => "unknown",
    }
}
