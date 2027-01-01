//! Build an undo plan from recorded file changes.
//!
//! Undo never changes the disk by itself. It creates a saved plan that the
//! user reviews, approves and commits through the plan engine.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use dataman_model::{
    ChangeKind, ChangeState, OperationCommand, OperationSource, PlanKind, StoredPath, UndoReason,
    UndoState,
};
use dataman_platform::{FileId, FileKind, FileSystem, TrashReceipt};
use dataman_store::{PlanFileChange, Store, path_key, plan_id_from_bytes};
use serde::Serialize;

use crate::error::EngineError;
use crate::plan::{
    CreatePlanRequest, PlanChangeDraft, PlanGroupDraft, PlanShowReport, create_plan, hash_file,
    stored_to_path,
};

/// What undo will do with one recorded change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UndoReadiness {
    /// The reverse change can run as planned.
    Ready,
    /// The disk changed; the user can skip or restore beside a clash.
    NeedsChoice,
    /// Undo is not possible for this file.
    NotPossible,
}

/// How to handle a file that now sits at the original path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClashChoice {
    /// Leave the occupying file and skip this undo.
    Skip,
    /// Restore beside it under a numbered name.
    Rename,
}

/// Inputs for `history undo`.
#[derive(Debug, Clone)]
pub struct UndoRequest {
    /// Operation number to reverse.
    pub id: i64,
    /// Groups to undo. Empty means every group.
    pub groups: Vec<i64>,
    /// Files to undo. Empty means every selected file.
    pub files: Vec<PathBuf>,
    /// What to do when the original path is occupied.
    pub on_clash: ClashChoice,
    /// Include later operations that changed the same files.
    pub include_later: bool,
    /// Watch folders while the undo plan is open.
    pub watch_folders: bool,
    /// Front end.
    pub source: OperationSource,
    /// Application version.
    pub app_version: String,
}

/// One assessed file in an undo preview.
#[derive(Debug, Clone, Serialize)]
pub struct UndoItem {
    /// Original change id.
    pub change_id: i64,
    /// Group id, if any.
    pub group_id: Option<i64>,
    /// Display path.
    pub path: String,
    /// ready, needs_choice or not_possible.
    pub readiness: String,
    /// Why, when not ready.
    pub reason: Option<String>,
    /// True when this item undoes a later operation first.
    pub later: bool,
}

/// Result of creating an undo plan.
#[derive(Debug, Clone, Serialize)]
pub struct UndoPlanReport {
    /// Saved undo plan.
    pub plan: PlanShowReport,
    /// Assessed files, including ones that cannot be undone.
    pub items: Vec<UndoItem>,
    /// Files that will be reversed.
    pub ready: usize,
    /// Files that need a choice.
    pub needs_choice: usize,
    /// Files that cannot be undone.
    pub not_possible: usize,
}

/// Preview undo without writing a plan.
///
/// # Errors
///
/// Returns [`EngineError`] when the operation is missing or has no details.
pub fn preview_undo(
    store: &Store,
    fs: &dyn FileSystem,
    request: &UndoRequest,
) -> Result<Vec<UndoItem>, EngineError> {
    let selected = select_changes(store, request)?;
    let mut items = Vec::new();
    for change in selected {
        items.push(assess(store, fs, &change, request)?);
    }
    Ok(items)
}

/// Create a saved undo plan. Disk files stay unchanged until the plan is committed.
///
/// # Errors
///
/// Returns [`EngineError`] when the operation cannot be undone or the journal
/// cannot record the plan.
pub fn create_undo_plan(
    store: &Store,
    fs: &dyn FileSystem,
    request: UndoRequest,
) -> Result<UndoPlanReport, EngineError> {
    crate::plan::require_changes(store)?;
    let selected = select_changes(store, &request)?;
    let mut items = Vec::new();
    let mut drafts = Vec::new();
    let mut groups = Vec::new();
    let mut group_index = std::collections::BTreeMap::new();
    for change in &selected {
        let item = assess(store, fs, change, &request)?;
        let include = match item_readiness(&item) {
            UndoReadiness::Ready => true,
            UndoReadiness::NeedsChoice => request.on_clash == ClashChoice::Rename,
            UndoReadiness::NotPossible => false,
        };
        items.push(item);
        if !include {
            continue;
        }
        if let Some(group_id) = change.group_id
            && !group_index.contains_key(&group_id)
        {
            let title = store
                .journal()
                .reader()?
                .plan_groups(&plan_bytes(&change.plan_id)?)?
                .into_iter()
                .find(|group| group.id == group_id)
                .map(|group| group.title)
                .unwrap_or_else(|| format!("group {group_id}"));
            group_index.insert(group_id, groups.len());
            groups.push(PlanGroupDraft {
                title,
                reason: "undo".to_string(),
            });
        }
        let later_pending = request.include_later
            && change.operation_id == Some(request.id)
            && selected
                .iter()
                .any(|other| other.operation_id != Some(request.id));
        if let Some(draft) = reverse_draft(store, fs, change, &request, later_pending)? {
            drafts.push((change.id, change.group_id, draft));
        }
    }
    if drafts.is_empty() {
        return Err(EngineError::NothingToUndo { id: request.id });
    }
    // Reverse later changes first: drafts were collected oldest-later first
    // from `select_changes`, so reverse the list.
    drafts.reverse();
    let mut changes = Vec::new();
    for (index, (original_id, group_id, mut draft)) in drafts.into_iter().enumerate() {
        draft.group = group_id.and_then(|id| group_index.get(&id).copied());
        if index > 0 {
            draft.depends_on_sequence = Some(i64::try_from(index).unwrap_or(1));
        }
        let mut meta = serde_json::json!({
            "undo_of": original_id,
        });
        if let Some(existing) = draft.meta_json.as_deref()
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(existing)
        {
            meta = value;
            meta["undo_of"] = serde_json::json!(original_id);
        }
        draft.meta_json = Some(meta.to_string());
        changes.push(draft);
    }
    let plan = create_plan(
        store,
        fs,
        CreatePlanRequest {
            kind: PlanKind::Undo,
            groups,
            changes,
            allow_application: true,
            watch_folders: request.watch_folders,
            source: request.source,
            app_version: request.app_version.clone(),
            extra_config: Some(serde_json::json!({
                "undoes_operation_id": request.id,
            })),
            command: Some(OperationCommand::Undo),
        },
    )?;
    let ready = items
        .iter()
        .filter(|item| item.readiness == "ready")
        .count();
    let needs_choice = items
        .iter()
        .filter(|item| item.readiness == "needs_choice")
        .count();
    let not_possible = items
        .iter()
        .filter(|item| item.readiness == "not_possible")
        .count();
    Ok(UndoPlanReport {
        plan,
        items,
        ready,
        needs_choice,
        not_possible,
    })
}

fn item_readiness(item: &UndoItem) -> UndoReadiness {
    match item.readiness.as_str() {
        "needs_choice" => UndoReadiness::NeedsChoice,
        "not_possible" => UndoReadiness::NotPossible,
        _ => UndoReadiness::Ready,
    }
}

fn select_changes(
    store: &Store,
    request: &UndoRequest,
) -> Result<Vec<PlanFileChange>, EngineError> {
    let reader = store.journal().reader()?;
    let detail = reader
        .operation_detail(request.id)?
        .ok_or(EngineError::HistoryMissing { id: request.id })?;
    if detail.details_removed_ms.is_some() {
        return Err(EngineError::DetailsRemoved { id: request.id });
    }
    let plan_id = resolve_plan_id(store, request.id, detail.plan_id.as_deref())?;
    let mut changes = reader.done_file_changes(&plan_id)?;
    changes.retain(|change| {
        change.undo_state == UndoState::CanUndo.code()
            || change.undo_state == UndoState::Conflict.code()
            || (change.undo_state == UndoState::CannotUndo.code()
                && ChangeKind::from_code(change.kind) == Some(ChangeKind::DeletePermanently))
    });
    if !request.groups.is_empty() {
        changes.retain(|change| {
            change
                .group_id
                .is_some_and(|group| request.groups.contains(&group))
        });
    }
    if !request.files.is_empty() {
        changes.retain(|change| file_selected(change, &request.files));
    }
    if request.include_later {
        let mut extra = Vec::new();
        let mut seen: HashSet<i64> = changes.iter().map(|change| change.id).collect();
        for change in &changes {
            let keys = path_keys(change);
            for later in reader.later_changes_for_paths(change.id, &keys)? {
                if seen.insert(later.id)
                    && later.undo_state != UndoState::Undone.code()
                    && later.state == ChangeState::Done.code()
                {
                    extra.push(later);
                }
            }
        }
        extra.extend(changes);
        extra.sort_by_key(|change| change.id);
        extra.dedup_by_key(|change| change.id);
        changes = extra;
    }
    Ok(changes)
}

fn resolve_plan_id(
    store: &Store,
    operation_id: i64,
    plan_bytes: Option<&[u8]>,
) -> Result<[u8; 16], EngineError> {
    if let Some(bytes) = plan_bytes
        && let Some(id) = plan_id_from_bytes(bytes)
    {
        return Ok(id);
    }
    let reader = store.journal().reader()?;
    let changes = reader.file_changes_for_operation(operation_id)?;
    if let Some(change) = changes.first()
        && let Some(id) = plan_id_from_bytes(&change.plan_id)
    {
        return Ok(id);
    }
    Err(EngineError::NothingToUndo { id: operation_id })
}

fn file_selected(change: &PlanFileChange, files: &[PathBuf]) -> bool {
    files.iter().any(|wanted| {
        path_equals(change.old_path.as_deref(), wanted)
            || path_equals(change.new_path.as_deref(), wanted)
            || path_equals(change.trash_path.as_deref(), wanted)
    })
}

fn path_equals(stored: Option<&[u8]>, wanted: &Path) -> bool {
    stored
        .and_then(|bytes| stored_to_path(bytes).ok())
        .is_some_and(|path| path == wanted)
}

fn path_keys(change: &PlanFileChange) -> Vec<i64> {
    let mut keys = BTreeSet::new();
    if let Some(key) = change.old_path_key {
        keys.insert(key);
    }
    if let Some(key) = change.new_path_key {
        keys.insert(key);
    }
    if let Some(bytes) = &change.old_path {
        keys.insert(path_key(bytes));
    }
    if let Some(bytes) = &change.new_path {
        keys.insert(path_key(bytes));
    }
    keys.into_iter().collect()
}

fn assess(
    store: &Store,
    fs: &dyn FileSystem,
    change: &PlanFileChange,
    request: &UndoRequest,
) -> Result<UndoItem, EngineError> {
    let path = display_path(change);
    let later = change.operation_id.is_some_and(|id| id != request.id) && request.include_later;
    if change.undo_state == UndoState::Undone.code() {
        return Ok(item(
            change,
            path,
            UndoReadiness::NotPossible,
            Some("already undone".to_string()),
            later,
        ));
    }
    let kind = ChangeKind::from_code(change.kind);
    match kind {
        Some(ChangeKind::Rename | ChangeKind::CopyToVolume | ChangeKind::AddHardLink) => {
            assess_moved(fs, change, path, later, request.on_clash)
        }
        Some(ChangeKind::RemoveOldName) => assess_remove_old_name(fs, change, path, later),
        Some(ChangeKind::MoveToTrash) => assess_trash(store, fs, change, path, later),
        Some(ChangeKind::DeletePermanently) => assess_delete(fs, change, path, later),
        Some(ChangeKind::WritePatch) => assess_patch(fs, change, path, later),
        Some(ChangeKind::CreateFolder) => assess_created_folder(fs, change, path, later),
        Some(ChangeKind::RemoveEmptyFolder) => assess_removed_folder(fs, change, path, later),
        Some(ChangeKind::RestoreFromTrash | ChangeKind::RestoreCopy | ChangeKind::RestorePatch) => {
            assess_moved(fs, change, path, later, request.on_clash)
        }
        None => Ok(item(
            change,
            path,
            UndoReadiness::NotPossible,
            Some("unknown change".to_string()),
            later,
        )),
    }
}

fn assess_moved(
    fs: &dyn FileSystem,
    change: &PlanFileChange,
    path: String,
    later: bool,
    on_clash: ClashChoice,
) -> Result<UndoItem, EngineError> {
    let current = current_location(fs, change)?;
    let Some(current) = current else {
        if drive_missing(fs, change) {
            return Ok(item(
                change,
                path,
                UndoReadiness::NotPossible,
                Some("drive not connected".to_string()),
                later,
            ));
        }
        return Ok(item(
            change,
            path,
            UndoReadiness::NotPossible,
            Some("file is missing".to_string()),
            later,
        ));
    };
    let _ = current;
    if let Some(old) = change.old_path.as_deref().map(stored_to_path).transpose()?
        && fs.metadata(&old).is_ok()
        && ChangeKind::from_code(change.kind) != Some(ChangeKind::AddHardLink)
    {
        let reason = if on_clash == ClashChoice::Rename {
            "original path is occupied; restore beside it".to_string()
        } else {
            "original path is occupied".to_string()
        };
        return Ok(item(
            change,
            path,
            UndoReadiness::NeedsChoice,
            Some(reason),
            later,
        ));
    }
    Ok(item(change, path, UndoReadiness::Ready, None, later))
}

fn assess_remove_old_name(
    fs: &dyn FileSystem,
    change: &PlanFileChange,
    path: String,
    later: bool,
) -> Result<UndoItem, EngineError> {
    let Some(new_path) = change.new_path.as_deref().map(stored_to_path).transpose()? else {
        return Ok(item(
            change,
            path,
            UndoReadiness::NotPossible,
            Some("new name is missing".to_string()),
            later,
        ));
    };
    if fs.metadata(&new_path).is_err() {
        return Ok(item(
            change,
            path,
            UndoReadiness::NotPossible,
            Some("file is missing".to_string()),
            later,
        ));
    }
    if let Some(old) = change.old_path.as_deref().map(stored_to_path).transpose()?
        && fs.metadata(&old).is_ok()
    {
        return Ok(item(
            change,
            path,
            UndoReadiness::NeedsChoice,
            Some("original path is occupied".to_string()),
            later,
        ));
    }
    Ok(item(change, path, UndoReadiness::Ready, None, later))
}

fn assess_trash(
    store: &Store,
    fs: &dyn FileSystem,
    change: &PlanFileChange,
    path: String,
    later: bool,
) -> Result<UndoItem, EngineError> {
    if trash_receipt(fs, change)?.is_some() {
        if let Some(old) = change.old_path.as_deref().map(stored_to_path).transpose()?
            && fs.metadata(&old).is_ok()
        {
            return Ok(item(
                change,
                path,
                UndoReadiness::NeedsChoice,
                Some("original path is occupied".to_string()),
                later,
            ));
        }
        return Ok(item(change, path, UndoReadiness::Ready, None, later));
    }
    if identical_copy(store, fs, change)?.is_some() {
        return Ok(item(change, path, UndoReadiness::Ready, None, later));
    }
    Ok(item(
        change,
        path,
        UndoReadiness::NotPossible,
        Some(reason_name(UndoReason::TrashEmptied).to_string()),
        later,
    ))
}

fn assess_delete(
    fs: &dyn FileSystem,
    change: &PlanFileChange,
    path: String,
    later: bool,
) -> Result<UndoItem, EngineError> {
    if identical_copy_on_disk(fs, change)?.is_some() {
        if let Some(old) = change.old_path.as_deref().map(stored_to_path).transpose()?
            && fs.metadata(&old).is_ok()
        {
            return Ok(item(
                change,
                path,
                UndoReadiness::NeedsChoice,
                Some("original path is occupied".to_string()),
                later,
            ));
        }
        return Ok(item(change, path, UndoReadiness::Ready, None, later));
    }
    Ok(item(
        change,
        path,
        UndoReadiness::NotPossible,
        Some(reason_name(UndoReason::NoCopyLeft).to_string()),
        later,
    ))
}

fn assess_patch(
    fs: &dyn FileSystem,
    change: &PlanFileChange,
    path: String,
    later: bool,
) -> Result<UndoItem, EngineError> {
    let patch = change.new_path.as_deref().map(stored_to_path).transpose()?;
    if patch.as_ref().is_some_and(|path| fs.metadata(path).is_ok()) {
        return Ok(item(change, path, UndoReadiness::Ready, None, later));
    }
    let original = change.old_path.as_deref().map(stored_to_path).transpose()?;
    if original
        .as_ref()
        .is_some_and(|path| fs.metadata(path).is_ok())
    {
        return Ok(item(change, path, UndoReadiness::Ready, None, later));
    }
    Ok(item(
        change,
        path,
        UndoReadiness::NotPossible,
        Some("patch and original are missing".to_string()),
        later,
    ))
}

fn assess_created_folder(
    fs: &dyn FileSystem,
    change: &PlanFileChange,
    path: String,
    later: bool,
) -> Result<UndoItem, EngineError> {
    let folder = change
        .new_path
        .as_deref()
        .or(change.old_path.as_deref())
        .map(stored_to_path)
        .transpose()?;
    let Some(folder) = folder else {
        return Ok(item(
            change,
            path,
            UndoReadiness::NotPossible,
            Some("folder path is missing".to_string()),
            later,
        ));
    };
    match fs.metadata(&folder) {
        Ok(meta) if meta.kind == FileKind::Directory => {
            Ok(item(change, path, UndoReadiness::Ready, None, later))
        }
        _ => Ok(item(
            change,
            path,
            UndoReadiness::NotPossible,
            Some("folder is missing".to_string()),
            later,
        )),
    }
}

fn assess_removed_folder(
    fs: &dyn FileSystem,
    change: &PlanFileChange,
    path: String,
    later: bool,
) -> Result<UndoItem, EngineError> {
    let folder = change
        .old_path
        .as_deref()
        .or(change.new_path.as_deref())
        .map(stored_to_path)
        .transpose()?;
    if folder
        .as_ref()
        .is_some_and(|path| fs.metadata(path).is_ok())
    {
        return Ok(item(
            change,
            path,
            UndoReadiness::NeedsChoice,
            Some("original path is occupied".to_string()),
            later,
        ));
    }
    Ok(item(change, path, UndoReadiness::Ready, None, later))
}

fn reverse_draft(
    store: &Store,
    fs: &dyn FileSystem,
    change: &PlanFileChange,
    request: &UndoRequest,
    later_pending: bool,
) -> Result<Option<PlanChangeDraft>, EngineError> {
    let kind = ChangeKind::from_code(change.kind);
    let old_path = change.old_path.as_deref().map(stored_to_path).transpose()?;
    let new_path = change.new_path.as_deref().map(stored_to_path).transpose()?;
    let restore_meta = restore_meta_json(change);
    match kind {
        Some(ChangeKind::Rename) => {
            let from = reverse_from(fs, change, new_path.clone(), later_pending)?;
            let mut to = old_path.clone();
            if let Some(dest) = &to
                && fs.metadata(dest).is_ok()
                && request.on_clash == ClashChoice::Rename
            {
                to = Some(clash_name(dest));
            }
            Ok(Some(PlanChangeDraft {
                group: None,
                depends_on_sequence: None,
                kind: ChangeKind::Rename,
                old_path: from,
                new_path: to,
                keeper_path: None,
                meta_json: restore_meta,

                clash_style: None,
            }))
        }
        Some(ChangeKind::CopyToVolume | ChangeKind::RestoreCopy) => {
            let from = reverse_from(fs, change, new_path.clone(), later_pending)?;
            let mut to = old_path.clone();
            if let Some(dest) = &to
                && fs.metadata(dest).is_ok()
                && request.on_clash == ClashChoice::Rename
            {
                to = Some(clash_name(dest));
            }
            Ok(Some(PlanChangeDraft {
                group: None,
                depends_on_sequence: None,
                kind: ChangeKind::CopyToVolume,
                old_path: from,
                new_path: to,
                keeper_path: None,
                meta_json: restore_meta,

                clash_style: None,
            }))
        }
        Some(ChangeKind::AddHardLink) => Ok(Some(PlanChangeDraft {
            group: None,
            depends_on_sequence: None,
            kind: ChangeKind::RemoveOldName,
            old_path: new_path,
            new_path: old_path,
            keeper_path: None,
            meta_json: restore_meta,

            clash_style: None,
        })),
        Some(ChangeKind::RemoveOldName) => {
            let mut to = old_path;
            if let Some(dest) = &to
                && fs.metadata(dest).is_ok()
                && request.on_clash == ClashChoice::Rename
            {
                to = Some(clash_name(dest));
            }
            Ok(Some(PlanChangeDraft {
                group: None,
                depends_on_sequence: None,
                kind: ChangeKind::AddHardLink,
                old_path: new_path,
                new_path: to,
                keeper_path: None,
                meta_json: restore_meta,

                clash_style: None,
            }))
        }
        Some(ChangeKind::MoveToTrash | ChangeKind::RestoreFromTrash) => {
            if trash_receipt(fs, change)?.is_some() {
                let trash = change
                    .trash_path
                    .as_deref()
                    .map(stored_to_path)
                    .transpose()?
                    .or_else(|| {
                        trash_receipt(fs, change)
                            .ok()
                            .flatten()
                            .and_then(|receipt| receipt.trash_path)
                    });
                let mut dest = old_path;
                if let Some(path) = &dest
                    && fs.metadata(path).is_ok()
                    && request.on_clash == ClashChoice::Rename
                {
                    dest = Some(clash_name(path));
                }
                Ok(Some(PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind: ChangeKind::RestoreFromTrash,
                    old_path: trash,
                    new_path: dest,
                    keeper_path: None,
                    meta_json: restore_meta,

                    clash_style: None,
                }))
            } else if let Some(copy) = identical_copy(store, fs, change)? {
                Ok(Some(restore_copy_draft(
                    copy, old_path, change, request, fs,
                )?))
            } else {
                Ok(None)
            }
        }
        Some(ChangeKind::DeletePermanently) => {
            if let Some(copy) = identical_copy_on_disk(fs, change)? {
                Ok(Some(restore_copy_draft(
                    copy, old_path, change, request, fs,
                )?))
            } else {
                Ok(None)
            }
        }
        Some(ChangeKind::WritePatch) => {
            if old_path
                .as_ref()
                .is_some_and(|path| fs.metadata(path).is_err())
                && new_path
                    .as_ref()
                    .is_some_and(|path| fs.metadata(path).is_ok())
            {
                Ok(Some(PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind: ChangeKind::RestorePatch,
                    old_path: new_path,
                    new_path: old_path,
                    keeper_path: change
                        .keeper_path
                        .as_deref()
                        .map(stored_to_path)
                        .transpose()?,
                    meta_json: restore_meta,

                    clash_style: None,
                }))
            } else {
                Ok(Some(PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind: ChangeKind::DeletePermanently,
                    old_path: new_path,
                    new_path: None,
                    keeper_path: None,
                    meta_json: restore_meta,

                    clash_style: None,
                }))
            }
        }
        Some(ChangeKind::RestorePatch) => Ok(Some(PlanChangeDraft {
            group: None,
            depends_on_sequence: None,
            kind: ChangeKind::WritePatch,
            old_path: new_path,
            new_path: old_path,
            keeper_path: change
                .keeper_path
                .as_deref()
                .map(stored_to_path)
                .transpose()?,
            meta_json: restore_meta,

            clash_style: None,
        })),
        Some(ChangeKind::CreateFolder) => Ok(Some(PlanChangeDraft {
            group: None,
            depends_on_sequence: None,
            kind: ChangeKind::RemoveEmptyFolder,
            old_path: new_path.or(old_path),
            new_path: None,
            keeper_path: None,
            meta_json: restore_meta,

            clash_style: None,
        })),
        Some(ChangeKind::RemoveEmptyFolder) => Ok(Some(PlanChangeDraft {
            group: None,
            depends_on_sequence: None,
            kind: ChangeKind::CreateFolder,
            old_path: None,
            new_path: old_path.or(new_path),
            keeper_path: None,
            meta_json: restore_meta,

            clash_style: None,
        })),
        None => Ok(None),
    }
}

fn restore_copy_draft(
    copy: PathBuf,
    dest: Option<PathBuf>,
    change: &PlanFileChange,
    request: &UndoRequest,
    fs: &dyn FileSystem,
) -> Result<PlanChangeDraft, EngineError> {
    let mut to = dest;
    if let Some(path) = &to
        && fs.metadata(path).is_ok()
        && request.on_clash == ClashChoice::Rename
    {
        to = Some(clash_name(path));
    }
    Ok(PlanChangeDraft {
        group: None,
        depends_on_sequence: None,
        kind: ChangeKind::RestoreCopy,
        old_path: Some(copy),
        new_path: to,
        keeper_path: None,
        meta_json: restore_meta_json(change),

        clash_style: None,
    })
}

fn restore_meta_json(change: &PlanFileChange) -> Option<String> {
    Some(
        serde_json::json!({
            "undo_of": change.id,
            "restore_mtime_ns": change.old_mtime_ns,
            "restore_mode": change
                .old_meta_json
                .as_deref()
                .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
                .and_then(|value| value.get("mode").and_then(serde_json::Value::as_u64)),
            "original_kind": change.kind,
        })
        .to_string(),
    )
}

fn reverse_from(
    fs: &dyn FileSystem,
    change: &PlanFileChange,
    recorded: Option<PathBuf>,
    later_pending: bool,
) -> Result<Option<PathBuf>, EngineError> {
    if later_pending {
        return Ok(recorded);
    }
    Ok(current_location(fs, change)?.or(recorded))
}

fn current_location(
    fs: &dyn FileSystem,
    change: &PlanFileChange,
) -> Result<Option<PathBuf>, EngineError> {
    if let Some(bytes) = change.new_path.as_deref() {
        let path = stored_to_path(bytes)?;
        if identity_matches(
            fs,
            &path,
            change
                .new_file_id
                .as_deref()
                .or(change.old_file_id.as_deref()),
        ) {
            return Ok(Some(path));
        }
        if fs.metadata(&path).is_ok()
            && change.new_file_id.is_none()
            && change.old_file_id.is_none()
        {
            return Ok(Some(path));
        }
    }
    if let Some(found) = find_by_identity(fs, change)? {
        return Ok(Some(found));
    }
    if let Some(found) = find_by_hash(fs, change)? {
        return Ok(Some(found));
    }
    Ok(None)
}

fn identity_matches(fs: &dyn FileSystem, path: &Path, expected: Option<&[u8]>) -> bool {
    let Ok(meta) = fs.metadata(path) else {
        return false;
    };
    match (expected, meta.file_id.as_ref()) {
        (Some(expected), Some(found)) => found.as_bytes() == expected,
        (None, _) => true,
        _ => false,
    }
}

fn find_by_identity(
    fs: &dyn FileSystem,
    change: &PlanFileChange,
) -> Result<Option<PathBuf>, EngineError> {
    let Some(expected) = change
        .new_file_id
        .as_deref()
        .or(change.old_file_id.as_deref())
    else {
        return Ok(None);
    };
    for folder in search_folders(change)? {
        let Ok(entries) = fs.read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            if entry
                .meta
                .file_id
                .as_ref()
                .is_some_and(|id| id.as_bytes() == expected)
            {
                return Ok(Some(entry.path));
            }
        }
    }
    Ok(None)
}

fn find_by_hash(
    fs: &dyn FileSystem,
    change: &PlanFileChange,
) -> Result<Option<PathBuf>, EngineError> {
    let Some(expected) = change
        .new_sha256
        .as_deref()
        .or(change.old_sha256.as_deref())
    else {
        return Ok(None);
    };
    for folder in search_folders(change)? {
        let Ok(entries) = fs.read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            if entry.meta.kind != FileKind::File {
                continue;
            }
            if let Ok(hash) = hash_file(fs, &entry.path)
                && hash.as_slice() == expected
            {
                return Ok(Some(entry.path));
            }
        }
    }
    Ok(None)
}

fn search_folders(change: &PlanFileChange) -> Result<Vec<PathBuf>, EngineError> {
    let mut folders = BTreeSet::new();
    for bytes in [
        change.old_path.as_deref(),
        change.new_path.as_deref(),
        change.keeper_path.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let path = stored_to_path(bytes)?;
        if let Some(parent) = path.parent() {
            folders.insert(parent.to_path_buf());
        }
    }
    Ok(folders.into_iter().collect())
}

fn trash_receipt(
    fs: &dyn FileSystem,
    change: &PlanFileChange,
) -> Result<Option<TrashReceipt>, EngineError> {
    if let Some(bytes) = change.trash_path.as_deref() {
        let trash = stored_to_path(bytes)?;
        if fs.metadata(&trash).is_ok() {
            let original = change
                .old_path
                .as_deref()
                .map(stored_to_path)
                .transpose()?
                .unwrap_or_else(|| trash.clone());
            return Ok(Some(TrashReceipt {
                original,
                trash_path: Some(trash),
                file_id: change
                    .new_file_id
                    .as_ref()
                    .or(change.old_file_id.as_ref())
                    .map(|bytes| FileId::from_bytes(bytes.clone())),
            }));
        }
    }
    let Some(old) = change.old_path.as_deref().map(stored_to_path).transpose()? else {
        return Ok(None);
    };
    let expected = change
        .new_file_id
        .as_ref()
        .or(change.old_file_id.as_ref())
        .map(|bytes| FileId::from_bytes(bytes.clone()));
    Ok(fs.find_in_trash(&old, expected.as_ref())?)
}

fn identical_copy(
    store: &Store,
    fs: &dyn FileSystem,
    change: &PlanFileChange,
) -> Result<Option<PathBuf>, EngineError> {
    if let Some(found) = identical_copy_on_disk(fs, change)? {
        return Ok(Some(found));
    }
    let _ = store;
    Ok(None)
}

fn identical_copy_on_disk(
    fs: &dyn FileSystem,
    change: &PlanFileChange,
) -> Result<Option<PathBuf>, EngineError> {
    if let Some(bytes) = change.keeper_path.as_deref() {
        let keeper = stored_to_path(bytes)?;
        if hash_matches(fs, &keeper, change.old_sha256.as_deref()) {
            return Ok(Some(keeper));
        }
    }
    find_by_hash(fs, change)
}

fn hash_matches(fs: &dyn FileSystem, path: &Path, expected: Option<&[u8]>) -> bool {
    let Some(expected) = expected else {
        return fs.metadata(path).is_ok();
    };
    hash_file(fs, path)
        .ok()
        .is_some_and(|hash| hash.as_slice() == expected)
}

fn drive_missing(fs: &dyn FileSystem, change: &PlanFileChange) -> bool {
    let path = change
        .new_path
        .as_deref()
        .or(change.old_path.as_deref())
        .and_then(|bytes| stored_to_path(bytes).ok());
    path.is_some_and(|path| fs.device_for_path(&path).is_err())
}

fn clash_name(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let ext = path
        .extension()
        .map(|name| format!(".{}", name.to_string_lossy()))
        .unwrap_or_default();
    for n in 2..10_000 {
        let candidate = parent.join(format!("{stem} ({n}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{stem} (undo){ext}"))
}

fn display_path(change: &PlanFileChange) -> String {
    change
        .new_path
        .as_deref()
        .or(change.old_path.as_deref())
        .and_then(|bytes| StoredPath::from_stored_bytes(bytes.to_vec()).ok())
        .map(|path| path.to_display_string())
        .unwrap_or_default()
}

fn item(
    change: &PlanFileChange,
    path: String,
    readiness: UndoReadiness,
    reason: Option<String>,
    later: bool,
) -> UndoItem {
    UndoItem {
        change_id: change.id,
        group_id: change.group_id,
        path,
        readiness: match readiness {
            UndoReadiness::Ready => "ready",
            UndoReadiness::NeedsChoice => "needs_choice",
            UndoReadiness::NotPossible => "not_possible",
        }
        .to_string(),
        reason,
        later,
    }
}

fn reason_name(reason: UndoReason) -> &'static str {
    match reason {
        UndoReason::TrashEmptied => "trash emptied",
        UndoReason::NoCopyLeft => "no identical copy left",
        UndoReason::EditedSince => "edited since",
        UndoReason::DriveNotConnected => "drive not connected",
        UndoReason::KeeperEdited => "keeper edited",
    }
}

fn plan_bytes(bytes: &[u8]) -> Result<[u8; 16], EngineError> {
    plan_id_from_bytes(bytes).ok_or_else(|| EngineError::PlanMissing {
        id: "invalid".to_string(),
    })
}

/// Original change id stored on an undo plan item.
#[must_use]
pub fn undo_of(change: &PlanFileChange) -> Option<i64> {
    change
        .old_meta_json
        .as_deref()
        .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
        .and_then(|value| value.get("undo_of").and_then(serde_json::Value::as_i64))
}

/// Restore mtime stored on an undo plan item.
#[must_use]
pub fn restore_mtime_ns(change: &PlanFileChange) -> Option<i128> {
    change
        .old_meta_json
        .as_deref()
        .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
        .and_then(|value| {
            value
                .get("restore_mtime_ns")
                .and_then(serde_json::Value::as_i64)
        })
        .map(i128::from)
}

/// Restore mode stored on an undo plan item.
#[must_use]
pub fn restore_mode(change: &PlanFileChange) -> Option<u32> {
    change
        .old_meta_json
        .as_deref()
        .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
        .and_then(|value| {
            value
                .get("restore_mode")
                .and_then(serde_json::Value::as_u64)
        })
        .and_then(|mode| u32::try_from(mode).ok())
}
