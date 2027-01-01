//! Create, verify, restore and list byte-exact patches.
//!
//! Changing commands only save a plan. Disk files stay unchanged until that
//! plan is approved and committed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dataman_analyze::{
    PatchHeader, build_patch, parse_header, restore_bytes, saves_enough, sha256_hex,
};
use dataman_model::{
    ChangeKind, OperationCommand, OperationSource, PatchLocation, PlanKind, Sensitivity, StoredPath,
};
use dataman_platform::{FileKind, FileSystem};
use dataman_store::{CatalogFile, Loaded, PatchInsert, PatchRow, Store};
use serde::Serialize;

use crate::classify::{sensitivity_from_header, sensitivity_from_name};
use crate::dedupe::{DedupeRemoval, DedupeSet};
use crate::error::EngineError;
use crate::plan::{
    CreatePlanRequest, PlanChangeDraft, PlanGroupDraft, PlanShowReport, create_plan, stored_to_path,
};

/// Clone warning shown when the filesystem cannot keep a keeper copy.
pub const CLONE_WARNING: &str = "If you edit or delete the kept file, this one can't be restored.";

/// Inputs for `dataman patch create`.
#[derive(Debug, Clone)]
pub struct PatchCreateRequest {
    /// File that will be replaced by a patch.
    pub original: PathBuf,
    /// File that stays.
    pub keeper: PathBuf,
    /// Create even when the saving is below the threshold.
    pub force: bool,
    /// Trash or delete the original after the patch is written.
    pub removal: DedupeRemoval,
    /// Watch folders while the plan is open.
    pub watch_folders: bool,
    /// Front end.
    pub source: OperationSource,
    /// Application version.
    pub app_version: String,
}

/// Inputs for `dataman patch restore`.
#[derive(Debug, Clone)]
pub struct PatchRestoreRequest {
    /// Patch file.
    pub patch: PathBuf,
    /// Watch folders while the plan is open.
    pub watch_folders: bool,
    /// Front end.
    pub source: OperationSource,
    /// Application version.
    pub app_version: String,
}

/// Result of building a patch plan.
#[derive(Debug, Clone, Serialize)]
pub struct PatchPlanReport {
    /// Saved plan.
    pub plan: PlanShowReport,
    /// Original path.
    pub original: String,
    /// Keeper path.
    pub keeper: String,
    /// Patch path.
    pub patch: String,
    /// Original size.
    pub original_bytes: u64,
    /// Patch size.
    pub patch_bytes: u64,
    /// Bytes saved.
    pub saving_bytes: u64,
    /// True when a clone of the keeper can be stored.
    pub clone: bool,
    /// Warning when the keeper cannot be cloned.
    pub warning: Option<String>,
}

/// One listed patch.
#[derive(Debug, Clone, Serialize)]
pub struct PatchListItem {
    /// Patch path.
    pub patch: String,
    /// Keeper path.
    pub keeper: String,
    /// True when a clone is stored.
    pub clone: bool,
    /// Warning when there is no clone.
    pub warning: Option<String>,
}

/// Result of `patch list`.
#[derive(Debug, Clone, Serialize)]
pub struct PatchListReport {
    /// Known patches.
    pub patches: Vec<PatchListItem>,
}

/// Result of `patch verify`.
#[derive(Debug, Clone, Serialize)]
pub struct PatchVerifyReport {
    /// Patches that restored exactly.
    pub ok: Vec<String>,
    /// Patches that failed.
    pub failed: Vec<String>,
    /// Warnings, including the clone warning.
    pub warnings: Vec<String>,
}

/// Build a patch, show the real saving, and save a plan.
///
/// # Errors
///
/// Returns [`EngineError`] when the files cannot be patched or the journal
/// cannot record the plan.
pub fn create_patch_plan(
    store: &Store,
    fs: Arc<dyn FileSystem>,
    request: PatchCreateRequest,
) -> Result<PatchPlanReport, EngineError> {
    crate::plan::require_changes(store)?;
    refuse_sensitive(fs.as_ref(), &request.original)?;
    refuse_sensitive(fs.as_ref(), &request.keeper)?;
    let original = read_regular(fs.as_ref(), &request.original)?;
    let keeper = read_regular(fs.as_ref(), &request.keeper)?;
    let patch_path = patch_path_for(store, &request.original, &request.keeper)?;
    let can_clone = keeper_can_clone(fs.as_ref(), &request.keeper);
    let header = header_for(
        fs.as_ref(),
        &request.original,
        &request.keeper,
        &patch_path,
        can_clone,
    )?;
    let built = build_patch(&keeper, &original, header).map_err(patch_error)?;
    let (min_ratio, min_bytes) = thresholds(store);
    if !request.force
        && !saves_enough(
            original.len() as u64,
            built.bytes.len() as u64,
            min_ratio,
            min_bytes,
        )
    {
        return Err(EngineError::Safety {
            message: format!(
                "patch saves {} bytes; needs at least {} bytes and {:.0}%",
                built.saving_bytes,
                min_bytes,
                min_ratio * 100.0
            ),
        });
    }
    let warning = if can_clone {
        None
    } else {
        Some(CLONE_WARNING.to_string())
    };
    let plan = create_plan(
        store,
        fs.as_ref(),
        CreatePlanRequest {
            kind: PlanKind::Deduplicate,
            groups: vec![PlanGroupDraft {
                title: request
                    .original
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "patch".to_string()),
                reason: "patch-save".to_string(),
            }],
            changes: vec![
                PlanChangeDraft {
                    group: Some(0),
                    depends_on_sequence: None,
                    kind: ChangeKind::WritePatch,
                    old_path: Some(request.original.clone()),
                    new_path: Some(patch_path.clone()),
                    keeper_path: Some(request.keeper.clone()),
                    meta_json: None,

                    clash_style: None,
                },
                PlanChangeDraft {
                    group: Some(0),
                    depends_on_sequence: Some(1),
                    kind: request.removal.change_kind(),
                    old_path: Some(request.original.clone()),
                    new_path: None,
                    keeper_path: Some(request.keeper.clone()),
                    meta_json: None,

                    clash_style: None,
                },
            ],
            allow_application: false,
            watch_folders: request.watch_folders,
            source: request.source,
            app_version: request.app_version,
            extra_config: Some(serde_json::json!({
                "original": request.original.display().to_string(),
                "keeper": request.keeper.display().to_string(),
                "saving_bytes": built.saving_bytes,
            })),
            command: Some(OperationCommand::Patch),
        },
    )?;
    Ok(PatchPlanReport {
        plan,
        original: request.original.display().to_string(),
        keeper: request.keeper.display().to_string(),
        patch: patch_path.display().to_string(),
        original_bytes: original.len() as u64,
        patch_bytes: built.bytes.len() as u64,
        saving_bytes: built.saving_bytes,
        clone: can_clone,
        warning,
    })
}

/// Save a plan that restores the original from a patch.
///
/// # Errors
///
/// Returns [`EngineError`] when the patch cannot be read or the journal fails.
pub fn create_restore_plan(
    store: &Store,
    fs: Arc<dyn FileSystem>,
    request: PatchRestoreRequest,
) -> Result<PatchPlanReport, EngineError> {
    crate::plan::require_changes(store)?;
    let patch_bytes = fs.read(&request.patch, None)?;
    let header = parse_header(&patch_bytes).map_err(patch_error)?;
    let keeper = resolve_keeper(&request.patch, &header.keeper_relpath);
    let original = resolve_keeper(&request.patch, &header.original_relpath);
    let clone = clone_path_for(&request.patch);
    let keeper_bytes = load_keeper_or_clone(fs.as_ref(), &keeper, &clone, &header.keeper_sha256)?;
    let restored = restore_bytes(&keeper_bytes, &patch_bytes).map_err(patch_error)?;
    let plan = create_plan(
        store,
        fs.as_ref(),
        CreatePlanRequest {
            kind: PlanKind::PatchRestore,
            groups: vec![PlanGroupDraft {
                title: header.original_name.clone(),
                reason: "patch-restore".to_string(),
            }],
            changes: vec![PlanChangeDraft {
                group: Some(0),
                depends_on_sequence: None,
                kind: ChangeKind::RestorePatch,
                old_path: Some(request.patch.clone()),
                new_path: Some(original.clone()),
                keeper_path: Some(keeper.clone()),
                meta_json: Some(
                    serde_json::json!({
                        "restore_mtime_ns": header.original_mtime_ns,
                        "restore_mode": header.original_mode,
                    })
                    .to_string(),
                ),

                clash_style: None,
            }],
            allow_application: false,
            watch_folders: request.watch_folders,
            source: request.source,
            app_version: request.app_version,
            extra_config: None,
            command: Some(OperationCommand::Patch),
        },
    )?;
    let clone_present = fs.metadata(&clone).is_ok();
    Ok(PatchPlanReport {
        plan,
        original: original.display().to_string(),
        keeper: keeper.display().to_string(),
        patch: request.patch.display().to_string(),
        original_bytes: restored.len() as u64,
        patch_bytes: patch_bytes.len() as u64,
        saving_bytes: restored.len().saturating_sub(patch_bytes.len()) as u64,
        clone: clone_present,
        warning: if clone_present {
            None
        } else {
            Some(CLONE_WARNING.to_string())
        },
    })
}

/// List recorded patches.
///
/// # Errors
///
/// Returns [`EngineError`] when the journal cannot be read.
pub fn list_patches(
    store: &Store,
    source: OperationSource,
    app_version: &str,
) -> Result<PatchListReport, EngineError> {
    let _ = record_read(store, source, app_version);
    let rows = store.journal().reader()?.list_patches()?;
    Ok(PatchListReport {
        patches: rows.iter().map(list_item).collect(),
    })
}

/// Verify one patch or every recorded patch.
///
/// # Errors
///
/// Returns [`EngineError`] when the journal cannot be read.
pub fn verify_patches(
    store: &Store,
    fs: &dyn FileSystem,
    patch: Option<&Path>,
    source: OperationSource,
    app_version: &str,
) -> Result<PatchVerifyReport, EngineError> {
    let _ = record_read(store, source, app_version);
    let mut paths = Vec::new();
    if let Some(path) = patch {
        paths.push(path.to_path_buf());
    } else {
        for row in store.journal().reader()?.list_patches()? {
            if let Ok(path) = row.patch_path.to_path_buf() {
                paths.push(path);
            }
        }
    }
    let mut ok = Vec::new();
    let mut failed = Vec::new();
    let mut warnings = Vec::new();
    for path in paths {
        match verify_one(fs, &path) {
            Ok(warning) => {
                ok.push(path.display().to_string());
                if let Some(warning) = warning {
                    warnings.push(format!("{}: {warning}", path.display()));
                }
            }
            Err(error) => failed.push(format!("{}: {error}", path.display())),
        }
    }
    Ok(PatchVerifyReport {
        ok,
        failed,
        warnings,
    })
}

/// Write the patch file for a planned [`ChangeKind::WritePatch`].
pub(crate) fn apply_write_patch(
    fs: &dyn FileSystem,
    original: &Path,
    patch_path: &Path,
    keeper: &Path,
) -> Result<(), EngineError> {
    let original_bytes = read_regular(fs, original)?;
    let keeper_bytes = read_regular(fs, keeper)?;
    let clone_path = clone_path_for(patch_path);
    if fs.metadata(&clone_path).is_ok() {
        let _ = fs.remove_file(&clone_path);
    }
    let cloned = fs.clone_file(keeper, &clone_path).is_ok();
    let header = header_for(fs, original, keeper, patch_path, cloned)?;
    let built = build_patch(&keeper_bytes, &original_bytes, header).map_err(patch_error)?;
    if let Some(parent) = patch_path.parent()
        && fs.metadata(parent).is_err()
    {
        fs.create_dir(parent)?;
    }
    let temp = temp_patch_path(patch_path);
    if fs.metadata(&temp).is_ok() {
        let _ = fs.remove_file(&temp);
    }
    fs.write_new(&temp, &built.bytes)?;
    let written = fs.read(&temp, None)?;
    let restored = restore_bytes(&keeper_bytes, &written).map_err(patch_error)?;
    if restored != original_bytes {
        let _ = fs.remove_file(&temp);
        if cloned {
            let _ = fs.remove_file(&clone_path);
        }
        return Err(EngineError::Safety {
            message: "test restore did not match the original hash".to_string(),
        });
    }
    fs.rename_noreplace(&temp, patch_path)?;
    Ok(())
}

/// Restore the original from a patch and remove the patch files.
pub(crate) fn apply_restore_patch(
    fs: &dyn FileSystem,
    patch_path: &Path,
    original: &Path,
    keeper: &Path,
) -> Result<(), EngineError> {
    if fs.metadata(original).is_ok() {
        return Err(EngineError::Safety {
            message: format!("{} already exists", original.display()),
        });
    }
    let patch_bytes = fs.read(patch_path, None)?;
    let header = parse_header(&patch_bytes).map_err(patch_error)?;
    let clone = clone_path_for(patch_path);
    let keeper_bytes = load_keeper_or_clone(fs, keeper, &clone, &header.keeper_sha256)?;
    let restored = restore_bytes(&keeper_bytes, &patch_bytes).map_err(patch_error)?;
    if let Some(parent) = original.parent()
        && fs.metadata(parent).is_err()
    {
        fs.create_dir(parent)?;
    }
    fs.write_new(original, &restored)?;
    if let Some(mode) = header.original_mode {
        let _ = fs.set_mode(original, mode);
    }
    if let Some(mtime) = header.original_mtime_ns {
        let _ = fs.set_mtime(original, mtime);
    }
    let hash = sha256_hex(&fs.read(original, None)?);
    if hash != header.original_sha256 {
        let _ = fs.remove_file(original);
        return Err(EngineError::Safety {
            message: "restored hash did not match".to_string(),
        });
    }
    let _ = fs.remove_file(patch_path);
    if fs.metadata(&clone).is_ok() {
        let _ = fs.remove_file(&clone);
    }
    Ok(())
}

/// Record or drop the journal patch row after a commit step.
pub(crate) fn sync_patch_row(
    store: &Store,
    fs: &dyn FileSystem,
    change: &dataman_store::PlanFileChange,
) -> Result<(), EngineError> {
    let kind = ChangeKind::from_code(change.kind);
    if kind == Some(ChangeKind::WritePatch) {
        let Some(patch_bytes) = change.new_path.as_deref() else {
            return Ok(());
        };
        let Some(keeper_bytes) = change.keeper_path.as_deref() else {
            return Ok(());
        };
        let patch_path = stored_to_path(patch_bytes)?;
        if fs.metadata(&patch_path).is_err() {
            return Ok(());
        }
        let patch = fs.read(&patch_path, None)?;
        let header = parse_header(&patch).map_err(patch_error)?;
        let clone = clone_path_for(&patch_path);
        store.journal().upsert_patch(PatchInsert {
            patch_path: StoredPath::from_path(&patch_path)?,
            keeper_path: StoredPath::from_stored_bytes(keeper_bytes.to_vec())?,
            keeper_sha256: hex_to_bytes(&header.keeper_sha256)?,
            original_sha256: hex_to_bytes(&header.original_sha256)?,
            keeper_clone: if fs.metadata(&clone).is_ok() {
                Some(StoredPath::from_path(&clone)?)
            } else {
                None
            },
        })?;
    }
    if kind == Some(ChangeKind::RestorePatch)
        && let Some(patch_bytes) = change.old_path.as_deref()
    {
        store
            .journal()
            .delete_patch(StoredPath::from_stored_bytes(patch_bytes.to_vec())?)?;
    }
    Ok(())
}

/// True when `path` is a keeper with dependent patches still on disk.
pub(crate) fn keeper_has_patches(
    store: &Store,
    fs: &dyn FileSystem,
    path: &Path,
) -> Result<bool, EngineError> {
    let stored = StoredPath::from_path(path)?;
    let rows = store.journal().reader()?.patches_for_keeper(&stored)?;
    for row in rows {
        if let Ok(patch) = row.patch_path.to_path_buf()
            && fs.metadata(&patch).is_ok()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Discard a partial patch temp file and an unfinished keeper clone.
pub(crate) fn discard_partial_patch(fs: &dyn FileSystem, patch_path: &Path) {
    let temp = temp_patch_path(patch_path);
    if fs.metadata(&temp).is_ok() {
        let _ = fs.remove_file(&temp);
    }
    if fs.metadata(patch_path).is_err() {
        let clone = clone_path_for(patch_path);
        if fs.metadata(&clone).is_ok() {
            let _ = fs.remove_file(&clone);
        }
    }
}

/// True when a recorded patch of `original` restores from `keeper`.
pub(crate) fn patch_covers_original(
    store: &Store,
    fs: &dyn FileSystem,
    original: &Path,
    keeper: &Path,
    original_hash: &[u8],
) -> Result<bool, EngineError> {
    let stored = StoredPath::from_path(keeper)?;
    let rows = store.journal().reader()?.patches_for_keeper(&stored)?;
    for row in rows {
        if row.original_sha256.as_slice() != original_hash {
            continue;
        }
        let Ok(patch_path) = row.patch_path.to_path_buf() else {
            continue;
        };
        if patch_restores(fs, &patch_path, keeper, Some(original_hash))? {
            let _ = original;
            return Ok(true);
        }
    }
    Ok(false)
}

/// True when the patch file restores to `expected_sha256`.
pub(crate) fn patch_restores(
    fs: &dyn FileSystem,
    patch_path: &Path,
    keeper: &Path,
    expected_sha256: Option<&[u8]>,
) -> Result<bool, EngineError> {
    if fs.metadata(patch_path).is_err() {
        return Ok(false);
    }
    let patch = fs.read(patch_path, None)?;
    let header = match parse_header(&patch) {
        Ok(header) => header,
        Err(_) => return Ok(false),
    };
    let clone = clone_path_for(patch_path);
    let keeper_bytes = match load_keeper_or_clone(fs, keeper, &clone, &header.keeper_sha256) {
        Ok(bytes) => bytes,
        Err(_) => return Ok(false),
    };
    let restored = match restore_bytes(&keeper_bytes, &patch) {
        Ok(bytes) => bytes,
        Err(_) => return Ok(false),
    };
    if let Some(expected) = expected_sha256 {
        return Ok(hex_to_bytes(&sha256_hex(&restored))?.as_slice() == expected);
    }
    Ok(sha256_hex(&restored) == header.original_sha256)
}

fn verify_one(fs: &dyn FileSystem, path: &Path) -> Result<Option<String>, EngineError> {
    let patch = fs.read(path, None)?;
    let header = parse_header(&patch).map_err(patch_error)?;
    let keeper = resolve_keeper(path, &header.keeper_relpath);
    let clone = clone_path_for(path);
    let keeper_bytes = load_keeper_or_clone(fs, &keeper, &clone, &header.keeper_sha256)?;
    restore_bytes(&keeper_bytes, &patch).map_err(patch_error)?;
    if fs.metadata(&clone).is_ok() {
        Ok(None)
    } else {
        Ok(Some(CLONE_WARNING.to_string()))
    }
}

fn list_item(row: &PatchRow) -> PatchListItem {
    let clone = row.keeper_clone.is_some();
    PatchListItem {
        patch: row.patch_path.to_display_string(),
        keeper: row.keeper_path.to_display_string(),
        clone,
        warning: if clone {
            None
        } else {
            Some(CLONE_WARNING.to_string())
        },
    }
}

fn header_for(
    fs: &dyn FileSystem,
    original: &Path,
    keeper: &Path,
    patch_path: &Path,
    clone: bool,
) -> Result<PatchHeader, EngineError> {
    let meta = fs.metadata(original)?;
    let name = original
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "original".to_string());
    Ok(PatchHeader {
        original_name: name,
        original_relpath: relative_keeper(patch_path, original),
        original_size: meta.size,
        original_sha256: String::new(),
        original_mtime_ns: meta.mtime_ns,
        original_mode: meta.mode,
        keeper_sha256: String::new(),
        keeper_relpath: relative_keeper(patch_path, keeper),
        clone,
    })
}

fn relative_keeper(patch_path: &Path, keeper: &Path) -> String {
    if let Some(parent) = patch_path.parent()
        && let Ok(rel) = keeper.strip_prefix(parent)
    {
        return rel.display().to_string();
    }
    keeper.display().to_string()
}

fn resolve_keeper(patch_path: &Path, rel: &str) -> PathBuf {
    let candidate = PathBuf::from(rel);
    if candidate.is_absolute() {
        return candidate;
    }
    patch_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(candidate)
}

fn patch_path_for(store: &Store, original: &Path, keeper: &Path) -> Result<PathBuf, EngineError> {
    let location = match store.data_dir().load_config() {
        Ok(Loaded::Current(config)) => config.patch.location,
        _ => PatchLocation::Beside,
    };
    let name = original
        .file_name()
        .map(|value| {
            let mut text = value.to_os_string();
            text.push(".patch");
            text
        })
        .unwrap_or_else(|| "file.patch".into());
    match location {
        PatchLocation::Beside => {
            let dir = keeper.parent().unwrap_or_else(|| Path::new("."));
            Ok(dir.join(name))
        }
        PatchLocation::DatamanFolder => {
            let dir = keeper
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(".dataman");
            Ok(dir.join(name))
        }
    }
}

/// Path of the keeper clone stored beside `patch_path`.
#[must_use]
pub fn clone_path_for(patch_path: &Path) -> PathBuf {
    let mut name = patch_path.as_os_str().to_os_string();
    name.push(".keeper");
    PathBuf::from(name)
}

fn temp_patch_path(patch_path: &Path) -> PathBuf {
    let mut name = patch_path.as_os_str().to_os_string();
    name.push(".dataman-tmp");
    PathBuf::from(name)
}

fn keeper_can_clone(fs: &dyn FileSystem, keeper: &Path) -> bool {
    fs.device_for_path(keeper)
        .ok()
        .is_some_and(|device| device.capabilities & dataman_model::DeviceCapability::CLONES != 0)
}

/// Saving thresholds from config, or the plan defaults.
pub(crate) fn thresholds(store: &Store) -> (f64, u64) {
    match store.data_dir().load_config() {
        Ok(Loaded::Current(config)) => {
            (config.patch.min_saving_ratio, config.patch.min_saving_bytes)
        }
        _ => (0.5, 4096),
    }
}

fn load_keeper_or_clone(
    fs: &dyn FileSystem,
    keeper: &Path,
    clone: &Path,
    expected_hex: &str,
) -> Result<Vec<u8>, EngineError> {
    if fs.metadata(keeper).is_ok() {
        let bytes = fs.read(keeper, None)?;
        if sha256_hex(&bytes) == expected_hex {
            return Ok(bytes);
        }
    }
    if fs.metadata(clone).is_ok() {
        let bytes = fs.read(clone, None)?;
        if sha256_hex(&bytes) == expected_hex {
            return Ok(bytes);
        }
    }
    Err(EngineError::Safety {
        message: "keeper was edited or deleted and no clone remains".to_string(),
    })
}

fn read_regular(fs: &dyn FileSystem, path: &Path) -> Result<Vec<u8>, EngineError> {
    let meta = fs.metadata(path)?;
    if meta.kind != FileKind::File {
        return Err(EngineError::Safety {
            message: format!("{} is not a regular file", path.display()),
        });
    }
    Ok(fs.read(path, None)?)
}

fn refuse_sensitive(fs: &dyn FileSystem, path: &Path) -> Result<(), EngineError> {
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut sensitivity = sensitivity_from_name(&name);
    if let Ok(bytes) = fs.read(path, Some(16)) {
        sensitivity = sensitivity_from_header(&bytes, sensitivity);
    }
    if sensitivity != Sensitivity::None {
        return Err(EngineError::Safety {
            message: "sensitive files are never suggested for patching".to_string(),
        });
    }
    Ok(())
}

fn patch_error(error: dataman_analyze::PatchError) -> EngineError {
    EngineError::Safety {
        message: error.to_string(),
    }
}

fn hex_to_bytes(hex: &str) -> Result<Vec<u8>, EngineError> {
    if hex.len() != 64 {
        return Err(EngineError::Safety {
            message: "hash is not SHA-256".to_string(),
        });
    }
    let mut out = Vec::with_capacity(32);
    for chunk in hex.as_bytes().chunks(2) {
        let text = std::str::from_utf8(chunk).map_err(|_| EngineError::Safety {
            message: "hash is not hex".to_string(),
        })?;
        let byte = u8::from_str_radix(text, 16).map_err(|_| EngineError::Safety {
            message: "hash is not hex".to_string(),
        })?;
        out.push(byte);
    }
    Ok(out)
}

fn record_read(
    store: &Store,
    source: OperationSource,
    app_version: &str,
) -> Result<(), EngineError> {
    let start = dataman_store::OperationStart {
        command: OperationCommand::Patch,
        source,
        mcp_access: None,
        parent_id: None,
        resumes_id: None,
        undoes_id: None,
        plan_id: None,
        settings_json: "{}".to_string(),
        app_version: app_version.to_string(),
    };
    match store.journal().start_operation(start) {
        Ok(id) => {
            let _ = store.journal().finish_operation(
                id,
                dataman_store::OperationFinish {
                    status: dataman_model::OperationStatus::Finished,
                    progress: dataman_store::OperationProgress::default(),
                    result_json: None,
                    previous_json: None,
                    error_code: None,
                    error_message: None,
                    active_ms: None,
                },
            );
            Ok(())
        }
        Err(_) => Ok(()),
    }
}

/// Plan updates collected while suggesting near-duplicate patches.
pub(crate) struct NearPatchSink<'a> {
    /// How extra copies leave.
    pub removal: DedupeRemoval,
    /// Group index for the new changes.
    pub group_index: usize,
    /// Plan changes being built.
    pub changes: &'a mut Vec<PlanChangeDraft>,
    /// Removal count.
    pub removals: &'a mut usize,
    /// Bytes freed if trash is later emptied.
    pub bytes_freed: &'a mut i64,
}

/// Suggest or offer patches for one near-duplicate set. Disk files stay unchanged.
pub(crate) fn apply_near_patches(
    store: &Store,
    fs: &dyn FileSystem,
    set: &mut DedupeSet,
    files: &[CatalogFile],
    sink: &mut NearPatchSink<'_>,
) -> Result<(), EngineError> {
    let keeper = PathBuf::from(&set.keeper);
    if set.keeper.is_empty() || refuse_sensitive(fs, &keeper).is_err() {
        return Ok(());
    }
    let mime = files
        .iter()
        .find(|file| file.path.to_display_string() == set.keeper)
        .and_then(|file| file.mime.as_deref());
    let kind = dataman_analyze::classify_mime(mime);
    let document = kind == dataman_analyze::FileKindGuess::Document;
    let media = matches!(
        kind,
        dataman_analyze::FileKindGuess::Image | dataman_analyze::FileKindGuess::Audio
    );
    if !document && !media {
        return Ok(());
    }
    let (min_ratio, min_bytes) = thresholds(store);
    let mut offered = 0_u64;
    let mut suggested = false;
    let others: Vec<String> = set
        .names
        .iter()
        .filter(|name| name.path != set.keeper)
        .map(|name| name.path.clone())
        .collect();
    for other in others {
        let original = PathBuf::from(&other);
        if refuse_sensitive(fs, &original).is_err() {
            continue;
        }
        let Ok(original_bytes) = read_regular(fs, &original) else {
            continue;
        };
        let Ok(keeper_bytes) = read_regular(fs, &keeper) else {
            continue;
        };
        let patch_path = patch_path_for(store, &original, &keeper)?;
        let header = header_for(fs, &original, &keeper, &patch_path, false)?;
        let Ok(built) = build_patch(&keeper_bytes, &original_bytes, header) else {
            continue;
        };
        if !saves_enough(
            original_bytes.len() as u64,
            built.bytes.len() as u64,
            min_ratio,
            min_bytes,
        ) {
            continue;
        }
        offered = offered.saturating_add(built.saving_bytes);
        if document {
            if let Some(name) = set.names.iter_mut().find(|name| name.path == other) {
                name.keep = false;
            }
            let write_sequence = i64::try_from(sink.changes.len() + 1).unwrap_or(i64::MAX);
            sink.changes.push(PlanChangeDraft {
                group: Some(sink.group_index),
                depends_on_sequence: None,
                kind: ChangeKind::WritePatch,
                old_path: Some(original.clone()),
                new_path: Some(patch_path),
                keeper_path: Some(keeper.clone()),
                meta_json: None,

                clash_style: None,
            });
            sink.changes.push(PlanChangeDraft {
                group: Some(sink.group_index),
                depends_on_sequence: Some(write_sequence),
                kind: sink.removal.change_kind(),
                old_path: Some(original),
                new_path: None,
                keeper_path: Some(keeper.clone()),
                meta_json: None,

                clash_style: None,
            });
            *sink.removals += 1;
            *sink.bytes_freed = sink
                .bytes_freed
                .saturating_add(i64::try_from(built.saving_bytes).unwrap_or(0));
            suggested = true;
        }
    }
    if offered > 0 {
        set.patch_saving_bytes = Some(offered);
        if suggested {
            set.keep_all = false;
            set.reason = "dedupe-patch-near".to_string();
            if !keeper_can_clone(fs, &keeper) {
                set.preview.push(CLONE_WARNING.to_string());
            }
        } else if media {
            set.reason = "dedupe-patch-offer".to_string();
            set.preview
                .push(format!("Patch offered: saves {offered} bytes"));
            if !keeper_can_clone(fs, &keeper) {
                set.preview.push(CLONE_WARNING.to_string());
            }
        }
    }
    Ok(())
}
