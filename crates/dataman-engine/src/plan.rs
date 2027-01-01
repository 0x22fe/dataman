//! Saved plans: create, list, show, edit, approve, pause and abandon.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use dataman_model::{
    Approval, ApprovalChannel, ChangeKind, ChangeState, ClashStyle, OperationCommand,
    OperationSource, OperationStatus, Origin, PlanKind, PlanState, StoredPath, SuggestionSource,
};
use dataman_platform::{DataFolderExclusion, FileKind, FileSystem};
use dataman_store::{
    ApprovalInsert, FileChangeDraft, FileChangeRetarget, OperationFinish, OperationProgress,
    OperationStart, PlanFileChange, PlanGroupInsert, PlanInsert, PlanRow, Store, parse_plan_id,
    plan_id_hex, plan_kind_name, plan_state_name,
};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::classify::origin_for;
use crate::error::EngineError;

static NEXT_PLAN: AtomicU64 = AtomicU64::new(1);

/// Batch size used by commit.
pub const COMMIT_BATCH: usize = 256;

/// One group in a plan draft.
#[derive(Debug, Clone)]
pub struct PlanGroupDraft {
    /// Title shown in review.
    pub title: String,
    /// Reason message.
    pub reason: String,
}

/// One change in a plan draft. Tests create plans this way.
#[derive(Debug, Clone)]
pub struct PlanChangeDraft {
    /// Group index in [`CreatePlanRequest::groups`], if any.
    pub group: Option<usize>,
    /// Sequence of another change this one waits for.
    pub depends_on_sequence: Option<i64>,
    /// Change kind.
    pub kind: ChangeKind,
    /// Current path, if the change starts from an existing name.
    pub old_path: Option<PathBuf>,
    /// Destination path, if the change creates or moves a name.
    pub new_path: Option<PathBuf>,
    /// Keeper that must stay, for a duplicate removal.
    pub keeper_path: Option<PathBuf>,
    /// Extra metadata JSON stored with the change. Undo records the original change id here.
    pub meta_json: Option<String>,
    /// Clash style, set only when organize renamed the file to avoid a clash.
    pub clash_style: Option<ClashStyle>,
}

/// Inputs for creating a plan. Later PRs fill this from wizards.
#[derive(Debug, Clone)]
pub struct CreatePlanRequest {
    /// Plan kind.
    pub kind: PlanKind,
    /// Groups.
    pub groups: Vec<PlanGroupDraft>,
    /// Changes.
    pub changes: Vec<PlanChangeDraft>,
    /// Allow application files.
    pub allow_application: bool,
    /// Watch folders while the plan is open.
    pub watch_folders: bool,
    /// Front end.
    pub source: OperationSource,
    /// Application version.
    pub app_version: String,
    /// Extra plan config merged into `config_json`.
    pub extra_config: Option<serde_json::Value>,
    /// Command recorded for this create. Defaults to plan.
    pub command: Option<OperationCommand>,
}

/// One plan in a list.
#[derive(Debug, Clone, Serialize)]
pub struct PlanListLine {
    /// Hex id.
    pub id: String,
    /// Kind name.
    pub kind: String,
    /// State name.
    pub state: String,
    /// Revision.
    pub revision: i64,
    /// Change count.
    pub changes: usize,
}

/// List of plans.
#[derive(Debug, Clone, Serialize)]
pub struct PlanListReport {
    /// Plans, newest first.
    pub plans: Vec<PlanListLine>,
    /// Journal operation number.
    pub operation_id: Option<i64>,
}

/// One change in a plan show report.
#[derive(Debug, Clone, Serialize)]
pub struct PlanShowChange {
    /// Sequence.
    pub sequence: i64,
    /// Kind name.
    pub kind: String,
    /// Approval name.
    pub approval: String,
    /// State name.
    pub state: String,
    /// Old path for display.
    pub old_path: Option<String>,
    /// New path for display.
    pub new_path: Option<String>,
}

/// Full plan view.
#[derive(Debug, Clone, Serialize)]
pub struct PlanShowReport {
    /// Hex id.
    pub id: String,
    /// Kind name.
    pub kind: String,
    /// State name.
    pub state: String,
    /// Revision.
    pub revision: i64,
    /// Hex digest of the exact plan.
    pub digest: String,
    /// True when a matching unused approval exists.
    pub approved: bool,
    /// Changes.
    pub changes: Vec<PlanShowChange>,
    /// Journal operation number.
    pub operation_id: Option<i64>,
}

/// Result of approve.
#[derive(Debug, Clone, Serialize)]
pub struct PlanApproveReport {
    /// Hex id.
    pub id: String,
    /// Hex digest that was stored.
    pub digest: String,
    /// Revision.
    pub revision: i64,
    /// Journal operation number.
    pub operation_id: Option<i64>,
}

/// Edit one or more changes.
#[derive(Debug, Clone)]
pub struct PlanEditRequest {
    /// Plan id hex or empty for the latest unfinished plan.
    pub id: Option<String>,
    /// Sequences to reject.
    pub reject: Vec<i64>,
    /// Sequences to mark waiting so they can be approved again.
    pub reopen: Vec<i64>,
    /// Front end.
    pub source: OperationSource,
    /// Application version.
    pub app_version: String,
}

/// Create a saved plan from explicit changes. Tests and later wizards use this.
///
/// # Errors
///
/// Returns [`EngineError`] when a safety rule refuses a path or the journal
/// cannot record the plan.
pub fn create_plan(
    store: &Store,
    fs: &dyn FileSystem,
    request: CreatePlanRequest,
) -> Result<PlanShowReport, EngineError> {
    require_changes(store)?;
    let settings = serde_json::json!({
        "command": "plan",
        "action": "create",
        "kind": plan_kind_name(request.kind.code()),
    })
    .to_string();
    let operation_id = start_changing(
        store,
        request.command.unwrap_or(OperationCommand::Plan),
        request.source,
        None,
        &settings,
        &request.app_version,
    )?;
    let id = new_plan_id();
    let mut config_value = serde_json::json!({
        "allow_application": request.allow_application,
        "watch_folders": request.watch_folders,
    });
    if let Some(extra) = &request.extra_config
        && let Some(object) = config_value.as_object_mut()
        && let Some(extra_object) = extra.as_object()
    {
        for (key, value) in extra_object {
            object.insert(key.clone(), value.clone());
        }
    }
    let config = config_value.to_string();
    store.journal().insert_plan(PlanInsert {
        id,
        kind: request.kind,
        state: PlanState::Ready,
        revision: 1,
        cataloged_ms: now_ms(),
        config_json: config,
        app_version: request.app_version.clone(),
    })?;
    let mut group_ids = Vec::new();
    for group in &request.groups {
        group_ids.push(store.journal().insert_plan_group(PlanGroupInsert {
            plan_id: id,
            title: group.title.clone(),
            reason: group.reason.clone(),
            suggested_by: SuggestionSource::User,
            confidence: None,
        })?);
    }
    let exclusion = DataFolderExclusion::capture(fs, store.data_dir().root()).ok();
    let mut sequence_to_id = std::collections::BTreeMap::new();
    for (index, change) in request.changes.iter().enumerate() {
        let sequence = i64::try_from(index + 1).unwrap_or(i64::MAX);
        check_change_safety(fs, exclusion.as_ref(), change, request.allow_application)?;
        let snapshot = snapshot_old(fs, change.old_path.as_deref())?;
        let depends_on = change
            .depends_on_sequence
            .and_then(|seq| sequence_to_id.get(&seq).copied());
        let group_id = change.group.and_then(|group| group_ids.get(group).copied());
        let row_id = store.journal().insert_file_change_draft(FileChangeDraft {
            plan_id: id,
            group_id,
            sequence,
            depends_on,
            kind: change.kind,
            approval: Approval::Waiting,
            state: ChangeState::Planned,
            old_path: change
                .old_path
                .as_ref()
                .map(StoredPath::from_path)
                .transpose()?,
            new_path: change
                .new_path
                .as_ref()
                .map(StoredPath::from_path)
                .transpose()?,
            old_file_id: snapshot.file_id,
            old_size: snapshot.size,
            old_mtime_ns: snapshot.mtime_ns,
            old_sha256: snapshot.sha256,
            old_meta_json: change.meta_json.clone().or(snapshot.meta_json),
            keeper_path: change
                .keeper_path
                .as_ref()
                .map(StoredPath::from_path)
                .transpose()?,
            clash_style: change.clash_style,
            volume_stable_key: snapshot.volume,
        })?;
        sequence_to_id.insert(sequence, row_id);
    }
    finish_changing(
        store,
        operation_id,
        OperationStatus::Finished,
        OperationProgress::default(),
        None,
    );
    show_plan(
        store,
        PlanShowRequest {
            id: Some(plan_id_hex(&id)),
            source: request.source,
            app_version: request.app_version,
            record: false,
        },
    )
}

/// Point a copied crash-test plan at another home.
#[derive(Debug, Clone)]
pub struct RelocateCopiedPlanRequest {
    /// Plan id.
    pub plan_id: String,
    /// Home the plan was prepared in.
    pub from_home: PathBuf,
    /// Home the files and journal were copied to.
    pub to_home: PathBuf,
    /// Front end.
    pub source: OperationSource,
    /// Application version.
    pub app_version: String,
}

/// Rewrite a copied plan so its paths and snapshots match `to_home`.
///
/// Crash tests prepare one home, copy it for each kill, then call this so the
/// copied journal names the copied files. Approval is stored again because the
/// digest includes paths and file identity.
///
/// # Errors
///
/// Returns [`EngineError`] when a stored path is outside `from_home` or the
/// journal cannot be updated.
pub fn relocate_copied_plan(
    store: &Store,
    fs: &dyn FileSystem,
    request: RelocateCopiedPlanRequest,
) -> Result<PlanApproveReport, EngineError> {
    require_changes(store)?;
    let plan = load_plan(store, Some(&request.plan_id))?;
    refuse_closed(&plan)?;
    let changes = store.journal().reader()?.plan_file_changes(&plan.id)?;
    let mut retargets = Vec::with_capacity(changes.len());
    for change in &changes {
        let old_path = rebase_stored_path(
            change.old_path.as_deref(),
            &request.from_home,
            &request.to_home,
        )?;
        let new_path = rebase_stored_path(
            change.new_path.as_deref(),
            &request.from_home,
            &request.to_home,
        )?;
        let keeper_path = rebase_stored_path(
            change.keeper_path.as_deref(),
            &request.from_home,
            &request.to_home,
        )?;
        let snapshot_path = old_path.as_ref().map(StoredPath::to_path_buf).transpose()?;
        let snapshot = snapshot_old(fs, snapshot_path.as_deref())?;
        retargets.push(FileChangeRetarget {
            id: change.id,
            old_path,
            new_path,
            keeper_path,
            old_file_id: snapshot.file_id,
            old_size: snapshot.size,
            old_mtime_ns: snapshot.mtime_ns,
            old_sha256: snapshot.sha256,
            old_meta_json: change.old_meta_json.clone().or(snapshot.meta_json),
            volume_stable_key: snapshot.volume,
        });
    }
    store.journal().retarget_file_changes(retargets)?;
    approve_plan(
        store,
        Some(&request.plan_id),
        ApprovalChannel::Cli,
        request.source,
        &request.app_version,
    )
}

fn rebase_stored_path(
    bytes: Option<&[u8]>,
    from_home: &Path,
    to_home: &Path,
) -> Result<Option<StoredPath>, EngineError> {
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let path = stored_to_path(bytes)?;
    let rest = path
        .strip_prefix(from_home)
        .map_err(|_| EngineError::Safety {
            message: format!("{} is outside the copied home", path.display()),
        })?;
    Ok(Some(StoredPath::from_path(to_home.join(rest))?))
}

/// Inputs for listing plans.
#[derive(Debug, Clone)]
pub struct PlanListRequest {
    /// Front end.
    pub source: OperationSource,
    /// Application version.
    pub app_version: String,
}

/// List saved plans.
///
/// # Errors
///
/// Returns [`EngineError`] when the journal cannot be read.
pub fn list_plans(store: &Store, request: PlanListRequest) -> Result<PlanListReport, EngineError> {
    let settings = serde_json::json!({ "command": "plan", "action": "list" }).to_string();
    let operation_id = start_read(store, request.source, &settings, &request.app_version);
    let reader = store.journal().reader()?;
    let mut plans = Vec::new();
    for plan in reader.list_plans()? {
        let changes = reader.plan_file_changes(&plan.id)?.len();
        plans.push(PlanListLine {
            id: plan_id_hex(&plan.id),
            kind: plan_kind_name(plan.kind).to_string(),
            state: plan_state_name(plan.state).to_string(),
            revision: plan.revision,
            changes,
        });
    }
    finish_read(store, operation_id, &plans);
    Ok(PlanListReport {
        plans,
        operation_id,
    })
}

/// Inputs for showing one plan.
#[derive(Debug, Clone)]
pub struct PlanShowRequest {
    /// Plan id. Empty means the latest unfinished plan.
    pub id: Option<String>,
    /// Front end.
    pub source: OperationSource,
    /// Application version.
    pub app_version: String,
    /// Record an operation. Create already recorded one.
    pub record: bool,
}

/// Show one plan and its digest.
///
/// # Errors
///
/// Returns [`EngineError`] when the plan is missing.
pub fn show_plan(store: &Store, request: PlanShowRequest) -> Result<PlanShowReport, EngineError> {
    let settings = serde_json::json!({ "command": "plan", "action": "show" }).to_string();
    let operation_id = if request.record {
        start_read(store, request.source, &settings, &request.app_version)
    } else {
        None
    };
    let plan = load_plan(store, request.id.as_deref())?;
    let report = show_loaded(store, &plan, operation_id)?;
    if request.record {
        finish_read(store, operation_id, &report);
    }
    Ok(report)
}

/// Approve the exact current plan.
///
/// # Errors
///
/// Returns [`EngineError`] when the plan cannot be approved.
pub fn approve_plan(
    store: &Store,
    id: Option<&str>,
    channel: ApprovalChannel,
    source: OperationSource,
    app_version: &str,
) -> Result<PlanApproveReport, EngineError> {
    require_changes(store)?;
    let plan = load_plan(store, id)?;
    refuse_closed(&plan)?;
    let settings = serde_json::json!({
        "command": "plan",
        "action": "approve",
        "id": plan_id_hex(&plan.id),
    })
    .to_string();
    let operation_id = start_changing(
        store,
        OperationCommand::Plan,
        source,
        Some(plan.id),
        &settings,
        app_version,
    )?;
    let changes = store.journal().reader()?.plan_file_changes(&plan.id)?;
    for change in &changes {
        if change.approval == Approval::Waiting.code()
            || change.approval == Approval::OutOfDate.code()
        {
            store
                .journal()
                .set_change_approval(change.id, Approval::Approved)?;
        }
    }
    let plan = load_plan(store, Some(&plan_id_hex(&plan.id)))?;
    let changes = store.journal().reader()?.plan_file_changes(&plan.id)?;
    let digest = plan_digest(&plan, &changes);
    store.journal().insert_approval(ApprovalInsert {
        plan_id: plan.id,
        revision: plan.revision,
        plan_digest: digest,
        channel,
    })?;
    finish_changing(
        store,
        operation_id,
        OperationStatus::Finished,
        OperationProgress::default(),
        None,
    );
    Ok(PlanApproveReport {
        id: plan_id_hex(&plan.id),
        digest: hex_bytes(&digest),
        revision: plan.revision,
        operation_id: Some(operation_id),
    })
}

/// Edit a plan. Any edit cancels the previous approval.
///
/// # Errors
///
/// Returns [`EngineError`] when the plan cannot be edited.
pub fn edit_plan(store: &Store, request: PlanEditRequest) -> Result<PlanShowReport, EngineError> {
    require_changes(store)?;
    let plan = load_plan(store, request.id.as_deref())?;
    refuse_closed(&plan)?;
    if plan.state == PlanState::Committing.code() {
        return Err(EngineError::PlanState {
            id: plan_id_hex(&plan.id),
            state: "committing".to_string(),
        });
    }
    let settings = serde_json::json!({
        "command": "plan",
        "action": "edit",
        "id": plan_id_hex(&plan.id),
    })
    .to_string();
    let operation_id = start_changing(
        store,
        OperationCommand::Plan,
        request.source,
        Some(plan.id),
        &settings,
        &request.app_version,
    )?;
    let changes = store.journal().reader()?.plan_file_changes(&plan.id)?;
    for change in &changes {
        if request.reject.contains(&change.sequence) {
            store
                .journal()
                .set_change_approval(change.id, Approval::Rejected)?;
        }
        if request.reopen.contains(&change.sequence) {
            store
                .journal()
                .set_change_approval(change.id, Approval::Waiting)?;
        }
    }
    store.journal().bump_plan_revision(plan.id)?;
    finish_changing(
        store,
        operation_id,
        OperationStatus::Finished,
        OperationProgress::default(),
        None,
    );
    show_plan(
        store,
        PlanShowRequest {
            id: Some(plan_id_hex(&plan.id)),
            source: request.source,
            app_version: request.app_version,
            record: false,
        },
    )
}

/// Mark a plan paused. A running commit stops after the current batch.
///
/// # Errors
///
/// Returns [`EngineError`] when the plan cannot be paused.
pub fn pause_plan(
    store: &Store,
    id: Option<&str>,
    source: OperationSource,
    app_version: &str,
) -> Result<PlanShowReport, EngineError> {
    require_changes(store)?;
    let plan = load_plan(store, id)?;
    let settings = serde_json::json!({
        "command": "plan",
        "action": "pause",
        "id": plan_id_hex(&plan.id),
    })
    .to_string();
    let operation_id = start_changing(
        store,
        OperationCommand::Plan,
        source,
        Some(plan.id),
        &settings,
        app_version,
    )?;
    store
        .journal()
        .update_plan_state(plan.id, PlanState::Paused)?;
    finish_changing(
        store,
        operation_id,
        OperationStatus::Finished,
        OperationProgress::default(),
        None,
    );
    show_plan(
        store,
        PlanShowRequest {
            id: Some(plan_id_hex(&plan.id)),
            source,
            app_version: app_version.to_string(),
            record: false,
        },
    )
}

/// Abandon a plan. Files already changed stay as they are.
///
/// # Errors
///
/// Returns [`EngineError`] when the plan cannot be abandoned.
pub fn abandon_plan(
    store: &Store,
    id: Option<&str>,
    source: OperationSource,
    app_version: &str,
) -> Result<PlanShowReport, EngineError> {
    require_changes(store)?;
    let plan = load_plan(store, id)?;
    refuse_closed(&plan)?;
    let settings = serde_json::json!({
        "command": "plan",
        "action": "abandon",
        "id": plan_id_hex(&plan.id),
    })
    .to_string();
    let operation_id = start_changing(
        store,
        OperationCommand::Plan,
        source,
        Some(plan.id),
        &settings,
        app_version,
    )?;
    store.journal().cancel_approvals(plan.id)?;
    store
        .journal()
        .update_plan_state(plan.id, PlanState::Abandoned)?;
    finish_changing(
        store,
        operation_id,
        OperationStatus::Finished,
        OperationProgress::default(),
        None,
    );
    show_plan(
        store,
        PlanShowRequest {
            id: Some(plan_id_hex(&plan.id)),
            source,
            app_version: app_version.to_string(),
            record: false,
        },
    )
}

pub(crate) fn load_plan(store: &Store, id: Option<&str>) -> Result<PlanRow, EngineError> {
    let reader = store.journal().reader()?;
    if let Some(text) = id.filter(|value| !value.is_empty()) {
        let parsed = parse_plan_id(text).ok_or_else(|| EngineError::PlanMissing {
            id: text.to_string(),
        })?;
        return reader
            .plan(&parsed)?
            .ok_or_else(|| EngineError::PlanMissing {
                id: text.to_string(),
            });
    }
    reader
        .unfinished_plans()?
        .into_iter()
        .next()
        .ok_or_else(|| EngineError::PlanMissing {
            id: "(latest)".to_string(),
        })
}

pub(crate) fn plan_digest(plan: &PlanRow, changes: &[PlanFileChange]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(plan.id);
    hasher.update(plan.revision.to_le_bytes());
    hasher.update(plan.kind.to_le_bytes());
    hasher.update(plan.config_json.as_bytes());
    for change in changes {
        hasher.update(change.sequence.to_le_bytes());
        hasher.update(change.kind.to_le_bytes());
        let rejected = i64::from(change.approval == Approval::Rejected.code());
        hasher.update(rejected.to_le_bytes());
        hash_opt_bytes(&mut hasher, change.old_path.as_deref());
        hash_opt_bytes(&mut hasher, change.new_path.as_deref());
        hash_opt_bytes(&mut hasher, change.old_file_id.as_deref());
        hasher.update(change.old_size.unwrap_or(-1).to_le_bytes());
        hasher.update(change.old_mtime_ns.unwrap_or(-1).to_le_bytes());
        hash_opt_bytes(&mut hasher, change.old_sha256.as_deref());
        hash_opt_bytes(&mut hasher, change.keeper_path.as_deref());
        hasher.update(change.depends_on.unwrap_or(-1).to_le_bytes());
    }
    hasher.finalize().into()
}

pub(crate) fn hex_bytes(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

pub(crate) fn parse_digest(text: &str) -> Option<[u8; 32]> {
    let text = text.trim();
    if text.len() != 64 {
        return None;
    }
    let mut digest = [0_u8; 32];
    for (index, chunk) in text.as_bytes().chunks(2).enumerate() {
        let hex = std::str::from_utf8(chunk).ok()?;
        digest[index] = u8::from_str_radix(hex, 16).ok()?;
    }
    Some(digest)
}

pub(crate) fn hash_file(fs: &dyn FileSystem, path: &Path) -> Result<[u8; 32], EngineError> {
    let mut reader = fs.open_read(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; 1024 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

pub(crate) fn stored_to_path(bytes: &[u8]) -> Result<PathBuf, EngineError> {
    Ok(StoredPath::from_stored_bytes(bytes.to_vec())?.to_path_buf()?)
}

pub(crate) fn require_changes(store: &Store) -> Result<(), EngineError> {
    if store.journal().changes_allowed() {
        Ok(())
    } else {
        Err(EngineError::ChangesBlocked)
    }
}

pub(crate) fn start_changing(
    store: &Store,
    command: OperationCommand,
    source: OperationSource,
    plan_id: Option<[u8; 16]>,
    settings_json: &str,
    app_version: &str,
) -> Result<i64, EngineError> {
    store
        .journal()
        .start_operation(OperationStart {
            command,
            source,
            mcp_access: None,
            parent_id: None,
            resumes_id: None,
            undoes_id: None,
            plan_id,
            settings_json: settings_json.to_string(),
            app_version: app_version.to_string(),
        })
        .map_err(|_| EngineError::Store(dataman_store::StoreError::OperationNotRecorded))
}

pub(crate) fn finish_changing(
    store: &Store,
    operation_id: i64,
    status: OperationStatus,
    progress: OperationProgress,
    error_message: Option<String>,
) {
    let _ = store.journal().finish_operation(
        operation_id,
        OperationFinish {
            status,
            progress,
            result_json: None,
            previous_json: None,
            error_code: None,
            error_message,
            active_ms: None,
        },
    );
}

fn start_read(
    store: &Store,
    source: OperationSource,
    settings_json: &str,
    app_version: &str,
) -> Option<i64> {
    crate::devices::start_read_only(
        store,
        OperationCommand::Plan,
        source,
        settings_json,
        app_version,
    )
}

fn finish_read(store: &Store, operation_id: Option<i64>, report: &impl Serialize) {
    let json = serde_json::to_string(report).unwrap_or_else(|_| "{}".to_string());
    crate::devices::finish_read_only(store, operation_id, OperationStatus::Finished, 0, json);
}

fn show_loaded(
    store: &Store,
    plan: &PlanRow,
    operation_id: Option<i64>,
) -> Result<PlanShowReport, EngineError> {
    let reader = store.journal().reader()?;
    let changes = reader.plan_file_changes(&plan.id)?;
    let digest = plan_digest(plan, &changes);
    let approved = reader.latest_approval(&plan.id)?.is_some_and(|row| {
        row.used_ms.is_none() && row.revision == plan.revision && row.plan_digest == digest
    });
    Ok(PlanShowReport {
        id: plan_id_hex(&plan.id),
        kind: plan_kind_name(plan.kind).to_string(),
        state: plan_state_name(plan.state).to_string(),
        revision: plan.revision,
        digest: hex_bytes(&digest),
        approved,
        changes: changes.iter().map(show_change).collect(),
        operation_id,
    })
}

fn show_change(change: &PlanFileChange) -> PlanShowChange {
    PlanShowChange {
        sequence: change.sequence,
        kind: change_kind_name(change.kind).to_string(),
        approval: approval_name(change.approval).to_string(),
        state: change_state_name(change.state).to_string(),
        old_path: change.old_path.as_ref().map(|bytes| {
            StoredPath::from_stored_bytes(bytes.clone())
                .map(|path| path.to_display_string())
                .unwrap_or_default()
        }),
        new_path: change.new_path.as_ref().map(|bytes| {
            StoredPath::from_stored_bytes(bytes.clone())
                .map(|path| path.to_display_string())
                .unwrap_or_default()
        }),
    }
}

fn change_kind_name(code: i64) -> &'static str {
    match ChangeKind::from_code(code) {
        Some(ChangeKind::CreateFolder) => "create_folder",
        Some(ChangeKind::AddHardLink) => "add_hard_link",
        Some(ChangeKind::Rename) => "rename",
        Some(ChangeKind::RemoveOldName) => "remove_old_name",
        Some(ChangeKind::CopyToVolume) => "copy_to_volume",
        Some(ChangeKind::MoveToTrash) => "move_to_trash",
        Some(ChangeKind::DeletePermanently) => "delete_permanently",
        Some(ChangeKind::WritePatch) => "write_patch",
        Some(ChangeKind::RemoveEmptyFolder) => "remove_empty_folder",
        Some(ChangeKind::RestoreFromTrash) => "restore_from_trash",
        Some(ChangeKind::RestoreCopy) => "restore_copy",
        Some(ChangeKind::RestorePatch) => "restore_patch",
        None => "unknown",
    }
}

fn approval_name(code: i64) -> &'static str {
    match Approval::from_code(code) {
        Some(Approval::Waiting) => "waiting",
        Some(Approval::Approved) => "approved",
        Some(Approval::Rejected) => "rejected",
        Some(Approval::OutOfDate) => "out_of_date",
        None => "unknown",
    }
}

fn change_state_name(code: i64) -> &'static str {
    match ChangeState::from_code(code) {
        Some(ChangeState::Planned) => "planned",
        Some(ChangeState::Started) => "started",
        Some(ChangeState::Done) => "done",
        Some(ChangeState::Skipped) => "skipped",
        Some(ChangeState::Failed) => "failed",
        Some(ChangeState::NeedsAttention) => "needs_attention",
        None => "unknown",
    }
}

fn refuse_closed(plan: &PlanRow) -> Result<(), EngineError> {
    if plan.state == PlanState::Committed.code() || plan.state == PlanState::Abandoned.code() {
        Err(EngineError::PlanState {
            id: plan_id_hex(&plan.id),
            state: plan_state_name(plan.state).to_string(),
        })
    } else {
        Ok(())
    }
}

struct OldSnapshot {
    file_id: Option<Vec<u8>>,
    size: Option<i64>,
    mtime_ns: Option<i64>,
    sha256: Option<[u8; 32]>,
    meta_json: Option<String>,
    volume: Option<String>,
}

fn snapshot_old(fs: &dyn FileSystem, path: Option<&Path>) -> Result<OldSnapshot, EngineError> {
    let Some(path) = path else {
        return Ok(OldSnapshot {
            file_id: None,
            size: None,
            mtime_ns: None,
            sha256: None,
            meta_json: None,
            volume: None,
        });
    };
    let Ok(meta) = fs.metadata(path) else {
        return Ok(OldSnapshot {
            file_id: None,
            size: None,
            mtime_ns: None,
            sha256: None,
            meta_json: None,
            volume: None,
        });
    };
    let sha256 = if meta.kind == FileKind::File && !meta.cloud_placeholder {
        Some(hash_file(fs, path)?)
    } else {
        None
    };
    let volume = fs
        .device_for_path(path)
        .ok()
        .map(|device| device.stable_key);
    Ok(OldSnapshot {
        file_id: meta.file_id.as_ref().map(|id| id.as_bytes().to_vec()),
        size: i64::try_from(meta.size).ok(),
        mtime_ns: meta.mtime_ns.and_then(|value| i64::try_from(value).ok()),
        sha256,
        meta_json: Some(
            serde_json::json!({
                "mode": meta.mode,
                "hidden": meta.hidden,
            })
            .to_string(),
        ),
        volume,
    })
}

fn check_change_safety(
    fs: &dyn FileSystem,
    exclusion: Option<&DataFolderExclusion>,
    change: &PlanChangeDraft,
    allow_application: bool,
) -> Result<(), EngineError> {
    for path in [
        change.old_path.as_deref(),
        change.new_path.as_deref(),
        change.keeper_path.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if excluded_path(path) && !staging_path(path) {
            return Err(EngineError::Safety {
                message: format!("{} is excluded from every operation", path.display()),
            });
        }
        if let Some(exclusion) = exclusion
            && exclusion.excludes(fs, path).unwrap_or(false)
        {
            return Err(EngineError::Safety {
                message: "the data folder is excluded from every operation".to_string(),
            });
        }
        match origin_for(path) {
            Origin::System => {
                return Err(EngineError::Safety {
                    message: "system files are never changed".to_string(),
                });
            }
            Origin::Application if !allow_application => {
                return Err(EngineError::Safety {
                    message: "application files need to be turned on".to_string(),
                });
            }
            _ => {}
        }
    }
    if matches!(
        change.kind,
        ChangeKind::MoveToTrash | ChangeKind::DeletePermanently
    ) && change.keeper_path.is_none()
        && change.old_path.is_some()
    {
        // A removal without a keeper is allowed: it is not a duplicate removal.
    }
    Ok(())
}

pub(crate) fn excluded_path(path: &Path) -> bool {
    path.components().any(|component| {
        let name = component.as_os_str().to_string_lossy();
        name == ".dataman" || name.starts_with(".dataman-stage-")
    })
}

/// True when `path` is inside a hidden organize staging folder.
#[must_use]
pub(crate) fn staging_path(path: &Path) -> bool {
    path.components().any(|component| {
        component
            .as_os_str()
            .to_string_lossy()
            .starts_with(".dataman-stage-")
    })
}

fn hash_opt_bytes(hasher: &mut Sha256, bytes: Option<&[u8]>) {
    match bytes {
        Some(bytes) => {
            hasher.update([1]);
            hasher.update((bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        }
        None => hasher.update([0]),
    }
}

fn new_plan_id() -> [u8; 16] {
    let n = NEXT_PLAN.fetch_add(1, Ordering::Relaxed);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let mut hasher = Sha256::new();
    hasher.update(now.to_le_bytes());
    hasher.update(n.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    let digest: [u8; 32] = hasher.finalize().into();
    let mut id = [0_u8; 16];
    id.copy_from_slice(&digest[..16]);
    id
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
