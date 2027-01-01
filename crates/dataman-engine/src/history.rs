//! Read-only `dataman history` and `dataman history show`.

use dataman_model::{ChangeKind, ChangeState, OperationCommand, OperationSource, OperationStatus};
use dataman_store::{OperationListFilter, Store};
use serde::Serialize;

use crate::devices::{finish_read_only_full, start_read_only};
use crate::error::EngineError;

/// Inputs for `history`.
#[derive(Debug, Clone)]
pub struct HistoryListRequest {
    /// Include read-only operations.
    pub all: bool,
    /// Command name filter.
    pub command: Option<String>,
    /// Path filter.
    pub path: Option<String>,
    /// Keep operations started at or after this Unix time in milliseconds.
    pub since_ms: Option<i64>,
    /// Front end that started the run.
    pub source: OperationSource,
    /// Application version stored with the operation.
    pub app_version: String,
}

/// Inputs for `history show`.
#[derive(Debug, Clone)]
pub struct HistoryShowRequest {
    /// Operation number.
    pub id: i64,
    /// Include file changes.
    pub files: bool,
    /// Keep only failed file changes.
    pub failed: bool,
    /// Front end that started the run.
    pub source: OperationSource,
    /// Application version stored with the operation.
    pub app_version: String,
}

/// Listed operations.
#[derive(Debug, Clone, Serialize)]
pub struct HistoryListReport {
    /// Operations, newest first.
    pub operations: Vec<HistoryLine>,
    /// Journal operation number of this listing, if recorded.
    pub operation_id: Option<i64>,
}

/// One history line.
#[derive(Debug, Clone, Serialize)]
pub struct HistoryLine {
    /// Operation number.
    pub id: i64,
    /// Command name.
    pub command: String,
    /// Front end.
    pub source: String,
    /// Status name.
    pub status: String,
    /// Start time in milliseconds.
    pub started_ms: i64,
    /// Finish time in milliseconds.
    pub finished_ms: Option<i64>,
    /// Files changed.
    pub files_changed: i64,
}

/// One operation in detail.
#[derive(Debug, Clone, Serialize)]
pub struct HistoryShowReport {
    /// Operation number.
    pub id: i64,
    /// Command name.
    pub command: String,
    /// Front end.
    pub source: String,
    /// Status name.
    pub status: String,
    /// Start time in milliseconds.
    pub started_ms: i64,
    /// Finish time in milliseconds.
    pub finished_ms: Option<i64>,
    /// Settings JSON.
    pub settings_json: String,
    /// Result JSON.
    pub result_json: Option<String>,
    /// Error message.
    pub error_message: Option<String>,
    /// Files seen.
    pub files_seen: i64,
    /// Files changed.
    pub files_changed: i64,
    /// Files skipped.
    pub files_skipped: i64,
    /// Files failed.
    pub files_failed: i64,
    /// True when per-file details were removed.
    pub details_removed: bool,
    /// File changes, when requested.
    pub files: Vec<HistoryFileChange>,
    /// How many carried-out files were undone.
    pub files_undone: i64,
    /// How many carried-out files can still be undone.
    pub files_undoable: i64,
    /// Journal operation number of this show, if recorded.
    pub operation_id: Option<i64>,
    /// Warnings, including the clone warning for patches without a keeper copy.
    pub warnings: Vec<String>,
}

/// One file change in history.
#[derive(Debug, Clone, Serialize)]
pub struct HistoryFileChange {
    /// Change kind name.
    pub kind: String,
    /// Change state name.
    pub state: String,
    /// Old path, if any.
    pub old_path: Option<String>,
    /// New path, if any.
    pub new_path: Option<String>,
    /// Undo state name.
    pub undo_state: String,
}

/// List operations and record this history run.
///
/// # Errors
///
/// Returns [`EngineError`] when the journal cannot be read or a filter is invalid.
pub fn list_history(
    store: &Store,
    request: HistoryListRequest,
) -> Result<HistoryListReport, EngineError> {
    let command = match request.command.as_deref() {
        Some(name) => Some(parse_command(name)?),
        None => None,
    };
    let settings = serde_json::json!({
        "all": request.all,
        "command": request.command,
        "path": request.path,
        "since_ms": request.since_ms,
    })
    .to_string();
    let operation_id = start_read_only(
        store,
        OperationCommand::History,
        request.source,
        &settings,
        &request.app_version,
    );
    let result = (|| {
        let reader = store.journal().reader()?;
        let rows = reader.list_operations(&OperationListFilter {
            include_read_only: request.all,
            command: command.map(OperationCommand::code),
            path: request.path.clone(),
            since_ms: request.since_ms,
        })?;
        Ok(HistoryListReport {
            operations: rows
                .into_iter()
                .filter(|row| Some(row.id) != operation_id)
                .map(|row| HistoryLine {
                    id: row.id,
                    command: command_name(row.command),
                    source: source_name(row.source),
                    status: status_name(row.status),
                    started_ms: row.started_ms,
                    finished_ms: row.finished_ms,
                    files_changed: row.files_changed,
                })
                .collect(),
            operation_id,
        })
    })();
    finish_history(store, operation_id, &result);
    result
}

/// Show one operation and record this history run.
///
/// # Errors
///
/// Returns [`EngineError::HistoryMissing`] when `id` is unknown.
pub fn show_history(
    store: &Store,
    request: HistoryShowRequest,
) -> Result<HistoryShowReport, EngineError> {
    let settings = serde_json::json!({
        "id": request.id,
        "files": request.files,
        "failed": request.failed,
    })
    .to_string();
    let operation_id = start_read_only(
        store,
        OperationCommand::History,
        request.source,
        &settings,
        &request.app_version,
    );
    let result = (|| {
        let reader = store.journal().reader()?;
        let detail = reader
            .operation_detail(request.id)?
            .ok_or(EngineError::HistoryMissing { id: request.id })?;
        let mut files = Vec::new();
        let mut files_undone = 0;
        let mut files_undoable = 0;
        let recorded = if let Some(plan_bytes) = detail.plan_id.as_deref()
            && let Some(plan_id) = dataman_store::plan_id_from_bytes(plan_bytes)
        {
            reader.plan_file_changes(&plan_id)?
        } else {
            Vec::new()
        };
        if recorded.is_empty() {
            for change in reader.file_changes_for_operation(request.id)? {
                if change.undo_state == dataman_model::UndoState::Undone.code() {
                    files_undone += 1;
                }
                if change.undo_state == dataman_model::UndoState::CanUndo.code() {
                    files_undoable += 1;
                }
                if request.files || request.failed {
                    if request.failed && change.state != ChangeState::Failed.code() {
                        continue;
                    }
                    files.push(HistoryFileChange {
                        kind: change_kind_name(change.kind),
                        state: change_state_name(change.state),
                        old_path: change
                            .old_path
                            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()),
                        new_path: change
                            .new_path
                            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()),
                        undo_state: undo_state_name(change.undo_state),
                    });
                }
            }
        } else {
            for change in recorded {
                if change.undo_state == dataman_model::UndoState::Undone.code() {
                    files_undone += 1;
                }
                if change.undo_state == dataman_model::UndoState::CanUndo.code() {
                    files_undoable += 1;
                }
                if request.files || request.failed {
                    if request.failed && change.state != ChangeState::Failed.code() {
                        continue;
                    }
                    files.push(HistoryFileChange {
                        kind: change_kind_name(change.kind),
                        state: change_state_name(change.state),
                        old_path: change
                            .old_path
                            .as_ref()
                            .map(|bytes| String::from_utf8_lossy(bytes).into_owned()),
                        new_path: change
                            .new_path
                            .as_ref()
                            .map(|bytes| String::from_utf8_lossy(bytes).into_owned()),
                        undo_state: undo_state_name(change.undo_state),
                    });
                }
            }
        }
        Ok(HistoryShowReport {
            id: detail.id,
            command: command_name(detail.command),
            source: source_name(detail.source),
            status: status_name(detail.status),
            started_ms: detail.started_ms,
            finished_ms: detail.finished_ms,
            settings_json: detail.settings_json,
            result_json: detail.result_json,
            error_message: detail.error_message,
            files_seen: detail.files_seen,
            files_changed: detail.files_changed,
            files_skipped: detail.files_skipped,
            files_failed: detail.files_failed,
            details_removed: detail.details_removed_ms.is_some(),
            files,
            files_undone,
            files_undoable,
            operation_id,
            warnings: patch_warnings(store),
        })
    })();
    finish_history(store, operation_id, &result);
    result
}

/// Record a rejected `history prune` and return [`EngineError::PruneUnavailable`].
///
/// # Errors
///
/// Always returns [`EngineError::PruneUnavailable`].
pub fn reject_prune(
    store: &Store,
    source: OperationSource,
    app_version: &str,
) -> Result<(), EngineError> {
    reject_unavailable(
        store,
        source,
        app_version,
        "prune",
        EngineError::PruneUnavailable,
    )
}

fn reject_unavailable(
    store: &Store,
    source: OperationSource,
    app_version: &str,
    action: &str,
    error: EngineError,
) -> Result<(), EngineError> {
    let settings = serde_json::json!({ "action": action }).to_string();
    let operation_id = start_read_only(
        store,
        OperationCommand::History,
        source,
        &settings,
        app_version,
    );
    finish_read_only_full(
        store,
        operation_id,
        OperationStatus::Failed,
        dataman_store::OperationProgress::default(),
        "{}".to_string(),
        Some(error.to_string()),
    );
    Err(error)
}

/// Parse `--since DATE` as Unix milliseconds. Accepts `YYYY-MM-DD`.
///
/// # Errors
///
/// Returns [`EngineError::BadDate`] when `text` is not a date.
pub fn parse_since(text: &str) -> Result<i64, EngineError> {
    let parts: Vec<&str> = text.split('-').collect();
    if parts.len() != 3 {
        return Err(EngineError::BadDate {
            value: text.to_string(),
        });
    }
    let year: i32 = parts[0].parse().map_err(|_| EngineError::BadDate {
        value: text.to_string(),
    })?;
    let month: u32 = parts[1].parse().map_err(|_| EngineError::BadDate {
        value: text.to_string(),
    })?;
    let day: u32 = parts[2].parse().map_err(|_| EngineError::BadDate {
        value: text.to_string(),
    })?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err(EngineError::BadDate {
            value: text.to_string(),
        });
    }
    let days = days_from_civil(year, month, day);
    Ok(days.saturating_mul(86_400_000))
}

fn finish_history<T>(store: &Store, operation_id: Option<i64>, result: &Result<T, EngineError>)
where
    T: Serialize,
{
    match result {
        Ok(report) => finish_read_only_full(
            store,
            operation_id,
            OperationStatus::Finished,
            dataman_store::OperationProgress::default(),
            serde_json::to_string(report).unwrap_or_else(|_| "{}".to_string()),
            None,
        ),
        Err(error) => finish_read_only_full(
            store,
            operation_id,
            OperationStatus::Failed,
            dataman_store::OperationProgress::default(),
            "{}".to_string(),
            Some(error.to_string()),
        ),
    }
}

fn parse_command(name: &str) -> Result<OperationCommand, EngineError> {
    let command = match name.to_ascii_lowercase().as_str() {
        "catalog" => OperationCommand::Catalog,
        "stats" => OperationCommand::Stats,
        "find" => OperationCommand::Find,
        "organize" => OperationCommand::Organize,
        "commit" => OperationCommand::Commit,
        "undo" => OperationCommand::Undo,
        "config" | "config_change" => OperationCommand::ConfigChange,
        "ffmpeg" | "ffmpeg_install" => OperationCommand::FfmpegInstall,
        "deduplicate" => OperationCommand::Deduplicate,
        "consolidate" => OperationCommand::Consolidate,
        "devices" => OperationCommand::Devices,
        "history" => OperationCommand::History,
        "patch" => OperationCommand::Patch,
        "scheme" => OperationCommand::Scheme,
        "secrets" => OperationCommand::Secrets,
        "mcp" => OperationCommand::Mcp,
        "doctor" => OperationCommand::Doctor,
        "logs" => OperationCommand::Logs,
        "plan" => OperationCommand::Plan,
        _ => {
            return Err(EngineError::BadCommand {
                name: name.to_string(),
            });
        }
    };
    Ok(command)
}

fn command_name(code: i64) -> String {
    match OperationCommand::from_code(code) {
        Some(command) => format!("{command:?}")
            .chars()
            .enumerate()
            .flat_map(|(index, ch)| {
                if ch.is_uppercase() && index > 0 {
                    vec!['_', ch.to_ascii_lowercase()]
                } else {
                    vec![ch.to_ascii_lowercase()]
                }
            })
            .collect(),
        None => format!("command_{code}"),
    }
}

fn source_name(code: i64) -> String {
    match OperationSource::from_code(code) {
        Some(OperationSource::Tui) => "tui".to_string(),
        Some(OperationSource::Cli) => "cli".to_string(),
        Some(OperationSource::Mcp) => "mcp".to_string(),
        None => format!("source_{code}"),
    }
}

fn status_name(code: i64) -> String {
    match OperationStatus::from_code(code) {
        Some(OperationStatus::Running) => "running".to_string(),
        Some(OperationStatus::Finished) => "finished".to_string(),
        Some(OperationStatus::FinishedWithSkips) => "finished_with_skips".to_string(),
        Some(OperationStatus::Cancelled) => "cancelled".to_string(),
        Some(OperationStatus::Interrupted) => "interrupted".to_string(),
        Some(OperationStatus::Failed) => "failed".to_string(),
        None => format!("status_{code}"),
    }
}

fn change_kind_name(code: i64) -> String {
    match ChangeKind::from_code(code) {
        Some(kind) => format!("{kind:?}").to_ascii_lowercase(),
        None => format!("kind_{code}"),
    }
}

fn undo_state_name(code: i64) -> String {
    match dataman_model::UndoState::from_code(code) {
        Some(dataman_model::UndoState::NotCarriedOut) => "not_carried_out".to_string(),
        Some(dataman_model::UndoState::CanUndo) => "can_undo".to_string(),
        Some(dataman_model::UndoState::Undone) => "undone".to_string(),
        Some(dataman_model::UndoState::Conflict) => "conflict".to_string(),
        Some(dataman_model::UndoState::CannotUndo) => "cannot_undo".to_string(),
        None => format!("undo_{code}"),
    }
}

fn change_state_name(code: i64) -> String {
    match ChangeState::from_code(code) {
        Some(state) => format!("{state:?}").to_ascii_lowercase(),
        None => format!("state_{code}"),
    }
}

fn patch_warnings(store: &Store) -> Vec<String> {
    let Ok(reader) = store.journal().reader() else {
        return Vec::new();
    };
    let Ok(rows) = reader.list_patches() else {
        return Vec::new();
    };
    let mut warnings = Vec::new();
    for row in rows {
        if row.keeper_clone.is_none() {
            warnings.push(format!(
                "{}: {}",
                row.patch_path.to_display_string(),
                crate::patch::CLONE_WARNING
            ));
        }
    }
    warnings
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let mut year = i64::from(year);
    let month = i64::from(month);
    let day = i64::from(day);
    year -= i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
