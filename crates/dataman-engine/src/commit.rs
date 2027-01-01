//! Commit, recover and resume a saved plan.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dataman_model::{
    Approval, ChangeKind, ChangeState, OperationCommand, OperationSource, OperationStatus,
    PlanKind, PlanState, StoredPath, UndoState,
};
use dataman_platform::TrashReceipt;
use dataman_platform::{FileId, FileKind, FileSystem, FolderWatch};
use dataman_store::{
    FileChangeDone, FileChangeStart, OperationProgress, PlanFileChange, Store, plan_id_hex,
};
use serde::Serialize;

use crate::error::EngineError;
use crate::lock::CommitLock;
use crate::plan::{
    COMMIT_BATCH, finish_changing, hash_file, load_plan, parse_digest, plan_digest,
    require_changes, staging_path, stored_to_path,
};

/// When a test wants the commit to stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashWhen {
    /// After the started row is flushed, before the file change.
    AfterStarted,
    /// After the file change, before the done row.
    AfterChange,
    /// After the done row is flushed.
    AfterDone,
}

/// Test and UI controls for one commit.
#[derive(Clone, Default)]
pub struct CommitControl {
    pause: Arc<AtomicBool>,
    crash: Arc<std::sync::Mutex<Option<(i64, CrashWhen)>>>,
    drop_watch_events: Arc<AtomicBool>,
}

impl CommitControl {
    /// No pause and no crash.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask the commit to pause after the current batch.
    pub fn pause(&self) {
        self.pause.store(true, Ordering::SeqCst);
    }

    /// Stop at `when` for `sequence`. Tests use this for kill-at-every-step.
    pub fn crash_at(&self, sequence: i64, when: CrashWhen) {
        if let Ok(mut slot) = self.crash.lock() {
            *slot = Some((sequence, when));
        }
    }

    /// Drop folder-watch events. Tests use this for lost events.
    pub fn drop_watch_events(&self) {
        self.drop_watch_events.store(true, Ordering::SeqCst);
    }

    fn paused(&self) -> bool {
        self.pause.load(Ordering::SeqCst)
    }

    fn drops_watch_events(&self) -> bool {
        self.drop_watch_events.load(Ordering::SeqCst)
    }

    fn hit(&self, sequence: i64, when: CrashWhen) -> bool {
        self.crash
            .lock()
            .ok()
            .and_then(|slot| *slot)
            .is_some_and(|point| point == (sequence, when))
    }
}

/// Inputs for commit or resume.
#[derive(Debug, Clone)]
pub struct CommitRequest {
    /// Plan id. Empty means the latest unfinished plan.
    pub id: Option<String>,
    /// Digest the caller saw. Required for scripts. CLI confirmation fills this.
    pub approve_digest: Option<String>,
    /// Turn watching off for this run.
    pub no_watch: bool,
    /// Resume an interrupted commit.
    pub resume: bool,
    /// Front end.
    pub source: OperationSource,
    /// Application version.
    pub app_version: String,
}

/// Result of a commit.
#[derive(Debug, Clone, Serialize)]
pub struct CommitReport {
    /// Plan id.
    pub id: String,
    /// Plan state after the run.
    pub state: String,
    /// Files changed.
    pub files_changed: i64,
    /// Files skipped.
    pub files_skipped: i64,
    /// Files that need attention.
    pub needs_attention: i64,
    /// True when watching was limited or off.
    pub watch_limited: bool,
    /// Paths that appeared and were left alone.
    pub not_in_plan: Vec<String>,
    /// Journal operation number.
    pub operation_id: Option<i64>,
}

/// Commit or resume a plan.
///
/// # Errors
///
/// Returns [`EngineError`] when approval is missing, recovery needs attention,
/// or the journal cannot record the run.
pub fn commit_plan(
    store: &Store,
    fs: Arc<dyn FileSystem>,
    request: CommitRequest,
    control: &CommitControl,
) -> Result<CommitReport, EngineError> {
    require_changes(store)?;
    let _lock = CommitLock::acquire(store.data_dir().root())?;
    let mut plan = load_plan(store, request.id.as_deref())?;
    if plan.state == PlanState::Abandoned.code() || plan.state == PlanState::Committed.code() {
        return Err(EngineError::PlanState {
            id: plan_id_hex(&plan.id),
            state: dataman_store::plan_state_name(plan.state).to_string(),
        });
    }
    let settings = serde_json::json!({
        "command": "commit",
        "id": plan_id_hex(&plan.id),
        "resume": request.resume,
        "no_watch": request.no_watch,
    })
    .to_string();
    let undoes_id = undo_target(&plan);
    let command = if plan.kind == PlanKind::Undo.code() {
        OperationCommand::Undo
    } else {
        OperationCommand::Commit
    };
    let resumes_id = if request.resume {
        store.journal().reader()?.latest_interrupted(command)?
    } else {
        None
    };
    let operation_id = store
        .journal()
        .start_operation(dataman_store::OperationStart {
            command,
            source: request.source,
            mcp_access: None,
            parent_id: None,
            resumes_id,
            undoes_id,
            plan_id: Some(plan.id),
            settings_json: settings,
            app_version: request.app_version.clone(),
        })?;

    recover_started(store, fs.as_ref(), plan.id)?;
    finish_undo_marks(store, fs.as_ref(), plan.id)?;
    plan = load_plan(store, Some(&plan_id_hex(&plan.id)))?;
    if plan.state == PlanState::NeedsAttention.code() {
        finish_changing(
            store,
            operation_id,
            OperationStatus::Failed,
            OperationProgress::default(),
            Some("needs attention".to_string()),
        );
        return Err(EngineError::NeedsAttention {
            id: plan_id_hex(&plan.id),
        });
    }

    ensure_approval(store, &plan, request.approve_digest.as_deref())?;

    let watch_enabled = watch_wanted(store, &plan, request.no_watch);
    let folders = plan_folders(store, plan.id)?;
    let watcher = if watch_enabled {
        FolderWatch::start(fs.as_ref(), &folders).ok()
    } else {
        None
    };
    if let Some(watcher) = watcher.as_ref()
        && control.drops_watch_events()
    {
        watcher.set_drop_events(true);
    }
    let mut watch_limited = !watch_enabled || watcher.as_ref().is_some_and(FolderWatch::limited);
    let mut not_in_plan = Vec::new();

    recheck_plan_files(store, fs.as_ref(), plan.id)?;
    apply_watch(
        store,
        fs.as_ref(),
        plan.id,
        watcher.as_ref(),
        &mut watch_limited,
        &mut not_in_plan,
    )?;

    if !free_space_ok(fs.as_ref(), &folders) {
        store
            .journal()
            .update_plan_state(plan.id, PlanState::Paused)?;
        finish_changing(
            store,
            operation_id,
            OperationStatus::Interrupted,
            OperationProgress::default(),
            Some("not enough free space".to_string()),
        );
        return Err(EngineError::Paused);
    }

    store
        .journal()
        .update_plan_state(plan.id, PlanState::Committing)?;

    let mut progress = OperationProgress::default();
    loop {
        if control.paused() || plan_paused(store, plan.id)? {
            store
                .journal()
                .update_plan_state(plan.id, PlanState::Paused)?;
            finish_changing(
                store,
                operation_id,
                OperationStatus::Interrupted,
                progress.clone(),
                None,
            );
            return Err(EngineError::Paused);
        }
        apply_watch(
            store,
            fs.as_ref(),
            plan.id,
            watcher.as_ref(),
            &mut watch_limited,
            &mut not_in_plan,
        )?;
        let batch = next_batch(store, plan.id)?;
        if batch.is_empty() {
            break;
        }
        for change in batch {
            match commit_one(store, fs.as_ref(), operation_id, &change, control) {
                Ok(CommitOne::Done) => {
                    progress.files_changed += 1;
                    progress.files_seen += 1;
                }
                Ok(CommitOne::Skipped) => {
                    progress.files_skipped += 1;
                    progress.files_seen += 1;
                }
                Ok(CommitOne::NeedsAttention) => {
                    progress.files_failed += 1;
                    store
                        .journal()
                        .update_plan_state(plan.id, PlanState::NeedsAttention)?;
                    finish_changing(
                        store,
                        operation_id,
                        OperationStatus::Failed,
                        progress.clone(),
                        Some("needs attention".to_string()),
                    );
                    return Err(EngineError::NeedsAttention {
                        id: plan_id_hex(&plan.id),
                    });
                }
                Err(EngineError::SimulatedCrash) => {
                    return Err(EngineError::SimulatedCrash);
                }
                Err(error) => {
                    store
                        .journal()
                        .update_plan_state(plan.id, PlanState::Paused)?;
                    finish_changing(
                        store,
                        operation_id,
                        OperationStatus::Failed,
                        progress.clone(),
                        Some(error.to_string()),
                    );
                    return Err(error);
                }
            }
        }
    }

    let leftover = store.journal().reader()?.plan_file_changes(&plan.id)?;
    let needs_attention = leftover
        .iter()
        .filter(|change| change.state == ChangeState::NeedsAttention.code())
        .count() as i64;
    let skipped = leftover
        .iter()
        .filter(|change| {
            change.state == ChangeState::Skipped.code()
                || change.approval == Approval::OutOfDate.code()
                || change.approval == Approval::Waiting.code()
        })
        .count() as i64;
    let state = if needs_attention > 0 {
        PlanState::NeedsAttention
    } else if leftover.iter().any(|change| {
        change.state == ChangeState::Planned.code() && change.approval != Approval::Rejected.code()
    }) {
        PlanState::Ready
    } else {
        PlanState::Committed
    };
    store.journal().update_plan_state(plan.id, state)?;
    let status = if skipped > 0 || progress.files_skipped > 0 {
        OperationStatus::FinishedWithSkips
    } else {
        OperationStatus::Finished
    };
    finish_changing(store, operation_id, status, progress.clone(), None);
    Ok(CommitReport {
        id: plan_id_hex(&plan.id),
        state: dataman_store::plan_state_name(state.code()).to_string(),
        files_changed: progress.files_changed,
        files_skipped: progress.files_skipped.max(skipped),
        needs_attention,
        watch_limited,
        not_in_plan,
        operation_id: Some(operation_id),
    })
}

/// Resume an unfinished plan after recovery.
///
/// # Errors
///
/// Same as [`commit_plan`].
pub fn resume_plan(
    store: &Store,
    fs: Arc<dyn FileSystem>,
    mut request: CommitRequest,
    control: &CommitControl,
) -> Result<CommitReport, EngineError> {
    request.resume = true;
    let plan = load_plan(store, request.id.as_deref())?;
    if request.approve_digest.is_none() {
        let reader = store.journal().reader()?;
        if let Some(approval) = reader.latest_approval(&plan.id)? {
            request.approve_digest = Some(crate::plan::hex_bytes(&approval.plan_digest));
        }
    }
    if plan.state == PlanState::Paused.code() {
        store
            .journal()
            .update_plan_state(plan.id, PlanState::Ready)?;
    }
    commit_plan(store, fs, request, control)
}

enum CommitOne {
    Done,
    Skipped,
    NeedsAttention,
}

fn commit_one(
    store: &Store,
    fs: &dyn FileSystem,
    operation_id: i64,
    change: &PlanFileChange,
    control: &CommitControl,
) -> Result<CommitOne, EngineError> {
    if change.approval != Approval::Approved.code() {
        return Ok(CommitOne::Skipped);
    }
    if let Some(depends) = change.depends_on {
        let all = store
            .journal()
            .reader()?
            .plan_file_changes(&plan_id_bytes(&change.plan_id)?)?;
        if let Some(parent) = all.iter().find(|row| row.id == depends)
            && parent.state != ChangeState::Done.code()
        {
            store.journal().mark_change_finished(FileChangeDone {
                id: change.id,
                state: ChangeState::Skipped,
                new_path: None,
                new_file_id: None,
                new_size: None,
                new_mtime_ns: None,
                new_sha256: None,
                trash_path: None,
                undo_state: UndoState::NotCarriedOut,
                error_message: Some("depends on a change that did not run".to_string()),
            })?;
            return Ok(CommitOne::Skipped);
        }
    }
    if !ready_to_commit(fs, change)? {
        store
            .journal()
            .set_change_approval(change.id, Approval::OutOfDate)?;
        store.journal().mark_change_finished(FileChangeDone {
            id: change.id,
            state: ChangeState::Skipped,
            new_path: None,
            new_file_id: None,
            new_size: None,
            new_mtime_ns: None,
            new_sha256: None,
            trash_path: None,
            undo_state: UndoState::NotCarriedOut,
            error_message: Some("file changed since the plan".to_string()),
        })?;
        return Ok(CommitOne::Skipped);
    }
    if !keeper_ok(store, fs, change)? {
        store.journal().mark_change_finished(FileChangeDone {
            id: change.id,
            state: ChangeState::Skipped,
            new_path: None,
            new_file_id: None,
            new_size: None,
            new_mtime_ns: None,
            new_sha256: None,
            trash_path: None,
            undo_state: UndoState::NotCarriedOut,
            error_message: Some("keeper was not confirmed".to_string()),
        })?;
        return Ok(CommitOne::Skipped);
    }
    if dest_occupied(fs, change)? {
        let suggested = change
            .new_path
            .as_deref()
            .and_then(|bytes| stored_to_path(bytes).ok())
            .map(|path| suggested_clash_name(&path))
            .unwrap_or_default();
        store
            .journal()
            .set_change_approval(change.id, Approval::Waiting)?;
        store.journal().mark_change_finished(FileChangeDone {
            id: change.id,
            state: ChangeState::Skipped,
            new_path: None,
            new_file_id: None,
            new_size: None,
            new_mtime_ns: None,
            new_sha256: None,
            trash_path: None,
            undo_state: UndoState::NotCarriedOut,
            error_message: Some(format!(
                "destination appeared during commit; suggested name {suggested}"
            )),
        })?;
        return Ok(CommitOne::Skipped);
    }
    if matches!(
        ChangeKind::from_code(change.kind),
        Some(ChangeKind::MoveToTrash | ChangeKind::DeletePermanently)
    ) && let Some(bytes) = change.old_path.as_deref()
    {
        let path = stored_to_path(bytes)?;
        if crate::patch::keeper_has_patches(store, fs, &path)? {
            store.journal().mark_change_finished(FileChangeDone {
                id: change.id,
                state: ChangeState::Skipped,
                new_path: None,
                new_file_id: None,
                new_size: None,
                new_mtime_ns: None,
                new_sha256: None,
                trash_path: None,
                undo_state: UndoState::NotCarriedOut,
                error_message: Some(
                    "a file with dependent patches cannot be removed until those patches are restored or dropped"
                        .to_string(),
                ),
            })?;
            return Ok(CommitOne::Skipped);
        }
    }

    let old_path = change.old_path.as_deref().map(stored_to_path).transpose()?;
    let start_meta = old_path.as_ref().and_then(|path| fs.metadata(path).ok());
    // Staging names are absent when the plan is saved. Filling their identity
    // here would change the approval digest mid-commit.
    let planned_missing = change.old_file_id.is_none()
        && change.old_size.is_none()
        && old_path.as_ref().is_some_and(|path| staging_path(path));
    store.journal().mark_change_started(FileChangeStart {
        id: change.id,
        operation_id,
        old_path: old_path.as_ref().map(StoredPath::from_path).transpose()?,
        old_file_id: if planned_missing {
            None
        } else {
            start_meta
                .as_ref()
                .and_then(|meta| meta.file_id.as_ref().map(|id| id.as_bytes().to_vec()))
                .or_else(|| change.old_file_id.clone())
        },
        old_size: if planned_missing {
            None
        } else {
            start_meta
                .as_ref()
                .and_then(|meta| i64::try_from(meta.size).ok())
                .or(change.old_size)
        },
        old_mtime_ns: if planned_missing {
            None
        } else {
            start_meta
                .as_ref()
                .and_then(|meta| meta.mtime_ns.and_then(|value| i64::try_from(value).ok()))
                .or(change.old_mtime_ns)
        },
        old_sha256: change
            .old_sha256
            .as_ref()
            .and_then(|bytes| bytes.as_slice().try_into().ok()),
        old_meta_json: change.old_meta_json.clone(),
    })?;
    if control.hit(change.sequence, CrashWhen::AfterStarted) {
        return Err(EngineError::SimulatedCrash);
    }

    let outcome = apply_change(fs, change)?;
    if control.hit(change.sequence, CrashWhen::AfterChange) {
        return Err(EngineError::SimulatedCrash);
    }
    flush_parents(fs, change)?;
    let needs_attention = outcome.state == ChangeState::NeedsAttention;
    store.journal().mark_change_finished(outcome)?;
    crate::patch::sync_patch_row(store, fs, change)?;
    after_undo_commit(store, fs, change)?;
    if control.hit(change.sequence, CrashWhen::AfterDone) {
        return Err(EngineError::SimulatedCrash);
    }
    if needs_attention {
        Ok(CommitOne::NeedsAttention)
    } else {
        Ok(CommitOne::Done)
    }
}

fn file_change<T, E>(change: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
    dataman_store::before_file_change();
    let result = change();
    dataman_store::after_file_change();
    result
}

fn apply_change(
    fs: &dyn FileSystem,
    change: &PlanFileChange,
) -> Result<FileChangeDone, EngineError> {
    let kind = ChangeKind::from_code(change.kind).ok_or_else(|| EngineError::Safety {
        message: "unknown change kind".to_string(),
    })?;
    let old_path = change.old_path.as_deref().map(stored_to_path).transpose()?;
    let new_path = change.new_path.as_deref().map(stored_to_path).transpose()?;
    match kind {
        ChangeKind::CreateFolder => {
            let path = new_path.or(old_path).ok_or_else(|| EngineError::Safety {
                message: "create folder needs a path".to_string(),
            })?;
            if fs.metadata(&path).is_err() {
                file_change(|| fs.create_dir(&path))?;
            }
            done_from_path(fs, change.id, Some(&path), None, UndoState::CanUndo)
        }
        ChangeKind::AddHardLink => {
            let from = old_path.ok_or_else(|| EngineError::Safety {
                message: "hard link needs the original path".to_string(),
            })?;
            let to = new_path.ok_or_else(|| EngineError::Safety {
                message: "hard link needs the new path".to_string(),
            })?;
            if let Ok(existing) = fs.metadata(&to) {
                let original = fs.metadata(&from)?;
                if original.file_id.is_some() && original.file_id == existing.file_id {
                    return done_from_path(fs, change.id, Some(&to), None, UndoState::CanUndo);
                }
                return Err(EngineError::Safety {
                    message: format!("{} already exists", to.display()),
                });
            }
            file_change(|| fs.hard_link(&from, &to))?;
            done_from_path(fs, change.id, Some(&to), None, UndoState::CanUndo)
        }
        ChangeKind::Rename => {
            let from = old_path.ok_or_else(|| EngineError::Safety {
                message: "rename needs the old path".to_string(),
            })?;
            let to = new_path.ok_or_else(|| EngineError::Safety {
                message: "rename needs the new path".to_string(),
            })?;
            if fs.metadata(&to).is_ok() {
                return Err(EngineError::Safety {
                    message: format!("{} already exists", to.display()),
                });
            }
            if let Some(parent) = to.parent()
                && fs.metadata(parent).is_err()
            {
                file_change(|| fs.create_dir(parent))?;
            }
            file_change(|| fs.rename_noreplace(&from, &to))?;
            done_from_path(fs, change.id, Some(&to), None, UndoState::CanUndo)
        }
        ChangeKind::RemoveOldName => {
            let from = old_path.ok_or_else(|| EngineError::Safety {
                message: "remove old name needs the old path".to_string(),
            })?;
            let to = new_path.ok_or_else(|| EngineError::Safety {
                message: "remove old name needs the new path".to_string(),
            })?;
            let new_meta = fs.metadata(&to)?;
            let old_meta = fs.metadata(&from)?;
            if new_meta.file_id.is_none() || new_meta.file_id != old_meta.file_id {
                return Ok(FileChangeDone {
                    id: change.id,
                    state: ChangeState::NeedsAttention,
                    new_path: None,
                    new_file_id: None,
                    new_size: None,
                    new_mtime_ns: None,
                    new_sha256: None,
                    trash_path: None,
                    undo_state: UndoState::Conflict,
                    error_message: Some("new name is not the same file".to_string()),
                });
            }
            file_change(|| fs.remove_file(&from))?;
            done_from_path(fs, change.id, Some(&to), None, UndoState::CanUndo)
        }
        ChangeKind::CopyToVolume => {
            let from = old_path.ok_or_else(|| EngineError::Safety {
                message: "copy needs the original path".to_string(),
            })?;
            let to = new_path.ok_or_else(|| EngineError::Safety {
                message: "copy needs the destination path".to_string(),
            })?;
            let temp = temp_copy_path(&to);
            if fs.metadata(&temp).is_ok() {
                let _ = file_change(|| fs.remove_file(&temp));
            }
            file_change(|| fs.copy_noreplace(&from, &temp))?;
            let source_hash = hash_file(fs, &from)?;
            let copy_hash = hash_file(fs, &temp)?;
            if source_hash != copy_hash {
                let _ = file_change(|| fs.remove_file(&temp));
                return Err(EngineError::Safety {
                    message: "copy hash did not match".to_string(),
                });
            }
            if fs.metadata(&to).is_ok() {
                let _ = file_change(|| fs.remove_file(&temp));
                return Err(EngineError::Safety {
                    message: format!("{} already exists", to.display()),
                });
            }
            file_change(|| fs.rename_noreplace(&temp, &to))?;
            file_change(|| fs.remove_file(&from))?;
            done_from_path(fs, change.id, Some(&to), None, UndoState::CanUndo)
        }
        ChangeKind::MoveToTrash => {
            let from = old_path.ok_or_else(|| EngineError::Safety {
                message: "trash needs a path".to_string(),
            })?;
            let receipt = file_change(|| fs.trash(&from))?;
            let trash = receipt
                .trash_path
                .as_ref()
                .map(StoredPath::from_path)
                .transpose()?;
            Ok(FileChangeDone {
                id: change.id,
                state: ChangeState::Done,
                new_path: None,
                new_file_id: receipt.file_id.as_ref().map(|id| id.as_bytes().to_vec()),
                new_size: None,
                new_mtime_ns: None,
                new_sha256: None,
                trash_path: trash,
                undo_state: UndoState::CanUndo,
                error_message: None,
            })
        }
        ChangeKind::DeletePermanently => {
            let from = old_path.ok_or_else(|| EngineError::Safety {
                message: "delete needs a path".to_string(),
            })?;
            file_change(|| fs.remove_file(&from))?;
            Ok(FileChangeDone {
                id: change.id,
                state: ChangeState::Done,
                new_path: None,
                new_file_id: None,
                new_size: None,
                new_mtime_ns: None,
                new_sha256: None,
                trash_path: None,
                undo_state: UndoState::CannotUndo,
                error_message: None,
            })
        }
        ChangeKind::WritePatch => {
            let from = old_path.ok_or_else(|| EngineError::Safety {
                message: "write patch needs the original path".to_string(),
            })?;
            let to = new_path.ok_or_else(|| EngineError::Safety {
                message: "write patch needs the patch path".to_string(),
            })?;
            let keeper = change
                .keeper_path
                .as_deref()
                .map(stored_to_path)
                .transpose()?
                .ok_or_else(|| EngineError::Safety {
                    message: "write patch needs the keeper path".to_string(),
                })?;
            if fs.metadata(&to).is_ok() {
                return Err(EngineError::Safety {
                    message: format!("{} already exists", to.display()),
                });
            }
            file_change(|| crate::patch::apply_write_patch(fs, &from, &to, &keeper))?;
            done_from_path(fs, change.id, Some(&to), None, UndoState::CanUndo)
        }
        ChangeKind::RestorePatch => {
            let patch_path = old_path.ok_or_else(|| EngineError::Safety {
                message: "restore patch needs the patch path".to_string(),
            })?;
            let original = new_path.ok_or_else(|| EngineError::Safety {
                message: "restore patch needs the original path".to_string(),
            })?;
            let keeper = change
                .keeper_path
                .as_deref()
                .map(stored_to_path)
                .transpose()?
                .ok_or_else(|| EngineError::Safety {
                    message: "restore patch needs the keeper path".to_string(),
                })?;
            file_change(|| crate::patch::apply_restore_patch(fs, &patch_path, &original, &keeper))?;
            done_from_path(fs, change.id, Some(&original), None, UndoState::CanUndo)
        }
        ChangeKind::RemoveEmptyFolder => {
            let path = old_path.or(new_path).ok_or_else(|| EngineError::Safety {
                message: "remove empty folder needs a path".to_string(),
            })?;
            let children = fs.read_dir(&path)?;
            if !children.is_empty() {
                return Ok(FileChangeDone {
                    id: change.id,
                    state: ChangeState::Skipped,
                    new_path: None,
                    new_file_id: None,
                    new_size: None,
                    new_mtime_ns: None,
                    new_sha256: None,
                    trash_path: None,
                    undo_state: UndoState::NotCarriedOut,
                    error_message: Some("folder is not empty".to_string()),
                });
            }
            file_change(|| fs.remove_dir(&path))?;
            Ok(FileChangeDone {
                id: change.id,
                state: ChangeState::Done,
                new_path: None,
                new_file_id: None,
                new_size: None,
                new_mtime_ns: None,
                new_sha256: None,
                trash_path: None,
                undo_state: UndoState::CanUndo,
                error_message: None,
            })
        }
        ChangeKind::RestoreFromTrash => {
            let dest = new_path.ok_or_else(|| EngineError::Safety {
                message: "restore from trash needs the original path".to_string(),
            })?;
            if fs.metadata(&dest).is_ok() {
                return Err(EngineError::Safety {
                    message: format!("{} already exists", dest.display()),
                });
            }
            if let Some(parent) = dest.parent()
                && fs.metadata(parent).is_err()
            {
                file_change(|| fs.create_dir(parent))?;
            }
            let trash = old_path.clone();
            let receipt = TrashReceipt {
                original: dest.clone(),
                trash_path: trash,
                file_id: change
                    .old_file_id
                    .as_ref()
                    .map(|bytes| FileId::from_bytes(bytes.clone())),
            };
            file_change(|| fs.restore_from_trash(&receipt))?;
            restore_recorded_meta(fs, change, &dest)?;
            done_from_path(fs, change.id, Some(&dest), None, UndoState::CanUndo)
        }
        ChangeKind::RestoreCopy => {
            let from = old_path.ok_or_else(|| EngineError::Safety {
                message: "restore copy needs the surviving file".to_string(),
            })?;
            let to = new_path.ok_or_else(|| EngineError::Safety {
                message: "restore copy needs the destination path".to_string(),
            })?;
            if fs.metadata(&to).is_ok() {
                return Err(EngineError::Safety {
                    message: format!("{} already exists", to.display()),
                });
            }
            if let Some(parent) = to.parent()
                && fs.metadata(parent).is_err()
            {
                file_change(|| fs.create_dir(parent))?;
            }
            file_change(|| fs.copy_noreplace(&from, &to))?;
            let source_hash = hash_file(fs, &from)?;
            let copy_hash = hash_file(fs, &to)?;
            if source_hash != copy_hash {
                let _ = file_change(|| fs.remove_file(&to));
                return Err(EngineError::Safety {
                    message: "restored copy hash did not match".to_string(),
                });
            }
            restore_recorded_meta(fs, change, &to)?;
            done_from_path(fs, change.id, Some(&to), None, UndoState::CanUndo)
        }
    }
}

fn recover_started(
    store: &Store,
    fs: &dyn FileSystem,
    plan_id: [u8; 16],
) -> Result<(), EngineError> {
    let open = store.journal().reader()?.open_file_changes(&plan_id)?;
    for change in open {
        if change.state == ChangeState::NeedsAttention.code() {
            store
                .journal()
                .update_plan_state(plan_id, PlanState::NeedsAttention)?;
            return Ok(());
        }
        match recover_one(fs, &change)? {
            Recover::Done(done) => {
                store.journal().mark_change_finished(done)?;
                crate::patch::sync_patch_row(store, fs, &change)?;
                after_undo_commit(store, fs, &change)?;
            }
            Recover::Retry => {
                store.journal().mark_change_finished(FileChangeDone {
                    id: change.id,
                    state: ChangeState::Planned,
                    new_path: None,
                    new_file_id: None,
                    new_size: None,
                    new_mtime_ns: None,
                    new_sha256: None,
                    trash_path: None,
                    undo_state: UndoState::NotCarriedOut,
                    error_message: None,
                })?;
            }
            Recover::Attention => {
                store.journal().mark_change_finished(FileChangeDone {
                    id: change.id,
                    state: ChangeState::NeedsAttention,
                    new_path: None,
                    new_file_id: None,
                    new_size: None,
                    new_mtime_ns: None,
                    new_sha256: None,
                    trash_path: None,
                    undo_state: UndoState::Conflict,
                    error_message: Some("disk state matches no recovery row".to_string()),
                })?;
                store
                    .journal()
                    .update_plan_state(plan_id, PlanState::NeedsAttention)?;
            }
        }
    }
    Ok(())
}

enum Recover {
    Done(FileChangeDone),
    Retry,
    Attention,
}

fn recover_one(fs: &dyn FileSystem, change: &PlanFileChange) -> Result<Recover, EngineError> {
    let kind = ChangeKind::from_code(change.kind)
        .ok_or(EngineError::NeedsAttention { id: String::new() })?;
    let old_path = change.old_path.as_deref().map(stored_to_path).transpose()?;
    let new_path = change.new_path.as_deref().map(stored_to_path).transpose()?;
    let old_meta = old_path.as_ref().and_then(|path| fs.metadata(path).ok());
    let new_meta = new_path.as_ref().and_then(|path| fs.metadata(path).ok());
    let expected = change
        .old_file_id
        .as_ref()
        .map(|bytes| FileId::from_bytes(bytes.clone()));
    match kind {
        ChangeKind::CreateFolder => {
            if new_meta
                .as_ref()
                .or(old_meta.as_ref())
                .is_some_and(|meta| meta.kind == FileKind::Directory)
            {
                Ok(Recover::Done(done_from_path(
                    fs,
                    change.id,
                    new_path.as_deref().or(old_path.as_deref()),
                    None,
                    UndoState::CanUndo,
                )?))
            } else {
                Ok(Recover::Retry)
            }
        }
        ChangeKind::AddHardLink => match (&old_meta, &new_meta) {
            (_, Some(new))
                if expected
                    .as_ref()
                    .is_some_and(|id| new.file_id.as_ref() == Some(id))
                    || old_meta
                        .as_ref()
                        .is_some_and(|old| old.file_id == new.file_id) =>
            {
                Ok(Recover::Done(done_from_path(
                    fs,
                    change.id,
                    new_path.as_deref(),
                    None,
                    UndoState::CanUndo,
                )?))
            }
            (_, None) => Ok(Recover::Retry),
            _ => Ok(Recover::Attention),
        },
        ChangeKind::Rename => match (&old_meta, &new_meta) {
            (None, Some(new))
                if expected
                    .as_ref()
                    .is_none_or(|id| new.file_id.as_ref() == Some(id)) =>
            {
                Ok(Recover::Done(done_from_path(
                    fs,
                    change.id,
                    new_path.as_deref(),
                    None,
                    UndoState::CanUndo,
                )?))
            }
            (Some(_), None) => Ok(Recover::Retry),
            _ => Ok(Recover::Attention),
        },
        ChangeKind::RemoveOldName => match (&old_meta, &new_meta) {
            (None, Some(new))
                if expected
                    .as_ref()
                    .is_none_or(|id| new.file_id.as_ref() == Some(id)) =>
            {
                Ok(Recover::Done(done_from_path(
                    fs,
                    change.id,
                    new_path.as_deref(),
                    None,
                    UndoState::CanUndo,
                )?))
            }
            (Some(old), Some(new)) if old.file_id == new.file_id => Ok(Recover::Retry),
            _ => Ok(Recover::Attention),
        },
        ChangeKind::CopyToVolume => {
            if let Some(to) = &new_path {
                let temp = temp_copy_path(to);
                if fs.metadata(&temp).is_ok() {
                    let _ = file_change(|| fs.remove_file(&temp));
                }
            }
            match (&old_meta, &new_meta) {
                (Some(_), Some(_)) => {
                    if let (Some(from), Some(to)) = (&old_path, &new_path) {
                        let source = hash_file(fs, from)?;
                        let copy = hash_file(fs, to)?;
                        if source == copy {
                            file_change(|| fs.remove_file(from))?;
                            return Ok(Recover::Done(done_from_path(
                                fs,
                                change.id,
                                Some(to),
                                None,
                                UndoState::CanUndo,
                            )?));
                        }
                    }
                    Ok(Recover::Attention)
                }
                (Some(_), None) => Ok(Recover::Retry),
                (None, Some(_)) => {
                    if let (Some(to), Some(expected)) = (&new_path, change.old_sha256.as_ref()) {
                        let copy = hash_file(fs, to)?;
                        if copy.as_slice() != expected.as_slice() {
                            return Ok(Recover::Attention);
                        }
                    }
                    Ok(Recover::Done(done_from_path(
                        fs,
                        change.id,
                        new_path.as_deref(),
                        None,
                        UndoState::CanUndo,
                    )?))
                }
                _ => Ok(Recover::Attention),
            }
        }
        ChangeKind::WritePatch => {
            if let Some(to) = &new_path {
                crate::patch::discard_partial_patch(fs, to);
            }
            let keeper = change
                .keeper_path
                .as_deref()
                .map(stored_to_path)
                .transpose()?;
            match (&old_meta, &new_meta, &new_path, &keeper) {
                (Some(_), Some(_), Some(to), Some(keeper))
                    if crate::patch::patch_restores(
                        fs,
                        to,
                        keeper,
                        change.old_sha256.as_deref(),
                    )? =>
                {
                    Ok(Recover::Done(done_from_path(
                        fs,
                        change.id,
                        Some(to),
                        None,
                        UndoState::CanUndo,
                    )?))
                }
                (Some(_), None, _, _) => Ok(Recover::Retry),
                (None, Some(_), Some(to), Some(keeper))
                    if crate::patch::patch_restores(
                        fs,
                        to,
                        keeper,
                        change.old_sha256.as_deref(),
                    )? =>
                {
                    Ok(Recover::Done(done_from_path(
                        fs,
                        change.id,
                        Some(to),
                        None,
                        UndoState::CanUndo,
                    )?))
                }
                _ => Ok(Recover::Attention),
            }
        }
        ChangeKind::RestorePatch => match (&old_meta, &new_meta) {
            (Some(_), Some(_)) => {
                if let Some(original) = &new_path {
                    let hash = hash_file(fs, original)?;
                    if change
                        .new_sha256
                        .as_ref()
                        .is_none_or(|expected| hash.as_slice() == expected.as_slice())
                    {
                        return Ok(Recover::Done(done_from_path(
                            fs,
                            change.id,
                            Some(original),
                            None,
                            UndoState::CanUndo,
                        )?));
                    }
                }
                Ok(Recover::Attention)
            }
            (Some(_), None) => Ok(Recover::Retry),
            (None, Some(_)) => {
                if let Some(original) = &new_path {
                    let hash = hash_file(fs, original)?;
                    if change
                        .new_sha256
                        .as_ref()
                        .is_none_or(|expected| hash.as_slice() == expected.as_slice())
                    {
                        return Ok(Recover::Done(done_from_path(
                            fs,
                            change.id,
                            Some(original),
                            None,
                            UndoState::CanUndo,
                        )?));
                    }
                }
                Ok(Recover::Attention)
            }
            _ => Ok(Recover::Attention),
        },
        ChangeKind::MoveToTrash => {
            if old_meta.is_some() {
                Ok(Recover::Retry)
            } else if let Some(from) = &old_path {
                let found = fs.find_in_trash(from, expected.as_ref())?;
                if let Some(receipt) = found {
                    let trash = receipt
                        .trash_path
                        .as_ref()
                        .map(StoredPath::from_path)
                        .transpose()?;
                    Ok(Recover::Done(FileChangeDone {
                        id: change.id,
                        state: ChangeState::Done,
                        new_path: None,
                        new_file_id: receipt.file_id.map(|id| id.as_bytes().to_vec()),
                        new_size: None,
                        new_mtime_ns: None,
                        new_sha256: None,
                        trash_path: trash,
                        undo_state: UndoState::CanUndo,
                        error_message: None,
                    }))
                } else {
                    Ok(Recover::Attention)
                }
            } else {
                Ok(Recover::Attention)
            }
        }
        ChangeKind::DeletePermanently => {
            if old_meta.is_some() {
                Ok(Recover::Retry)
            } else {
                Ok(Recover::Done(FileChangeDone {
                    id: change.id,
                    state: ChangeState::Done,
                    new_path: None,
                    new_file_id: None,
                    new_size: None,
                    new_mtime_ns: None,
                    new_sha256: None,
                    trash_path: None,
                    undo_state: UndoState::CannotUndo,
                    error_message: None,
                }))
            }
        }
        ChangeKind::RemoveEmptyFolder => {
            if old_meta.is_none() && new_meta.is_none() {
                Ok(Recover::Done(FileChangeDone {
                    id: change.id,
                    state: ChangeState::Done,
                    new_path: None,
                    new_file_id: None,
                    new_size: None,
                    new_mtime_ns: None,
                    new_sha256: None,
                    trash_path: None,
                    undo_state: UndoState::CanUndo,
                    error_message: None,
                }))
            } else if old_meta
                .as_ref()
                .or(new_meta.as_ref())
                .is_some_and(|meta| meta.kind == FileKind::Directory)
            {
                Ok(Recover::Retry)
            } else {
                Ok(Recover::Attention)
            }
        }
        ChangeKind::RestoreFromTrash => match &new_meta {
            Some(new)
                if expected
                    .as_ref()
                    .is_none_or(|id| new.file_id.as_ref() == Some(id)) =>
            {
                Ok(Recover::Done(done_from_path(
                    fs,
                    change.id,
                    new_path.as_deref(),
                    None,
                    UndoState::CanUndo,
                )?))
            }
            None => Ok(Recover::Retry),
            _ => Ok(Recover::Attention),
        },
        ChangeKind::RestoreCopy => match (&old_meta, &new_meta) {
            (Some(_), Some(_)) => {
                if let (Some(from), Some(to)) = (&old_path, &new_path) {
                    let source = hash_file(fs, from)?;
                    let copy = hash_file(fs, to)?;
                    if source == copy {
                        return Ok(Recover::Done(done_from_path(
                            fs,
                            change.id,
                            Some(to),
                            None,
                            UndoState::CanUndo,
                        )?));
                    }
                }
                Ok(Recover::Attention)
            }
            (Some(_), None) => Ok(Recover::Retry),
            (None, Some(_)) => Ok(Recover::Done(done_from_path(
                fs,
                change.id,
                new_path.as_deref(),
                None,
                UndoState::CanUndo,
            )?)),
            _ => Ok(Recover::Attention),
        },
    }
}

fn dest_occupied(fs: &dyn FileSystem, change: &PlanFileChange) -> Result<bool, EngineError> {
    if !matches!(
        ChangeKind::from_code(change.kind),
        Some(ChangeKind::Rename | ChangeKind::AddHardLink | ChangeKind::CopyToVolume)
    ) {
        return Ok(false);
    }
    let Some(bytes) = change.new_path.as_deref() else {
        return Ok(false);
    };
    let dest = stored_to_path(bytes)?;
    let Ok(existing) = fs.metadata(&dest) else {
        return Ok(false);
    };
    if ChangeKind::from_code(change.kind) == Some(ChangeKind::AddHardLink)
        && let Some(old) = change.old_path.as_deref()
    {
        let from = stored_to_path(old)?;
        if let Ok(original) = fs.metadata(&from)
            && original.file_id.is_some()
            && original.file_id == existing.file_id
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn suggested_clash_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let ext = path
        .extension()
        .map(|value| format!(".{}", value.to_string_lossy()))
        .unwrap_or_default();
    let parent = path.parent().unwrap_or(path);
    parent
        .join(format!("{stem} (2){ext}"))
        .display()
        .to_string()
}

fn ready_to_commit(fs: &dyn FileSystem, change: &PlanFileChange) -> Result<bool, EngineError> {
    if crate::undo::undo_of(change).is_some() {
        return undo_ready(fs, change);
    }
    still_matches(fs, change)
}

fn undo_ready(fs: &dyn FileSystem, change: &PlanFileChange) -> Result<bool, EngineError> {
    let kind = ChangeKind::from_code(change.kind);
    match kind {
        Some(ChangeKind::RestoreFromTrash) => {
            if let Some(bytes) = change.old_path.as_deref() {
                let trash = stored_to_path(bytes)?;
                return Ok(fs.metadata(&trash).is_ok());
            }
            Ok(false)
        }
        Some(ChangeKind::RestorePatch) => {
            let Some(bytes) = change.old_path.as_deref() else {
                return Ok(false);
            };
            let path = stored_to_path(bytes)?;
            Ok(fs.metadata(&path).is_ok())
        }
        Some(ChangeKind::RestoreCopy) => {
            let Some(bytes) = change.old_path.as_deref() else {
                return Ok(false);
            };
            let from = stored_to_path(bytes)?;
            Ok(fs.metadata(&from).is_ok())
        }
        Some(ChangeKind::CreateFolder) => Ok(true),
        Some(ChangeKind::RemoveEmptyFolder | ChangeKind::DeletePermanently) => {
            still_matches(fs, change)
        }
        Some(
            ChangeKind::Rename
            | ChangeKind::CopyToVolume
            | ChangeKind::AddHardLink
            | ChangeKind::RemoveOldName,
        ) => {
            let Some(bytes) = change.old_path.as_deref() else {
                return Ok(false);
            };
            let path = stored_to_path(bytes)?;
            let Ok(meta) = fs.metadata(&path) else {
                return Ok(false);
            };
            if let Some(expected) = &change.old_file_id
                && meta
                    .file_id
                    .as_ref()
                    .is_some_and(|found| found.as_bytes() != expected.as_slice())
            {
                return Ok(false);
            }
            Ok(true)
        }
        _ => still_matches(fs, change),
    }
}

fn still_matches(fs: &dyn FileSystem, change: &PlanFileChange) -> Result<bool, EngineError> {
    let Some(bytes) = change.old_path.as_deref() else {
        return Ok(true);
    };
    let path = stored_to_path(bytes)?;
    let Ok(meta) = fs.metadata(&path) else {
        // Staging names are created by an earlier change in the same plan.
        return Ok(staging_path(&path));
    };
    let mut looks_different = false;
    if let Some(expected) = &change.old_file_id
        && meta
            .file_id
            .as_ref()
            .is_none_or(|found| found.as_bytes() != expected.as_slice())
    {
        return Ok(false);
    }
    if let Some(size) = change.old_size
        && i64::try_from(meta.size).ok() != Some(size)
    {
        looks_different = true;
    }
    if let Some(mtime) = change.old_mtime_ns
        && meta.mtime_ns.and_then(|value| i64::try_from(value).ok()) != Some(mtime)
    {
        looks_different = true;
    }
    if looks_different {
        if meta.kind == FileKind::File && !meta.cloud_placeholder {
            let hash = hash_file(fs, &path)?;
            if change
                .old_sha256
                .as_ref()
                .is_some_and(|expected| expected.as_slice() != hash)
            {
                return Ok(false);
            }
        } else {
            return Ok(false);
        }
    }
    Ok(true)
}

fn keeper_ok(
    store: &Store,
    fs: &dyn FileSystem,
    change: &PlanFileChange,
) -> Result<bool, EngineError> {
    let Some(bytes) = change.keeper_path.as_deref() else {
        return Ok(true);
    };
    if !matches!(
        ChangeKind::from_code(change.kind),
        Some(ChangeKind::MoveToTrash | ChangeKind::DeletePermanently)
    ) {
        return Ok(true);
    }
    let keeper = stored_to_path(bytes)?;
    let Ok(meta) = fs.metadata(&keeper) else {
        return Ok(false);
    };
    if meta.kind != FileKind::File {
        return Ok(false);
    }
    if ChangeKind::from_code(change.kind) == Some(ChangeKind::DeletePermanently) {
        let Some(old) = change.old_path.as_deref() else {
            return Ok(false);
        };
        let old_path = stored_to_path(old)?;
        let keeper_hash = hash_file(fs, &keeper)?;
        let old_hash = hash_file(fs, &old_path)?;
        if keeper_hash != old_hash {
            return crate::patch::patch_covers_original(store, fs, &old_path, &keeper, &old_hash);
        }
    }
    Ok(true)
}

fn ensure_approval(
    store: &Store,
    plan: &dataman_store::PlanRow,
    supplied: Option<&str>,
) -> Result<(), EngineError> {
    let changes = store.journal().reader()?.plan_file_changes(&plan.id)?;
    let digest = plan_digest(plan, &changes);
    if let Some(text) = supplied {
        let parsed = parse_digest(text).ok_or(EngineError::DigestMismatch)?;
        if parsed != digest {
            return Err(EngineError::DigestMismatch);
        }
    }
    let approval = store.journal().reader()?.latest_approval(&plan.id)?;
    let Some(approval) = approval else {
        return Err(EngineError::NeedsApproval {
            id: plan_id_hex(&plan.id),
        });
    };
    if approval.plan_digest != digest || approval.revision != plan.revision {
        return Err(EngineError::NeedsApproval {
            id: plan_id_hex(&plan.id),
        });
    }
    if approval.used_ms.is_none() {
        store.journal().mark_approval_used(approval.id)?;
    }
    Ok(())
}

fn next_batch(store: &Store, plan_id: [u8; 16]) -> Result<Vec<PlanFileChange>, EngineError> {
    let changes = store.journal().reader()?.plan_file_changes(&plan_id)?;
    Ok(changes
        .into_iter()
        .filter(|change| {
            change.state == ChangeState::Planned.code()
                && change.approval == Approval::Approved.code()
        })
        .take(COMMIT_BATCH)
        .collect())
}

fn recheck_plan_files(
    store: &Store,
    fs: &dyn FileSystem,
    plan_id: [u8; 16],
) -> Result<(), EngineError> {
    let changes = store.journal().reader()?.plan_file_changes(&plan_id)?;
    for change in &changes {
        if change.state != ChangeState::Planned.code() {
            continue;
        }
        if change.approval == Approval::Rejected.code() {
            continue;
        }
        if let Some(depends) = change.depends_on
            && changes
                .iter()
                .any(|parent| parent.id == depends && parent.state != ChangeState::Done.code())
        {
            continue;
        }
        if !ready_to_commit(fs, change)? {
            mark_out_of_date(store, &changes, change.id)?;
        }
    }
    Ok(())
}

fn apply_watch(
    store: &Store,
    fs: &dyn FileSystem,
    plan_id: [u8; 16],
    watcher: Option<&FolderWatch>,
    limited: &mut bool,
    not_in_plan: &mut Vec<String>,
) -> Result<(), EngineError> {
    let Some(watcher) = watcher else {
        return Ok(());
    };
    let poll = watcher.poll(fs)?;
    if poll.overflow {
        *limited = true;
        recheck_plan_files(store, fs, plan_id)?;
    }
    let changes = store.journal().reader()?.plan_file_changes(&plan_id)?;
    let planned_paths = planned_path_set(&changes)?;
    for event in poll.events {
        if own_change(fs, &changes, &event.path)? {
            continue;
        }
        if event.created && !planned_paths.contains(&event.path) {
            not_in_plan.push(event.path.display().to_string());
            continue;
        }
        for change in &changes {
            if change.state != ChangeState::Planned.code() {
                continue;
            }
            if path_matches(change, &event.path)? {
                mark_out_of_date(store, &changes, change.id)?;
            }
        }
    }
    Ok(())
}

fn own_change(
    fs: &dyn FileSystem,
    changes: &[PlanFileChange],
    path: &Path,
) -> Result<bool, EngineError> {
    for change in changes {
        if change.state != ChangeState::Started.code() && change.state != ChangeState::Done.code() {
            continue;
        }
        if path_matches(change, path)? {
            if change.state == ChangeState::Done.code() {
                return Ok(true);
            }
            if recorded_new_state(fs, change)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn recorded_new_state(fs: &dyn FileSystem, change: &PlanFileChange) -> Result<bool, EngineError> {
    let kind = ChangeKind::from_code(change.kind);
    match kind {
        Some(ChangeKind::Rename | ChangeKind::AddHardLink | ChangeKind::CopyToVolume) => {
            let Some(bytes) = change.new_path.as_deref() else {
                return Ok(false);
            };
            let path = stored_to_path(bytes)?;
            Ok(fs.metadata(&path).is_ok())
        }
        Some(
            ChangeKind::MoveToTrash | ChangeKind::DeletePermanently | ChangeKind::RemoveOldName,
        ) => {
            let Some(bytes) = change.old_path.as_deref() else {
                return Ok(false);
            };
            let path = stored_to_path(bytes)?;
            Ok(fs.metadata(&path).is_err())
        }
        _ => Ok(true),
    }
}

fn mark_out_of_date(store: &Store, changes: &[PlanFileChange], id: i64) -> Result<(), EngineError> {
    store
        .journal()
        .set_change_approval(id, Approval::OutOfDate)?;
    for change in changes {
        if change.depends_on == Some(id) {
            store
                .journal()
                .set_change_approval(change.id, Approval::OutOfDate)?;
        }
    }
    Ok(())
}

fn planned_path_set(changes: &[PlanFileChange]) -> Result<BTreeSet<PathBuf>, EngineError> {
    let mut set = BTreeSet::new();
    for change in changes {
        if let Some(bytes) = &change.old_path {
            set.insert(stored_to_path(bytes)?);
        }
        if let Some(bytes) = &change.new_path {
            set.insert(stored_to_path(bytes)?);
        }
    }
    Ok(set)
}

fn path_matches(change: &PlanFileChange, path: &Path) -> Result<bool, EngineError> {
    if let Some(bytes) = &change.old_path
        && stored_to_path(bytes)? == path
    {
        return Ok(true);
    }
    if let Some(bytes) = &change.new_path
        && stored_to_path(bytes)? == path
    {
        return Ok(true);
    }
    Ok(false)
}

fn plan_folders(store: &Store, plan_id: [u8; 16]) -> Result<Vec<PathBuf>, EngineError> {
    let changes = store.journal().reader()?.plan_file_changes(&plan_id)?;
    let mut folders = BTreeSet::new();
    for change in changes {
        for bytes in [change.old_path, change.new_path].into_iter().flatten() {
            let path = stored_to_path(&bytes)?;
            if let Some(parent) = path.parent() {
                folders.insert(parent.to_path_buf());
            }
        }
    }
    Ok(folders.into_iter().collect())
}

fn watch_wanted(store: &Store, plan: &dataman_store::PlanRow, no_watch: bool) -> bool {
    if no_watch {
        return false;
    }
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&plan.config_json)
        && value.get("watch_folders") == Some(&serde_json::Value::Bool(false))
    {
        return false;
    }
    store
        .data_dir()
        .load_config()
        .ok()
        .and_then(|loaded| match loaded {
            dataman_store::Loaded::Current(config) => Some(config.plan.watch_folders),
            _ => None,
        })
        .unwrap_or(true)
}

fn free_space_ok(fs: &dyn FileSystem, folders: &[PathBuf]) -> bool {
    for folder in folders {
        if let Ok(Some(free)) = fs.free_bytes(folder)
            && free < 1024 * 1024
        {
            return false;
        }
    }
    true
}

fn plan_paused(store: &Store, plan_id: [u8; 16]) -> Result<bool, EngineError> {
    Ok(store
        .journal()
        .reader()?
        .plan(&plan_id)?
        .is_some_and(|plan| plan.state == PlanState::Paused.code()))
}

fn flush_parents(fs: &dyn FileSystem, change: &PlanFileChange) -> Result<(), EngineError> {
    for bytes in [change.old_path.as_deref(), change.new_path.as_deref()]
        .into_iter()
        .flatten()
    {
        let path = stored_to_path(bytes)?;
        if let Some(parent) = path.parent() {
            let _ = fs.sync_dir(parent);
        }
    }
    Ok(())
}

fn done_from_path(
    fs: &dyn FileSystem,
    id: i64,
    path: Option<&Path>,
    trash: Option<StoredPath>,
    undo: UndoState,
) -> Result<FileChangeDone, EngineError> {
    let meta = path.and_then(|path| fs.metadata(path).ok());
    Ok(FileChangeDone {
        id,
        state: ChangeState::Done,
        new_path: path.map(StoredPath::from_path).transpose()?,
        new_file_id: meta
            .as_ref()
            .and_then(|meta| meta.file_id.as_ref().map(|id| id.as_bytes().to_vec())),
        new_size: meta.as_ref().and_then(|meta| i64::try_from(meta.size).ok()),
        new_mtime_ns: meta
            .as_ref()
            .and_then(|meta| meta.mtime_ns.and_then(|value| i64::try_from(value).ok())),
        new_sha256: None,
        trash_path: trash,
        undo_state: undo,
        error_message: None,
    })
}

fn temp_copy_path(dest: &Path) -> PathBuf {
    let mut name = dest
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".dataman-tmp");
    dest.with_file_name(name)
}

fn plan_id_bytes(bytes: &[u8]) -> Result<[u8; 16], EngineError> {
    dataman_store::plan_id_from_bytes(bytes).ok_or_else(|| EngineError::PlanMissing {
        id: "invalid".to_string(),
    })
}

fn undo_target(plan: &dataman_store::PlanRow) -> Option<i64> {
    serde_json::from_str::<serde_json::Value>(&plan.config_json)
        .ok()
        .and_then(|value| {
            value
                .get("undoes_operation_id")
                .and_then(serde_json::Value::as_i64)
        })
}

fn restore_recorded_meta(
    fs: &dyn FileSystem,
    change: &PlanFileChange,
    path: &Path,
) -> Result<(), EngineError> {
    if let Some(mtime) = crate::undo::restore_mtime_ns(change) {
        let _ = fs.set_mtime(path, mtime);
    }
    if let Some(mode) = crate::undo::restore_mode(change) {
        let _ = fs.set_mode(path, mode);
    }
    Ok(())
}

fn finish_undo_marks(
    store: &Store,
    fs: &dyn FileSystem,
    plan_id: [u8; 16],
) -> Result<(), EngineError> {
    for change in store.journal().reader()?.plan_file_changes(&plan_id)? {
        if change.state == ChangeState::Done.code() && crate::undo::undo_of(&change).is_some() {
            after_undo_commit(store, fs, &change)?;
        }
    }
    Ok(())
}

fn after_undo_commit(
    store: &Store,
    fs: &dyn FileSystem,
    change: &PlanFileChange,
) -> Result<(), EngineError> {
    let Some(original_id) = crate::undo::undo_of(change) else {
        return Ok(());
    };
    if let Some(path) = change
        .new_path
        .as_deref()
        .map(stored_to_path)
        .transpose()?
        .or(change.old_path.as_deref().map(stored_to_path).transpose()?)
        && fs.metadata(&path).is_ok()
    {
        restore_recorded_meta(fs, change, &path)?;
    }
    store
        .journal()
        .mark_undo_state(original_id, UndoState::Undone, None, Some(change.id))?;
    if let Some(original) = store.journal().reader()?.file_change(original_id)?
        && let Some(previous) = crate::undo::undo_of(&original)
    {
        store
            .journal()
            .mark_undo_state(previous, UndoState::CanUndo, None, None)?;
    }
    Ok(())
}
