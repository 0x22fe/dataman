//! `journal.db`: operations, plans, file changes, backups and recovery.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle};

use dataman_model::{
    Approval, ChangeKind, ChangeState, McpAccess, OperationCommand, OperationSource,
    OperationStatus, PlanKind, PlanState, StoredPath, UndoState,
};

use crate::journal_patch::{self, PatchInsert, PatchRow};
use crate::journal_plan::{
    self, ApprovalInsert, ApprovalRow, FileChangeDone, FileChangeDraft, FileChangeRetarget,
    FileChangeStart, PlanFileChange, PlanGroupInsert, PlanGroupRow, PlanRow,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::StoreError;
use crate::keys::{file_key, path_key};
use crate::process::{ProcessIdentity, current_process, process_is_alive};
use crate::sqlite::{
    DatabaseKind, JOURNAL_SCHEMA_VERSION, backup_to, database_file_exists, db_error,
    ensure_fresh_schema, now_ms, open_connection, open_reader, quick_check_ok, set_private_file,
    set_user_version, sqlite_version, sqlite_version_ok, user_version,
};

/// Journal schema SQL.
pub const JOURNAL_SCHEMA_SQL: &str = include_str!("../sql/journal.sql");
/// How many journal backups to keep.
pub const JOURNAL_BACKUP_KEEP: usize = 5;
/// Bounded writer queue.
pub const JOURNAL_QUEUE_CAPACITY: usize = 1024;
/// Progress updates are written at most this often.
pub const OPERATION_UPDATE_INTERVAL_MS: i64 = 5_000;

/// Start of one recorded operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationStart {
    /// Command that is running.
    pub command: OperationCommand,
    /// Front end that started it.
    pub source: OperationSource,
    /// MCP access level, when the source is MCP.
    pub mcp_access: Option<McpAccess>,
    /// Parent operation, if any.
    pub parent_id: Option<i64>,
    /// Interrupted run this one continues.
    pub resumes_id: Option<i64>,
    /// Operation this one undoes.
    pub undoes_id: Option<i64>,
    /// Plan this operation belongs to.
    pub plan_id: Option<[u8; 16]>,
    /// Settings with secrets removed.
    pub settings_json: String,
    /// Application version.
    pub app_version: String,
}

/// Progress counters for a running operation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OperationProgress {
    /// Files seen.
    pub files_seen: i64,
    /// Files changed.
    pub files_changed: i64,
    /// Files skipped.
    pub files_skipped: i64,
    /// Files failed.
    pub files_failed: i64,
    /// Bytes read.
    pub bytes_read: i64,
    /// Bytes changed.
    pub bytes_changed: i64,
    /// Bytes freed.
    pub bytes_freed: i64,
}

/// End of one recorded operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationFinish {
    /// Final status.
    pub status: OperationStatus,
    /// Final counters.
    pub progress: OperationProgress,
    /// Command-specific totals.
    pub result_json: Option<String>,
    /// Previous settings, for a config change.
    pub previous_json: Option<String>,
    /// Error code, if any.
    pub error_code: Option<i64>,
    /// Error message, if any.
    pub error_message: Option<String>,
    /// Active working time, without pauses.
    pub active_ms: Option<i64>,
}

/// One stored operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationRow {
    /// History number.
    pub id: i64,
    /// Command.
    pub command: i64,
    /// Source.
    pub source: i64,
    /// Status.
    pub status: i64,
    /// Process id.
    pub process_id: i64,
    /// Process start time.
    pub process_start_ms: i64,
    /// Start time.
    pub started_ms: i64,
    /// Last update.
    pub updated_ms: i64,
    /// Finish time.
    pub finished_ms: Option<i64>,
    /// Files changed.
    pub files_changed: i64,
    /// Settings JSON.
    pub settings_json: String,
}

/// Filters for listing operations.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OperationListFilter {
    /// Include read-only commands.
    pub include_read_only: bool,
    /// Restrict to one command code.
    pub command: Option<i64>,
    /// Restrict to operations whose settings or file changes mention this path.
    pub path: Option<String>,
    /// Keep operations that started at or after this Unix time in milliseconds.
    pub since_ms: Option<i64>,
}

/// Full operation row for `history show`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationDetail {
    /// History number.
    pub id: i64,
    /// Command code.
    pub command: i64,
    /// Source code.
    pub source: i64,
    /// Status code.
    pub status: i64,
    /// Start time.
    pub started_ms: i64,
    /// Finish time.
    pub finished_ms: Option<i64>,
    /// Active working time.
    pub active_ms: Option<i64>,
    /// Files seen.
    pub files_seen: i64,
    /// Files changed.
    pub files_changed: i64,
    /// Files skipped.
    pub files_skipped: i64,
    /// Files failed.
    pub files_failed: i64,
    /// Bytes read.
    pub bytes_read: i64,
    /// Settings JSON.
    pub settings_json: String,
    /// Result JSON.
    pub result_json: Option<String>,
    /// Error message.
    pub error_message: Option<String>,
    /// When per-file details were removed.
    pub details_removed_ms: Option<i64>,
    /// Plan this operation belongs to, if any.
    pub plan_id: Option<Vec<u8>>,
    /// Operation this one undoes, if any.
    pub undoes_id: Option<i64>,
}

/// Insert a plan so file changes can reference it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanInsert {
    /// 16-byte plan id.
    pub id: [u8; 16],
    /// Plan kind.
    pub kind: PlanKind,
    /// Plan state.
    pub state: PlanState,
    /// Revision.
    pub revision: i64,
    /// Catalog age.
    pub cataloged_ms: i64,
    /// Config snapshot.
    pub config_json: String,
    /// Application version.
    pub app_version: String,
}

/// One file or folder change linked to a plan and, once carried out, an operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChangeInsert {
    /// Plan that owns the change.
    pub plan_id: [u8; 16],
    /// Operation that carried it out, empty while planned.
    pub operation_id: Option<i64>,
    /// Sequence within the plan.
    pub sequence: i64,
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
    /// Volume stable key for the file key, if known.
    pub volume_stable_key: Option<String>,
    /// File identity bytes, if known.
    pub file_id: Option<Vec<u8>>,
}

/// Stored file change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChangeRow {
    /// Row id.
    pub id: i64,
    /// Plan id.
    pub plan_id: Vec<u8>,
    /// Operation id.
    pub operation_id: Option<i64>,
    /// Sequence.
    pub sequence: i64,
    /// Kind.
    pub kind: i64,
    /// State.
    pub state: i64,
    /// Old path bytes.
    pub old_path: Option<Vec<u8>>,
    /// New path bytes.
    pub new_path: Option<Vec<u8>>,
    /// Undo state.
    pub undo_state: i64,
}

/// Result of opening a journal that may have been damaged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalOpen {
    /// Damaged file that was kept, if any.
    pub damaged_kept: Option<PathBuf>,
    /// Backup that was restored, if any.
    pub restored_from: Option<PathBuf>,
    /// True when file-changing writes must stop.
    pub changes_blocked: bool,
    /// True when a restored journal still needs a disk comparison.
    pub needs_disk_comparison: bool,
}

enum JournalMsg {
    Start {
        start: OperationStart,
        process: ProcessIdentity,
        reply: mpsc::Sender<Result<i64, StoreError>>,
    },
    Update {
        id: i64,
        progress: OperationProgress,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    Finish {
        id: i64,
        finish: OperationFinish,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    InsertPlan {
        plan: PlanInsert,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    InsertFileChange {
        change: FileChangeInsert,
        reply: mpsc::Sender<Result<i64, StoreError>>,
    },
    Backup {
        reply: mpsc::Sender<Result<PathBuf, StoreError>>,
    },
    Recover {
        reply: mpsc::Sender<Result<u64, StoreError>>,
    },
    SaveWizard {
        command: i64,
        step: i64,
        answers_json: String,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    ClearWizard {
        command: i64,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    UpdatePlanState {
        id: [u8; 16],
        state: PlanState,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    BumpPlanRevision {
        id: [u8; 16],
        reply: mpsc::Sender<Result<i64, StoreError>>,
    },
    InsertPlanGroup {
        group: PlanGroupInsert,
        reply: mpsc::Sender<Result<i64, StoreError>>,
    },
    InsertFileChangeDraft {
        change: FileChangeDraft,
        reply: mpsc::Sender<Result<i64, StoreError>>,
    },
    RetargetFileChanges {
        changes: Vec<FileChangeRetarget>,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    MarkChangeStarted {
        start: FileChangeStart,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    MarkChangeFinished {
        done: FileChangeDone,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    SetChangeApproval {
        id: i64,
        approval: Approval,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    InsertApproval {
        approval: ApprovalInsert,
        reply: mpsc::Sender<Result<i64, StoreError>>,
    },
    MarkApprovalUsed {
        id: i64,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    CancelApprovals {
        plan_id: [u8; 16],
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    MarkUndoState {
        id: i64,
        undo_state: UndoState,
        undo_reason: Option<i64>,
        undone_by: Option<i64>,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    UpsertVolume {
        stable_key: String,
        label: Option<String>,
        reply: mpsc::Sender<Result<i64, StoreError>>,
    },
    InsertStage {
        plan_id: [u8; 16],
        volume_id: i64,
        path: StoredPath,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    UpsertPatch {
        patch: PatchInsert,
        reply: mpsc::Sender<Result<i64, StoreError>>,
    },
    DeletePatch {
        patch_path: StoredPath,
        reply: mpsc::Sender<Result<(), StoreError>>,
    },
    Shutdown,
}

/// Unfinished wizard answers saved for resume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WizardRow {
    /// Wizard command code.
    pub command: i64,
    /// Current step.
    pub step: i64,
    /// Answers as JSON.
    pub answers_json: String,
    /// Last update time in milliseconds.
    pub updated_ms: i64,
}

/// Open journal database.
pub struct JournalDb {
    path: PathBuf,
    writer: SyncSender<JournalMsg>,
    join: Option<JoinHandle<()>>,
    changes_blocked: bool,
    needs_disk_comparison: bool,
    damaged_kept: Option<PathBuf>,
    restored_from: Option<PathBuf>,
}

impl JournalDb {
    /// Create or open `journal.db`. A damaged file is kept and the last backup is restored.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the journal cannot be opened even after recovery.
    pub fn open(
        path: impl Into<PathBuf>,
        backups_dir: impl Into<PathBuf>,
    ) -> Result<Self, StoreError> {
        let path = path.into();
        let backups_dir = backups_dir.into();
        fs::create_dir_all(&backups_dir).map_err(|source| StoreError::Io {
            path: backups_dir.clone(),
            source,
        })?;

        let mut damaged_kept = None;
        let mut restored_from = None;
        let mut changes_blocked = false;
        let mut needs_disk_comparison = false;

        if database_file_exists(&path) {
            match inspect_journal(&path) {
                Ok(()) => {}
                Err(_) => {
                    let kept = preserve_damaged(&path, &backups_dir)?;
                    damaged_kept = Some(kept);
                    if let Some(backup) = latest_backup(&backups_dir)? {
                        fs::copy(&backup, &path).map_err(|source| StoreError::Io {
                            path: path.clone(),
                            source,
                        })?;
                        set_private_file(&path)?;
                        restored_from = Some(backup);
                        needs_disk_comparison = true;
                        changes_blocked = true;
                    } else {
                        // Recreate an empty journal so read-only commands can still start,
                        // but refuse every change.
                        let _ = fs::remove_file(&path);
                        changes_blocked = true;
                    }
                }
            }
        }

        let connection = open_connection(&path, DatabaseKind::Journal)?;
        let version = sqlite_version(&connection, &path)?;
        if !sqlite_version_ok(&version) {
            return Err(StoreError::Database {
                path: path.clone(),
                message: format!(
                    "SQLite {version} is older than {}",
                    crate::sqlite::MIN_SQLITE_VERSION
                ),
            });
        }
        if !quick_check_ok(&connection) {
            return Err(StoreError::Database {
                path: path.clone(),
                message: "journal failed quick_check after recovery".to_string(),
            });
        }
        migrate_journal(&connection, &path, &backups_dir)?;
        drop(connection);

        let (tx, rx) = mpsc::sync_channel(JOURNAL_QUEUE_CAPACITY);
        let writer_path = path.clone();
        let writer_backups = backups_dir.clone();
        let join = thread::Builder::new()
            .name("dataman-journal-writer".to_string())
            .spawn(move || journal_writer_loop(writer_path, writer_backups, rx))
            .map_err(|source| StoreError::Io {
                path: path.clone(),
                source,
            })?;

        let db = Self {
            path,
            writer: tx,
            join: Some(join),
            changes_blocked,
            needs_disk_comparison,
            damaged_kept,
            restored_from,
        };
        db.recover_interrupted()?;
        Ok(db)
    }

    /// Database path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Health after open.
    #[must_use]
    pub fn open_status(&self) -> JournalOpen {
        JournalOpen {
            damaged_kept: self.damaged_kept.clone(),
            restored_from: self.restored_from.clone(),
            changes_blocked: self.changes_blocked,
            needs_disk_comparison: self.needs_disk_comparison,
        }
    }

    /// True when file-changing writes are allowed.
    #[must_use]
    pub fn changes_allowed(&self) -> bool {
        !self.changes_blocked
    }

    /// Record an operation as running. Fails when the journal cannot save the row.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::OperationNotRecorded`] or a database error.
    pub fn start_operation(&self, start: OperationStart) -> Result<i64, StoreError> {
        with_journal_write(|| {
            let (reply_tx, reply_rx) = mpsc::channel();
            self.writer
                .send(JournalMsg::Start {
                    start,
                    process: current_process(),
                    reply: reply_tx,
                })
                .map_err(|_| StoreError::WriterStopped)?;
            reply_rx.recv().map_err(|_| StoreError::WriterStopped)?
        })
    }

    /// Update a running operation. Callers should do this at most every 5 seconds.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the update cannot be saved.
    pub fn update_operation(&self, id: i64, progress: OperationProgress) -> Result<(), StoreError> {
        with_journal_write(|| {
            let (reply_tx, reply_rx) = mpsc::channel();
            self.writer
                .send(JournalMsg::Update {
                    id,
                    progress,
                    reply: reply_tx,
                })
                .map_err(|_| StoreError::WriterStopped)?;
            reply_rx.recv().map_err(|_| StoreError::WriterStopped)?
        })
    }

    /// Finish an operation. Backs up the journal when files were changed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the row cannot be saved.
    pub fn finish_operation(&self, id: i64, finish: OperationFinish) -> Result<(), StoreError> {
        with_journal_write(|| {
            let (reply_tx, reply_rx) = mpsc::channel();
            self.writer
                .send(JournalMsg::Finish {
                    id,
                    finish,
                    reply: reply_tx,
                })
                .map_err(|_| StoreError::WriterStopped)?;
            reply_rx.recv().map_err(|_| StoreError::WriterStopped)?
        })
    }

    /// Insert a plan row.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn insert_plan(&self, plan: PlanInsert) -> Result<(), StoreError> {
        self.require_changes()?;
        with_journal_write(|| {
            let (reply_tx, reply_rx) = mpsc::channel();
            self.writer
                .send(JournalMsg::InsertPlan {
                    plan,
                    reply: reply_tx,
                })
                .map_err(|_| StoreError::WriterStopped)?;
            reply_rx.recv().map_err(|_| StoreError::WriterStopped)?
        })
    }

    /// Insert one file change linked to a plan and optionally an operation.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn insert_file_change(&self, change: FileChangeInsert) -> Result<i64, StoreError> {
        self.require_changes()?;
        with_journal_write(|| {
            let (reply_tx, reply_rx) = mpsc::channel();
            self.writer
                .send(JournalMsg::InsertFileChange {
                    change,
                    reply: reply_tx,
                })
                .map_err(|_| StoreError::WriterStopped)?;
            reply_rx.recv().map_err(|_| StoreError::WriterStopped)?
        })
    }

    /// Back up the journal now.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the backup cannot be written.
    pub fn backup(&self) -> Result<PathBuf, StoreError> {
        with_journal_write(|| {
            let (reply_tx, reply_rx) = mpsc::channel();
            self.writer
                .send(JournalMsg::Backup { reply: reply_tx })
                .map_err(|_| StoreError::WriterStopped)?;
            reply_rx.recv().map_err(|_| StoreError::WriterStopped)?
        })
    }

    /// Save unfinished wizard answers for `command`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the row cannot be saved.
    pub fn save_wizard(
        &self,
        command: i64,
        step: i64,
        answers_json: String,
    ) -> Result<(), StoreError> {
        with_journal_write(|| {
            let (reply_tx, reply_rx) = mpsc::channel();
            self.writer
                .send(JournalMsg::SaveWizard {
                    command,
                    step,
                    answers_json,
                    reply: reply_tx,
                })
                .map_err(|_| StoreError::WriterStopped)?;
            reply_rx.recv().map_err(|_| StoreError::WriterStopped)?
        })
    }

    /// Drop saved wizard answers for `command`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the row cannot be deleted.
    pub fn clear_wizard(&self, command: i64) -> Result<(), StoreError> {
        with_journal_write(|| {
            let (reply_tx, reply_rx) = mpsc::channel();
            self.writer
                .send(JournalMsg::ClearWizard {
                    command,
                    reply: reply_tx,
                })
                .map_err(|_| StoreError::WriterStopped)?;
            reply_rx.recv().map_err(|_| StoreError::WriterStopped)?
        })
    }

    /// Update a plan's state.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn update_plan_state(&self, id: [u8; 16], state: PlanState) -> Result<(), StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::UpdatePlanState { id, state, reply })
    }

    /// Bump a plan revision after an edit and mark unused approvals used.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn bump_plan_revision(&self, id: [u8; 16]) -> Result<i64, StoreError> {
        self.require_changes()?;
        self.cancel_approvals(id)?;
        self.plan_call(|reply| JournalMsg::BumpPlanRevision { id, reply })
    }

    /// Insert a plan group.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn insert_plan_group(&self, group: PlanGroupInsert) -> Result<i64, StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::InsertPlanGroup { group, reply })
    }

    /// Insert a fully described file change.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn insert_file_change_draft(&self, change: FileChangeDraft) -> Result<i64, StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::InsertFileChangeDraft { change, reply })
    }

    /// Point copied plan rows at new paths and refresh their disk snapshots.
    ///
    /// Crash tests copy a prepared home, then call this so the journal matches
    /// the new tree. The updates share one transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn retarget_file_changes(
        &self,
        changes: Vec<FileChangeRetarget>,
    ) -> Result<(), StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::RetargetFileChanges { changes, reply })
    }

    /// Save old state and mark a change started. The journal is flushed first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn mark_change_started(&self, start: FileChangeStart) -> Result<(), StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::MarkChangeStarted { start, reply })
    }

    /// Save new state and mark a change finished.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn mark_change_finished(&self, done: FileChangeDone) -> Result<(), StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::MarkChangeFinished { done, reply })
    }

    /// Set one change's approval flag.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn set_change_approval(&self, id: i64, approval: Approval) -> Result<(), StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::SetChangeApproval {
            id,
            approval,
            reply,
        })
    }

    /// Store an approval of the exact plan digest.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn insert_approval(&self, approval: ApprovalInsert) -> Result<i64, StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::InsertApproval { approval, reply })
    }

    /// Mark an approval as used by a commit.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn mark_approval_used(&self, id: i64) -> Result<(), StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::MarkApprovalUsed { id, reply })
    }

    /// Cancel unused approvals for a plan.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn cancel_approvals(&self, plan_id: [u8; 16]) -> Result<(), StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::CancelApprovals { plan_id, reply })
    }

    /// Record the undo state of one carried-out change.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn mark_undo_state(
        &self,
        id: i64,
        undo_state: UndoState,
        undo_reason: Option<i64>,
        undone_by: Option<i64>,
    ) -> Result<(), StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::MarkUndoState {
            id,
            undo_state,
            undo_reason,
            undone_by,
            reply,
        })
    }

    /// Insert or update a volume row.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn upsert_volume(
        &self,
        stable_key: String,
        label: Option<String>,
    ) -> Result<i64, StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::UpsertVolume {
            stable_key,
            label,
            reply,
        })
    }

    /// Record a staging folder so it is never forgotten.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn insert_stage(
        &self,
        plan_id: [u8; 16],
        volume_id: i64,
        path: StoredPath,
    ) -> Result<(), StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::InsertStage {
            plan_id,
            volume_id,
            path,
            reply,
        })
    }

    /// Insert or replace a patch row.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn upsert_patch(&self, patch: PatchInsert) -> Result<i64, StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::UpsertPatch { patch, reply })
    }

    /// Drop a patch row after restore or when the patch file is gone.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::JournalReadOnly`] when changes are blocked.
    pub fn delete_patch(&self, patch_path: StoredPath) -> Result<(), StoreError> {
        self.require_changes()?;
        self.plan_call(|reply| JournalMsg::DeletePatch { patch_path, reply })
    }

    fn plan_call<T>(
        &self,
        build: impl FnOnce(mpsc::Sender<Result<T, StoreError>>) -> JournalMsg,
    ) -> Result<T, StoreError> {
        with_journal_write(|| {
            let (reply_tx, reply_rx) = mpsc::channel();
            self.writer
                .send(build(reply_tx))
                .map_err(|_| StoreError::WriterStopped)?;
            reply_rx.recv().map_err(|_| StoreError::WriterStopped)?
        })
    }

    /// Mark running operations whose process is gone as interrupted.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the update fails.
    pub fn recover_interrupted(&self) -> Result<u64, StoreError> {
        with_journal_write(|| {
            let (reply_tx, reply_rx) = mpsc::channel();
            self.writer
                .send(JournalMsg::Recover { reply: reply_tx })
                .map_err(|_| StoreError::WriterStopped)?;
            reply_rx.recv().map_err(|_| StoreError::WriterStopped)?
        })
    }

    /// Open a separate reader connection.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the reader cannot open.
    pub fn reader(&self) -> Result<JournalReader, StoreError> {
        Ok(JournalReader {
            path: self.path.clone(),
            connection: open_reader(&self.path, DatabaseKind::Journal)?,
        })
    }

    fn require_changes(&self) -> Result<(), StoreError> {
        if self.changes_blocked {
            Err(StoreError::JournalReadOnly {
                path: self.path.clone(),
                reason: "changes are stopped until the restored journal is compared with the disk"
                    .to_string(),
            })
        } else {
            Ok(())
        }
    }
}

impl Drop for JournalDb {
    fn drop(&mut self) {
        let _ = self.writer.send(JournalMsg::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// Read-only journal connection.
pub struct JournalReader {
    path: PathBuf,
    connection: Connection,
}

impl JournalReader {
    /// Load one operation.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn operation(&self, id: i64) -> Result<Option<OperationRow>, StoreError> {
        self.connection
            .query_row(
                "SELECT id, command, source, status, process_id, process_start_ms,
                        started_ms, updated_ms, finished_ms, files_changed, settings_json
                 FROM operation WHERE id = ?1",
                params![id],
                |row| {
                    Ok(OperationRow {
                        id: row.get(0)?,
                        command: row.get(1)?,
                        source: row.get(2)?,
                        status: row.get(3)?,
                        process_id: row.get(4)?,
                        process_start_ms: row.get(5)?,
                        started_ms: row.get(6)?,
                        updated_ms: row.get(7)?,
                        finished_ms: row.get(8)?,
                        files_changed: row.get(9)?,
                        settings_json: row.get(10)?,
                    })
                },
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
    }

    /// File changes linked to `operation_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn file_changes_for_operation(
        &self,
        operation_id: i64,
    ) -> Result<Vec<FileChangeRow>, StoreError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT id, plan_id, operation_id, sequence, kind, state, old_path, new_path, undo_state
                 FROM file_change WHERE operation_id = ?1 ORDER BY sequence",
            )
            .map_err(|error| db_error(&self.path, error))?;
        let rows = statement
            .query_map(params![operation_id], |row| {
                Ok(FileChangeRow {
                    id: row.get(0)?,
                    plan_id: row.get(1)?,
                    operation_id: row.get(2)?,
                    sequence: row.get(3)?,
                    kind: row.get(4)?,
                    state: row.get(5)?,
                    old_path: row.get(6)?,
                    new_path: row.get(7)?,
                    undo_state: row.get(8)?,
                })
            })
            .map_err(|error| db_error(&self.path, error))?;
        let mut changes = Vec::new();
        for row in rows {
            changes.push(row.map_err(|error| db_error(&self.path, error))?);
        }
        Ok(changes)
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

    /// Saved wizard answers for `command`, if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn wizard(&self, command: i64) -> Result<Option<WizardRow>, StoreError> {
        self.connection
            .query_row(
                "SELECT command, step, answers_json, updated_ms FROM wizard
                 WHERE command = ?1 ORDER BY id DESC LIMIT 1",
                params![command],
                |row| {
                    Ok(WizardRow {
                        command: row.get(0)?,
                        step: row.get(1)?,
                        answers_json: row.get(2)?,
                        updated_ms: row.get(3)?,
                    })
                },
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
    }

    /// Latest interrupted operation for `command`, if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn latest_interrupted(
        &self,
        command: dataman_model::OperationCommand,
    ) -> Result<Option<i64>, StoreError> {
        self.connection
            .query_row(
                "SELECT id FROM operation WHERE command = ?1 AND status = ?2 ORDER BY id DESC LIMIT 1",
                params![
                    command.code(),
                    dataman_model::OperationStatus::Interrupted.code()
                ],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
    }

    /// Operations newest first, after `filter`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn list_operations(
        &self,
        filter: &OperationListFilter,
    ) -> Result<Vec<OperationDetail>, StoreError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT id, command, source, status, started_ms, finished_ms, active_ms,
                        files_seen, files_changed, files_skipped, files_failed, bytes_read,
                        settings_json, result_json, error_message, details_removed_ms,
                        plan_id, undoes_id
                 FROM operation
                 ORDER BY id DESC",
            )
            .map_err(|error| db_error(&self.path, error))?;
        let rows = statement
            .query_map([], operation_detail_from_row)
            .map_err(|error| db_error(&self.path, error))?;
        let mut operations = Vec::new();
        for row in rows {
            let detail = row.map_err(|error| db_error(&self.path, error))?;
            if !filter.include_read_only && is_read_only_command(detail.command) {
                continue;
            }
            if filter
                .command
                .is_some_and(|command| command != detail.command)
            {
                continue;
            }
            if filter
                .since_ms
                .is_some_and(|since| detail.started_ms < since)
            {
                continue;
            }
            if let Some(path) = &filter.path
                && !self.operation_mentions_path(&detail, path)?
            {
                continue;
            }
            operations.push(detail);
        }
        Ok(operations)
    }

    /// Load one operation with totals and errors.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn operation_detail(&self, id: i64) -> Result<Option<OperationDetail>, StoreError> {
        self.connection
            .query_row(
                "SELECT id, command, source, status, started_ms, finished_ms, active_ms,
                        files_seen, files_changed, files_skipped, files_failed, bytes_read,
                        settings_json, result_json, error_message, details_removed_ms,
                        plan_id, undoes_id
                 FROM operation WHERE id = ?1",
                params![id],
                operation_detail_from_row,
            )
            .optional()
            .map_err(|error| db_error(&self.path, error))
    }

    fn operation_mentions_path(
        &self,
        detail: &OperationDetail,
        path: &str,
    ) -> Result<bool, StoreError> {
        if detail.settings_json.contains(path) {
            return Ok(true);
        }
        if detail
            .result_json
            .as_ref()
            .is_some_and(|json| json.contains(path))
        {
            return Ok(true);
        }
        let changes = self.file_changes_for_operation(detail.id)?;
        Ok(changes.iter().any(|change| {
            change
                .old_path
                .as_ref()
                .is_some_and(|bytes| String::from_utf8_lossy(bytes).contains(path))
                || change
                    .new_path
                    .as_ref()
                    .is_some_and(|bytes| String::from_utf8_lossy(bytes).contains(path))
        }))
    }

    /// Count operations.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn operation_count(&self) -> Result<i64, StoreError> {
        self.connection
            .query_row("SELECT COUNT(*) FROM operation", [], |row| row.get(0))
            .map_err(|error| db_error(&self.path, error))
    }

    /// Load one plan.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn plan(&self, id: &[u8; 16]) -> Result<Option<PlanRow>, StoreError> {
        journal_plan::load_plan(&self.connection, &self.path, id)
    }

    /// Every plan, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn list_plans(&self) -> Result<Vec<PlanRow>, StoreError> {
        journal_plan::list_plans(&self.connection, &self.path)
    }

    /// Plans that still need review, commit or recovery.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn unfinished_plans(&self) -> Result<Vec<PlanRow>, StoreError> {
        journal_plan::unfinished_plans(&self.connection, &self.path)
    }

    /// Groups for one plan.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn plan_groups(&self, plan_id: &[u8; 16]) -> Result<Vec<PlanGroupRow>, StoreError> {
        journal_plan::plan_groups(&self.connection, &self.path, plan_id)
    }

    /// File changes for one plan, in sequence order.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn plan_file_changes(&self, plan_id: &[u8; 16]) -> Result<Vec<PlanFileChange>, StoreError> {
        journal_plan::plan_file_changes(&self.connection, &self.path, plan_id)
    }

    /// Started or needs-attention changes for crash recovery.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn open_file_changes(&self, plan_id: &[u8; 16]) -> Result<Vec<PlanFileChange>, StoreError> {
        journal_plan::open_file_changes(&self.connection, &self.path, plan_id)
    }

    /// Latest approval for a plan.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn latest_approval(&self, plan_id: &[u8; 16]) -> Result<Option<ApprovalRow>, StoreError> {
        journal_plan::latest_approval(&self.connection, &self.path, plan_id)
    }

    /// One file change by row id.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn file_change(&self, id: i64) -> Result<Option<PlanFileChange>, StoreError> {
        journal_plan::file_change(&self.connection, &self.path, id)
    }

    /// Later carried-out changes that touch the same paths.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn later_changes_for_paths(
        &self,
        after_id: i64,
        path_keys: &[i64],
    ) -> Result<Vec<PlanFileChange>, StoreError> {
        journal_plan::later_changes_for_paths(&self.connection, &self.path, after_id, path_keys)
    }

    /// File changes that belong to `plan_id` and were carried out.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn done_file_changes(&self, plan_id: &[u8; 16]) -> Result<Vec<PlanFileChange>, StoreError> {
        Ok(
            journal_plan::plan_file_changes(&self.connection, &self.path, plan_id)?
                .into_iter()
                .filter(|change| change.state == ChangeState::Done.code())
                .collect(),
        )
    }

    /// Operations that belong to `plan_id`, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn operations_for_plan(&self, plan_id: &[u8; 16]) -> Result<Vec<i64>, StoreError> {
        let mut statement = self
            .connection
            .prepare("SELECT id FROM operation WHERE plan_id = ?1 ORDER BY id")
            .map_err(|error| db_error(&self.path, error))?;
        let rows = statement
            .query_map(params![plan_id.as_slice()], |row| row.get(0))
            .map_err(|error| db_error(&self.path, error))?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(row.map_err(|error| db_error(&self.path, error))?);
        }
        Ok(ids)
    }

    /// Every stored patch.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn list_patches(&self) -> Result<Vec<PatchRow>, StoreError> {
        journal_patch::list_patches(&self.connection, &self.path)
    }

    /// Patches that depend on `keeper_path`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn patches_for_keeper(
        &self,
        keeper_path: &StoredPath,
    ) -> Result<Vec<PatchRow>, StoreError> {
        journal_patch::patches_for_keeper(&self.connection, &self.path, keeper_path)
    }

    /// One patch by path.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn patch_by_path(&self, patch_path: &StoredPath) -> Result<Option<PatchRow>, StoreError> {
        journal_patch::patch_by_path(&self.connection, &self.path, patch_path)
    }

    /// Every file-change row, for a disk comparison after journal restore.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the query fails.
    pub fn all_file_changes(&self) -> Result<Vec<FileChangeRow>, StoreError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT id, plan_id, operation_id, sequence, kind, state, old_path, new_path, undo_state
                 FROM file_change ORDER BY id",
            )
            .map_err(|error| db_error(&self.path, error))?;
        let rows = statement
            .query_map([], |row| {
                Ok(FileChangeRow {
                    id: row.get(0)?,
                    plan_id: row.get(1)?,
                    operation_id: row.get(2)?,
                    sequence: row.get(3)?,
                    kind: row.get(4)?,
                    state: row.get(5)?,
                    old_path: row.get(6)?,
                    new_path: row.get(7)?,
                    undo_state: row.get(8)?,
                })
            })
            .map_err(|error| db_error(&self.path, error))?;
        let mut changes = Vec::new();
        for row in rows {
            changes.push(row.map_err(|error| db_error(&self.path, error))?);
        }
        Ok(changes)
    }
}

fn operation_detail_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<OperationDetail> {
    Ok(OperationDetail {
        id: row.get(0)?,
        command: row.get(1)?,
        source: row.get(2)?,
        status: row.get(3)?,
        started_ms: row.get(4)?,
        finished_ms: row.get(5)?,
        active_ms: row.get(6)?,
        files_seen: row.get(7)?,
        files_changed: row.get(8)?,
        files_skipped: row.get(9)?,
        files_failed: row.get(10)?,
        bytes_read: row.get(11)?,
        settings_json: row.get(12)?,
        result_json: row.get(13)?,
        error_message: row.get(14)?,
        details_removed_ms: row.get(15)?,
        plan_id: row.get(16)?,
        undoes_id: row.get(17)?,
    })
}

fn is_read_only_command(command: i64) -> bool {
    matches!(
        dataman_model::OperationCommand::from_code(command),
        Some(
            dataman_model::OperationCommand::Catalog
                | dataman_model::OperationCommand::Stats
                | dataman_model::OperationCommand::Find
                | dataman_model::OperationCommand::Devices
                | dataman_model::OperationCommand::History
                | dataman_model::OperationCommand::Doctor
                | dataman_model::OperationCommand::Logs
        )
    )
}

fn inspect_journal(path: &Path) -> Result<(), StoreError> {
    let connection = open_connection(path, DatabaseKind::Journal)?;
    if quick_check_ok(&connection) {
        Ok(())
    } else {
        Err(StoreError::Database {
            path: path.to_path_buf(),
            message: "journal failed quick_check".to_string(),
        })
    }
}

fn preserve_damaged(path: &Path, backups_dir: &Path) -> Result<PathBuf, StoreError> {
    let kept = backups_dir.join(format!("journal.db.damaged-{}", now_ms()));
    fs::rename(path, &kept).map_err(|source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    // Sidecars belong with the damaged file.
    let wal = crate::sqlite::wal_path(path);
    let shm = crate::sqlite::shm_path(path);
    if wal.exists() {
        let _ = fs::rename(&wal, crate::sqlite::wal_path(&kept));
    }
    if shm.exists() {
        let _ = fs::rename(&shm, crate::sqlite::shm_path(&kept));
    }
    Ok(kept)
}

fn latest_backup(backups_dir: &Path) -> Result<Option<PathBuf>, StoreError> {
    let mut backups = list_backups(backups_dir)?;
    Ok(backups.pop())
}

fn list_backups(backups_dir: &Path) -> Result<Vec<PathBuf>, StoreError> {
    let mut backups = Vec::new();
    if !backups_dir.is_dir() {
        return Ok(backups);
    }
    for entry in fs::read_dir(backups_dir).map_err(|source| StoreError::Io {
        path: backups_dir.to_path_buf(),
        source,
    })? {
        let entry = entry.map_err(|source| StoreError::Io {
            path: backups_dir.to_path_buf(),
            source,
        })?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("journal-") && name.ends_with(".db") {
            backups.push(entry.path());
        }
    }
    backups.sort();
    Ok(backups)
}

fn migrate_journal(
    connection: &Connection,
    path: &Path,
    backups_dir: &Path,
) -> Result<(), StoreError> {
    let version = user_version(connection, path)?;
    if version > JOURNAL_SCHEMA_VERSION {
        return Err(StoreError::Database {
            path: path.to_path_buf(),
            message: format!("journal schema {version} is newer than {JOURNAL_SCHEMA_VERSION}"),
        });
    }
    if version == 0 {
        if database_file_exists(path) && journal_table_exists(connection, path, "operation")? {
            backup_journal(connection, backups_dir)?;
        }
        ensure_fresh_schema(
            connection,
            path,
            JOURNAL_SCHEMA_SQL,
            JOURNAL_SCHEMA_VERSION,
            "wizard",
        )?;
        backup_journal(connection, backups_dir)?;
    } else if version < JOURNAL_SCHEMA_VERSION {
        backup_journal(connection, backups_dir)?;
        set_user_version(connection, path, JOURNAL_SCHEMA_VERSION)?;
    }
    Ok(())
}

fn journal_table_exists(
    connection: &Connection,
    path: &Path,
    name: &str,
) -> Result<bool, StoreError> {
    let count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![name],
            |row| row.get(0),
        )
        .map_err(|error| db_error(path, error))?;
    Ok(count > 0)
}

fn backup_journal(connection: &Connection, backups_dir: &Path) -> Result<PathBuf, StoreError> {
    let dest = backups_dir.join(format!("journal-{}.db", now_ms()));
    backup_to(connection, &dest, DatabaseKind::Journal)?;
    prune_backups(backups_dir)?;
    Ok(dest)
}

fn prune_backups(backups_dir: &Path) -> Result<(), StoreError> {
    let backups = list_backups(backups_dir)?;
    if backups.len() <= JOURNAL_BACKUP_KEEP {
        return Ok(());
    }
    for old in &backups[..backups.len() - JOURNAL_BACKUP_KEEP] {
        fs::remove_file(old).map_err(|source| StoreError::Io {
            path: old.clone(),
            source,
        })?;
    }
    Ok(())
}

fn with_journal_write<T>(write: impl FnOnce() -> Result<T, StoreError>) -> Result<T, StoreError> {
    crate::test_crash::before_journal_write();
    let result = write();
    crate::test_crash::after_journal_write();
    result
}

fn journal_writer_loop(path: PathBuf, backups_dir: PathBuf, rx: Receiver<JournalMsg>) {
    let connection = match open_connection(&path, DatabaseKind::Journal) {
        Ok(connection) => connection,
        Err(_) => return,
    };
    while let Ok(message) = rx.recv() {
        match message {
            JournalMsg::Start {
                start,
                process,
                reply,
            } => {
                let _ = reply.send(start_operation_row(&connection, &path, &start, process));
            }
            JournalMsg::Update {
                id,
                progress,
                reply,
            } => {
                let _ = reply.send(update_operation_row(&connection, &path, id, &progress));
            }
            JournalMsg::Finish { id, finish, reply } => {
                let result = finish_operation_row(&connection, &path, &backups_dir, id, &finish);
                let _ = reply.send(result);
            }
            JournalMsg::InsertPlan { plan, reply } => {
                let _ = reply.send(insert_plan_row(&connection, &path, &plan));
            }
            JournalMsg::InsertFileChange { change, reply } => {
                let _ = reply.send(insert_file_change_row(&connection, &path, &change));
            }
            JournalMsg::Backup { reply } => {
                let _ = reply.send(backup_journal(&connection, &backups_dir));
            }
            JournalMsg::Recover { reply } => {
                let _ = reply.send(recover_interrupted_rows(&connection, &path));
            }
            JournalMsg::SaveWizard {
                command,
                step,
                answers_json,
                reply,
            } => {
                let _ = reply.send(save_wizard_row(
                    &connection,
                    &path,
                    command,
                    step,
                    &answers_json,
                ));
            }
            JournalMsg::ClearWizard { command, reply } => {
                let _ = reply.send(clear_wizard_row(&connection, &path, command));
            }
            JournalMsg::UpdatePlanState { id, state, reply } => {
                let _ = reply.send(journal_plan::update_plan_state(
                    &connection,
                    &path,
                    &id,
                    state,
                ));
            }
            JournalMsg::BumpPlanRevision { id, reply } => {
                let _ = reply.send(journal_plan::bump_plan_revision(&connection, &path, &id));
            }
            JournalMsg::InsertPlanGroup { group, reply } => {
                let _ = reply.send(journal_plan::insert_plan_group(&connection, &path, &group));
            }
            JournalMsg::InsertFileChangeDraft { change, reply } => {
                let _ = reply.send(journal_plan::insert_file_change_draft(
                    &connection,
                    &path,
                    &change,
                ));
            }
            JournalMsg::RetargetFileChanges { changes, reply } => {
                let _ = reply.send(journal_plan::retarget_file_changes(
                    &connection,
                    &path,
                    &changes,
                ));
            }
            JournalMsg::MarkChangeStarted { start, reply } => {
                let _ = reply.send(journal_plan::mark_change_started(
                    &connection,
                    &path,
                    &start,
                ));
            }
            JournalMsg::MarkChangeFinished { done, reply } => {
                let _ = reply.send(journal_plan::mark_change_finished(
                    &connection,
                    &path,
                    &done,
                ));
            }
            JournalMsg::SetChangeApproval {
                id,
                approval,
                reply,
            } => {
                let _ = reply.send(journal_plan::set_change_approval(
                    &connection,
                    &path,
                    id,
                    approval,
                ));
            }
            JournalMsg::InsertApproval { approval, reply } => {
                let _ = reply.send(journal_plan::insert_approval(&connection, &path, &approval));
            }
            JournalMsg::MarkApprovalUsed { id, reply } => {
                let _ = reply.send(journal_plan::mark_approval_used(&connection, &path, id));
            }
            JournalMsg::CancelApprovals { plan_id, reply } => {
                let _ = reply.send(journal_plan::cancel_approvals(&connection, &path, &plan_id));
            }
            JournalMsg::MarkUndoState {
                id,
                undo_state,
                undo_reason,
                undone_by,
                reply,
            } => {
                let _ = reply.send(journal_plan::mark_undo_state(
                    &connection,
                    &path,
                    id,
                    undo_state,
                    undo_reason,
                    undone_by,
                ));
            }
            JournalMsg::UpsertVolume {
                stable_key,
                label,
                reply,
            } => {
                let _ = reply.send(journal_plan::upsert_volume(
                    &connection,
                    &path,
                    &stable_key,
                    label.as_deref(),
                ));
            }
            JournalMsg::InsertStage {
                plan_id,
                volume_id,
                path: stage_path,
                reply,
            } => {
                let _ = reply.send(journal_plan::insert_stage(
                    &connection,
                    &path,
                    &plan_id,
                    volume_id,
                    &stage_path,
                ));
            }
            JournalMsg::UpsertPatch { patch, reply } => {
                let _ = reply.send(journal_patch::upsert_patch(&connection, &path, &patch));
            }
            JournalMsg::DeletePatch { patch_path, reply } => {
                let _ = reply.send(journal_patch::delete_patch(&connection, &path, &patch_path));
            }
            JournalMsg::Shutdown => break,
        }
    }
}

fn start_operation_row(
    connection: &Connection,
    path: &Path,
    start: &OperationStart,
    process: ProcessIdentity,
) -> Result<i64, StoreError> {
    let now = now_ms();
    let plan_id = start.plan_id.as_ref().map(|id| id.as_slice());
    connection
        .execute(
            "INSERT INTO operation (
                command, source, mcp_access, parent_id, resumes_id, undoes_id, plan_id,
                settings_json, status, process_id, process_start_ms, started_ms, updated_ms,
                app_version
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12, ?13)",
            params![
                start.command.code(),
                start.source.code(),
                start.mcp_access.map(McpAccess::code),
                start.parent_id,
                start.resumes_id,
                start.undoes_id,
                plan_id,
                start.settings_json,
                OperationStatus::Running.code(),
                i64::from(process.pid),
                process.start_ms,
                now,
                start.app_version,
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(connection.last_insert_rowid())
}

fn update_operation_row(
    connection: &Connection,
    path: &Path,
    id: i64,
    progress: &OperationProgress,
) -> Result<(), StoreError> {
    connection
        .execute(
            "UPDATE operation SET
                updated_ms = ?1,
                files_seen = ?2,
                files_changed = ?3,
                files_skipped = ?4,
                files_failed = ?5,
                bytes_read = ?6,
                bytes_changed = ?7,
                bytes_freed = ?8
             WHERE id = ?9",
            params![
                now_ms(),
                progress.files_seen,
                progress.files_changed,
                progress.files_skipped,
                progress.files_failed,
                progress.bytes_read,
                progress.bytes_changed,
                progress.bytes_freed,
                id,
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(())
}

fn finish_operation_row(
    connection: &Connection,
    path: &Path,
    backups_dir: &Path,
    id: i64,
    finish: &OperationFinish,
) -> Result<(), StoreError> {
    let now = now_ms();
    connection
        .execute(
            "UPDATE operation SET
                status = ?1,
                updated_ms = ?2,
                finished_ms = ?2,
                active_ms = ?3,
                files_seen = ?4,
                files_changed = ?5,
                files_skipped = ?6,
                files_failed = ?7,
                bytes_read = ?8,
                bytes_changed = ?9,
                bytes_freed = ?10,
                result_json = ?11,
                previous_json = ?12,
                error_code = ?13,
                error_message = ?14
             WHERE id = ?15",
            params![
                finish.status.code(),
                now,
                finish.active_ms,
                finish.progress.files_seen,
                finish.progress.files_changed,
                finish.progress.files_skipped,
                finish.progress.files_failed,
                finish.progress.bytes_read,
                finish.progress.bytes_changed,
                finish.progress.bytes_freed,
                finish.result_json,
                finish.previous_json,
                finish.error_code,
                finish.error_message,
                id,
            ],
        )
        .map_err(|error| db_error(path, error))?;
    if finish.progress.files_changed > 0 {
        backup_journal(connection, backups_dir)?;
    }
    Ok(())
}

fn insert_plan_row(
    connection: &Connection,
    path: &Path,
    plan: &PlanInsert,
) -> Result<(), StoreError> {
    connection
        .execute(
            "INSERT INTO plan (id, kind, state, revision, created_ms, cataloged_ms, config_json, app_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                plan.id.as_slice(),
                plan.kind.code(),
                plan.state.code(),
                plan.revision,
                now_ms(),
                plan.cataloged_ms,
                plan.config_json,
                plan.app_version,
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(())
}

fn insert_file_change_row(
    connection: &Connection,
    path: &Path,
    change: &FileChangeInsert,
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
    let file = match (&change.volume_stable_key, &change.file_id) {
        (Some(volume), Some(file_id)) => Some(file_key(volume, file_id)),
        _ => None,
    };
    connection
        .execute(
            "INSERT INTO file_change (
                plan_id, operation_id, sequence, kind, approval, state,
                old_path, new_path, old_path_key, new_path_key, file_key, undo_state
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                change.plan_id.as_slice(),
                change.operation_id,
                change.sequence,
                change.kind.code(),
                change.approval.code(),
                change.state.code(),
                change.old_path.as_ref().map(StoredPath::as_bytes),
                change.new_path.as_ref().map(StoredPath::as_bytes),
                old_key,
                new_key,
                file,
                UndoState::NotCarriedOut.code(),
            ],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(connection.last_insert_rowid())
}

fn recover_interrupted_rows(connection: &Connection, path: &Path) -> Result<u64, StoreError> {
    let mut statement = connection
        .prepare("SELECT id, process_id, process_start_ms FROM operation WHERE status = 0")
        .map_err(|error| db_error(path, error))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .map_err(|error| db_error(path, error))?;
    let mut stale = Vec::new();
    for row in rows {
        let (id, pid, start_ms) = row.map_err(|error| db_error(path, error))?;
        let pid = u32::try_from(pid).unwrap_or(0);
        if !process_is_alive(pid, start_ms) {
            stale.push(id);
        }
    }
    drop(statement);
    let now = now_ms();
    let mut changed = 0_u64;
    for id in stale {
        changed += connection
            .execute(
                "UPDATE operation SET status = ?1, updated_ms = ?2, finished_ms = ?2 WHERE id = ?3 AND status = 0",
                params![OperationStatus::Interrupted.code(), now, id],
            )
            .map_err(|error| db_error(path, error))? as u64;
    }
    Ok(changed)
}

fn save_wizard_row(
    connection: &Connection,
    path: &Path,
    command: i64,
    step: i64,
    answers_json: &str,
) -> Result<(), StoreError> {
    connection
        .execute("DELETE FROM wizard WHERE command = ?1", params![command])
        .map_err(|error| db_error(path, error))?;
    connection
        .execute(
            "INSERT INTO wizard (command, step, answers_json, updated_ms) VALUES (?1, ?2, ?3, ?4)",
            params![command, step, answers_json, now_ms()],
        )
        .map_err(|error| db_error(path, error))?;
    Ok(())
}

fn clear_wizard_row(connection: &Connection, path: &Path, command: i64) -> Result<(), StoreError> {
    connection
        .execute("DELETE FROM wizard WHERE command = ?1", params![command])
        .map_err(|error| db_error(path, error))?;
    Ok(())
}
