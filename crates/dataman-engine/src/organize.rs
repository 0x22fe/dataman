//! Organize files into a scheme and save a plan.
//!
//! Disk files stay unchanged until the plan is approved and committed.
//! Names change only for a real clash. Matching uses user rules and built-in
//! rules. A model server is never required.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dataman_model::{
    ChangeKind, ClashStyle, DeviceCapability, EntryKind, OperationCommand, OperationSource, Origin,
    PlanKind, StoredPath,
};
use dataman_platform::{FileKind, FileSystem};
use dataman_store::{CatalogFile, Loaded, Store};
use serde::Serialize;

use crate::catalog::{CatalogRequest, FLAG_ONLINE_ONLY, run_catalog};
use crate::error::EngineError;
use crate::organize_match::{
    MatchFile, builtin_scheme_names, load_scheme, match_file, media_has_camera, rule_extension,
    taken_ymd,
};
use crate::organize_units::{
    ClashItem, companions_of, detect_units, file_stem_keep_compound, inside_unit, name_allowed,
    resolve_clashes, root_inside_project,
};
use crate::plan::{
    CreatePlanRequest, PlanChangeDraft, PlanGroupDraft, PlanShowReport, create_plan, excluded_path,
};

/// Inputs for `dataman organize`.
#[derive(Debug, Clone)]
pub struct OrganizeRequest {
    /// Folders to organize. Empty means the current directory.
    pub paths: Vec<PathBuf>,
    /// Scheme name: saved, `os` or `topic`.
    pub scheme: String,
    /// Destination folder. Empty means the first selected folder.
    pub into: Option<PathBuf>,
    /// Clash style. Empty uses `config.json`.
    pub clash_style: Option<ClashStyle>,
    /// Provider id. Ignored in this revision; rules still run.
    pub provider: Option<String>,
    /// Skip the catalog refresh.
    pub use_existing_catalog: bool,
    /// Allow application files.
    pub allow_application: bool,
    /// Allow copy-and-remove across volumes.
    pub allow_cross_volume: bool,
    /// Watch folders while the plan is open.
    pub watch_folders: bool,
    /// Language for built-in folder names: `en`, `fr` or `es`.
    pub language: String,
    /// Front end.
    pub source: OperationSource,
    /// Application version.
    pub app_version: String,
}

/// One planned move in the organize report.
#[derive(Debug, Clone, Serialize)]
pub struct OrganizeMove {
    /// Current path.
    pub from: String,
    /// Destination path.
    pub to: String,
    /// True when the name changed for a clash.
    pub renamed: bool,
    /// Why this destination was chosen.
    pub reason: String,
}

/// Result of creating an organize plan.
#[derive(Debug, Clone, Serialize)]
pub struct OrganizePlanReport {
    /// Saved plan.
    pub plan: PlanShowReport,
    /// Moves in the plan.
    pub moves: Vec<OrganizeMove>,
    /// Files left in place.
    pub left: Vec<String>,
    /// Project folders that move as one unit.
    pub units: Vec<String>,
    /// Warnings, such as a worktree or a picked folder inside a project.
    pub warnings: Vec<String>,
    /// Symlinks the move would break.
    pub broken_symlinks: Vec<String>,
    /// True when some files would cross volumes and need `--allow-cross-volume`.
    pub needs_cross_volume: bool,
}

/// One scheme in a list.
#[derive(Debug, Clone, Serialize)]
pub struct SchemeListReport {
    /// Built-in and saved names.
    pub schemes: Vec<String>,
    /// Journal operation number.
    pub operation_id: Option<i64>,
}

/// Create a saved organize plan. Disk files stay unchanged.
///
/// # Errors
///
/// Returns [`EngineError`] when the scheme is missing, a picked folder sits
/// inside a project, or the journal cannot record the plan.
pub fn create_organize_plan(
    store: &Store,
    fs: Arc<dyn FileSystem>,
    request: OrganizeRequest,
) -> Result<OrganizePlanReport, EngineError> {
    crate::plan::require_changes(store)?;
    if request.scheme.trim().is_empty() {
        return Err(EngineError::Safety {
            message: "organize needs --scheme".to_string(),
        });
    }
    if !request.use_existing_catalog {
        refresh_catalog(store, Arc::clone(&fs), &request)?;
    }
    let roots = resolve_roots(&request.paths)?;
    let into = resolve_into(&request, &roots)?;
    let scheme = load_scheme(store, &request.scheme, &request.language)?;
    let clash = request.clash_style.unwrap_or_else(|| default_clash(store));
    let overrides = store
        .data_dir()
        .load_config()
        .ok()
        .and_then(|loaded| match loaded {
            Loaded::Current(config) => Some(config.organize.units),
            Loaded::Newer { .. } => None,
        })
        .unwrap_or_default();

    let mut warnings = Vec::new();
    if request.provider.is_some() {
        warnings.push(
            "model classification is not in this revision; matching used rules only".to_string(),
        );
    }
    for root in &roots {
        if root_inside_project(fs.as_ref(), root, &overrides) {
            warnings.push(format!(
                "{} sits inside a project folder and was left alone",
                root.display()
            ));
        }
    }

    let catalog = store.catalog().map_err(|_| EngineError::CatalogDamaged)?;
    let reader = catalog.reader()?;
    let files = reader.present_files()?;
    let folders = reader.folders()?;
    let folder_paths: Vec<PathBuf> = folders
        .iter()
        .filter_map(|folder| folder.path.to_path_buf().ok())
        .filter(|path| path_in_roots(path, &roots) && !excluded_path(path))
        .collect();
    let units = detect_units(fs.as_ref(), &roots, &folder_paths, &overrides);
    for unit in &units {
        if let Some(warning) = &unit.warning {
            warnings.push(format!("{}: {warning}", unit.path.display()));
        }
    }

    let mut candidates = Vec::new();
    for file in files {
        let Ok(path) = file.path.to_path_buf() else {
            continue;
        };
        if !path_in_roots(&path, &roots) || excluded_path(&path) {
            continue;
        }
        if file.kind != EntryKind::File.code() {
            continue;
        }
        if file.origin == Origin::System.code() {
            continue;
        }
        if file.origin == Origin::Application.code() && !request.allow_application {
            continue;
        }
        if roots.iter().any(|root| {
            root_inside_project(fs.as_ref(), root, &overrides) && path.starts_with(root)
        }) {
            continue;
        }
        candidates.push((path, file));
    }

    let unit_roots: HashSet<PathBuf> = units.iter().map(|unit| unit.path.clone()).collect();
    let mut items = Vec::new();
    let mut seen_units = HashSet::new();
    for (path, file) in &candidates {
        if let Some(unit) = inside_unit(path, &units) {
            if seen_units.insert(unit.path.clone()) {
                items.push(OrganizeItem::unit(
                    unit.path.clone(),
                    unit.reason.clone(),
                    file,
                ));
            }
            continue;
        }
        if unit_roots.contains(path) {
            continue;
        }
        items.push(OrganizeItem::file(path.clone(), file));
    }

    attach_companions(&mut items, &candidates);

    let dest_device = fs.device_for_path(&into).ok();
    let ignore_case = dest_device
        .as_ref()
        .is_some_and(|device| device.capabilities & DeviceCapability::IGNORES_CASE != 0);
    let hard_links = dest_device
        .as_ref()
        .is_some_and(|device| device.has_hard_links())
        && std::env::var_os("DATAMAN_TEST_NO_HARDLINKS").is_none();
    let cloud = dest_device
        .as_ref()
        .is_some_and(|device| device.class == dataman_model::DeviceClass::Cloud);

    let mut existing = existing_names(fs.as_ref(), &into, ignore_case);
    let mut planned = Vec::new();
    let mut left = Vec::new();
    let mut needs_cross_volume = false;
    let mut broken_symlinks = Vec::new();

    for item in &items {
        if item.companion_of.is_some() {
            continue;
        }
        let hit = match_item(&scheme, item, &request.language);
        let Some(hit) = hit else {
            left.push(item.path.display().to_string());
            continue;
        };
        if !name_allowed(
            item.path
                .file_name()
                .map(|name| name.to_string_lossy())
                .unwrap_or_default()
                .as_ref(),
        ) {
            left.push(item.path.display().to_string());
            warnings.push(format!(
                "{} is not allowed at the destination and stayed put",
                item.path.display()
            ));
            continue;
        }
        let dest_folder = join_rel(&into, &hit.folder);
        planned.push((item, hit, dest_folder));
    }

    let mut clash_items = Vec::new();
    for (item, _, dest_folder) in &planned {
        clash_items.push(ClashItem {
            path: item.path.clone(),
            name: item
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            folder: dest_folder.clone(),
            when_ns: item.when_ns,
            sha256: item.sha256.clone(),
            already_there: item.path.parent() == Some(dest_folder.as_path()),
        });
        for companion in &item.companions {
            clash_items.push(ClashItem {
                path: companion.clone(),
                name: companion
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                folder: dest_folder.clone(),
                when_ns: item.when_ns,
                sha256: None,
                already_there: companion.parent() == Some(dest_folder.as_path()),
            });
        }
    }
    let names = resolve_clashes(&clash_items, clash, ignore_case, &existing);

    let mut groups = Vec::new();
    let mut changes = Vec::new();
    let mut moves = Vec::new();
    let mut folders_needed = BTreeSet::new();
    let stage_name = format!(
        ".dataman-stage-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    );
    let stage_root = into.join(&stage_name);
    let mut use_stage = false;

    for (item, hit, dest_folder) in planned {
        let resolved = names.get(&item.path);
        let mut final_folder = dest_folder.clone();
        let final_name = if let Some(resolved) = resolved {
            if let Some(sub) = &resolved.subfolder {
                final_folder = dest_folder.join(sub);
            }
            resolved.name.clone()
        } else {
            item.path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let dest = final_folder.join(&final_name);
        if dest == item.path {
            left.push(item.path.display().to_string());
            continue;
        }
        let source_device = fs.device_for_path(&item.path).ok();
        let same_volume = match (&source_device, &dest_device) {
            (Some(left), Some(right)) => left.stable_key == right.stable_key,
            _ => true,
        };
        if !same_volume && !request.allow_cross_volume {
            needs_cross_volume = true;
            left.push(item.path.display().to_string());
            warnings.push(format!(
                "{} is on another volume; pass --allow-cross-volume to copy, verify and remove it",
                item.path.display()
            ));
            continue;
        }
        if item.online_only && dest_folder != item.path.parent().unwrap_or(Path::new("")) {
            left.push(item.path.display().to_string());
            warnings.push(format!(
                "{} is online-only and can move only inside its synced folder",
                item.path.display()
            ));
            continue;
        }
        collect_broken_symlinks(fs.as_ref(), &item.path, &mut broken_symlinks);
        folders_needed.insert(final_folder.clone());
        let renamed = resolved.is_some_and(|name| name.renamed || name.subfolder.is_some());
        let group = groups.len();
        groups.push(PlanGroupDraft {
            title: final_folder.display().to_string(),
            reason: hit.reason.clone(),
        });
        let method = if !same_volume {
            MoveMethod::Copy
        } else if item.is_unit || cloud || !hard_links {
            MoveMethod::Rename
        } else {
            use_stage = true;
            MoveMethod::Stage
        };
        emit_move(
            &mut changes,
            group,
            item,
            &dest,
            method,
            &stage_root,
            renamed.then_some(clash),
        );
        moves.push(OrganizeMove {
            from: item.path.display().to_string(),
            to: dest.display().to_string(),
            renamed,
            reason: hit.reason.clone(),
        });
        for companion in &item.companions {
            let companion_name = companion_dest_name(companion, &item.path, &final_name);
            let companion_dest = final_folder.join(&companion_name);
            if companion_dest == *companion {
                continue;
            }
            emit_move(
                &mut changes,
                group,
                &OrganizeItem::file(companion.clone(), item.as_file()),
                &companion_dest,
                method,
                &stage_root,
                (companion_name
                    != companion
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default())
                .then_some(clash),
            );
            moves.push(OrganizeMove {
                from: companion.display().to_string(),
                to: companion_dest.display().to_string(),
                renamed: companion_name
                    != companion
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                reason: "companion file".to_string(),
            });
        }
        if let Some(hash) = &item.sha256
            && candidates.iter().any(|(path, file)| {
                path != &item.path
                    && file.sha256.as_ref() == Some(hash)
                    && path.file_name() == item.path.file_name()
            })
        {
            warnings.push(format!(
                "{} has an identical copy with the same name; organize keeps both, see deduplicate",
                item.path.display()
            ));
        }
        existing
            .entry(folder_key(&final_folder, ignore_case))
            .or_default()
            .insert(final_name);
    }

    let mut ordered = Vec::new();
    if use_stage {
        ordered.push(create_folder_draft(stage_root.clone()));
    }
    let mut needed: BTreeSet<PathBuf> = BTreeSet::new();
    for folder in &folders_needed {
        let mut current = folder.clone();
        while current.starts_with(&into) && current != into {
            needed.insert(current.clone());
            if !current.pop() {
                break;
            }
        }
    }
    for folder in needed {
        if fs.metadata(&folder).is_err() {
            ordered.push(create_folder_draft(folder));
        }
    }
    ordered.append(&mut changes);
    if use_stage {
        ordered.push(PlanChangeDraft {
            group: None,
            depends_on_sequence: None,
            kind: ChangeKind::RemoveEmptyFolder,
            old_path: Some(stage_root.clone()),
            new_path: None,
            keeper_path: None,
            meta_json: None,
            clash_style: None,
        });
    }
    changes = ordered;

    let plan = create_plan(
        store,
        fs.as_ref(),
        CreatePlanRequest {
            kind: PlanKind::Organize,
            groups,
            changes,
            allow_application: request.allow_application,
            watch_folders: request.watch_folders,
            source: request.source,
            app_version: request.app_version.clone(),
            extra_config: Some(serde_json::json!({
                "scheme": request.scheme,
                "into": into.display().to_string(),
                "clash_style": clash.as_str(),
                "allow_cross_volume": request.allow_cross_volume,
                "use_existing_catalog": request.use_existing_catalog,
            })),
            command: Some(OperationCommand::Organize),
        },
    )?;
    if use_stage
        && let Ok(device) = fs.device_for_path(&into)
        && let Ok(volume) = store
            .journal()
            .upsert_volume(device.stable_key, device.label)
        && let Some(id) = dataman_store::parse_plan_id(&plan.id)
        && let Ok(stored) = StoredPath::from_path(&stage_root)
    {
        let _ = store.journal().insert_stage(id, volume, stored);
    }

    Ok(OrganizePlanReport {
        plan,
        moves,
        left,
        units: units
            .iter()
            .map(|unit| format!("{} ({})", unit.path.display(), unit.reason))
            .collect(),
        warnings,
        broken_symlinks,
        needs_cross_volume,
    })
}

/// List built-in and saved schemes.
///
/// # Errors
///
/// Returns [`EngineError`] when the schemes folder cannot be listed.
pub fn list_schemes(
    store: &Store,
    source: OperationSource,
    app_version: &str,
) -> Result<SchemeListReport, EngineError> {
    let settings = serde_json::json!({ "command": "scheme", "action": "list" }).to_string();
    let operation_id = crate::devices::start_read_only(
        store,
        OperationCommand::Scheme,
        source,
        &settings,
        app_version,
    );
    let mut schemes: Vec<String> = builtin_scheme_names()
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    schemes.extend(store.data_dir().list_scheme_names()?);
    schemes.sort();
    schemes.dedup();
    let report = SchemeListReport {
        schemes,
        operation_id,
    };
    if let Some(id) = operation_id {
        crate::devices::finish_read_only(
            store,
            Some(id),
            dataman_model::OperationStatus::Finished,
            0,
            serde_json::to_string(&report).unwrap_or_else(|_| "{}".to_string()),
        );
    }
    Ok(report)
}

/// Save a new empty scheme.
///
/// # Errors
///
/// Returns [`EngineError`] when the name is unsafe or the file cannot be written.
pub fn new_scheme(store: &Store, name: &str) -> Result<dataman_model::Scheme, EngineError> {
    let scheme = dataman_model::Scheme {
        name: name.to_string(),
        ..dataman_model::Scheme::default()
    };
    store.data_dir().save_scheme(name, &scheme)?;
    Ok(scheme)
}

/// Validate a saved or built-in scheme.
///
/// # Errors
///
/// Returns [`EngineError`] when the scheme is missing or invalid.
pub fn validate_scheme(store: &Store, name: &str, language: &str) -> Result<(), EngineError> {
    let scheme = load_scheme(store, name, language)?;
    scheme
        .validate()
        .map_err(|(location, message)| EngineError::Safety {
            message: format!("{location}: {message}"),
        })?;
    Ok(())
}

#[derive(Clone, Copy)]
enum MoveMethod {
    Stage,
    Rename,
    Copy,
}

struct OrganizeItem {
    path: PathBuf,
    is_unit: bool,
    reason_unit: Option<String>,
    mime: Option<String>,
    media_json: Option<String>,
    sha256: Option<Vec<u8>>,
    when_ns: i128,
    online_only: bool,
    companions: Vec<PathBuf>,
    companion_of: Option<PathBuf>,
    file: CatalogFile,
}

impl OrganizeItem {
    fn file(path: PathBuf, file: &CatalogFile) -> Self {
        Self {
            path,
            is_unit: false,
            reason_unit: None,
            mime: file.mime.clone(),
            media_json: file.media_json.clone(),
            sha256: file.sha256.clone(),
            when_ns: taken_ns(file),
            online_only: file.flags & FLAG_ONLINE_ONLY != 0,
            companions: Vec::new(),
            companion_of: None,
            file: file.clone(),
        }
    }

    fn unit(path: PathBuf, reason: String, file: &CatalogFile) -> Self {
        let mut item = Self::file(path, file);
        item.is_unit = true;
        item.reason_unit = Some(reason);
        item
    }

    fn as_file(&self) -> &CatalogFile {
        &self.file
    }
}

fn taken_ns(file: &CatalogFile) -> i128 {
    let match_file = MatchFile {
        name: String::new(),
        extension: String::new(),
        mime: file.mime.clone(),
        media_json: file.media_json.clone(),
        has_camera: media_has_camera(file.media_json.as_deref()),
        mtime_ns: file.mtime_ns,
    };
    if let Some((year, month, day)) = taken_ymd(&match_file) {
        return i128::from(days_from_civil(year, month, day)) * 86_400 * 1_000_000_000;
    }
    file.mtime_ns.map(i128::from).unwrap_or(0)
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u32;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    i64::from(era) * 146_097 + i64::from(doe) - 719_468
}

fn match_item(
    scheme: &dataman_model::Scheme,
    item: &OrganizeItem,
    language: &str,
) -> Option<crate::organize_match::MatchHit> {
    let name = item
        .path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    if item.is_unit {
        if let Some(hit) = match_file(
            scheme,
            &MatchFile {
                name: name.clone(),
                extension: String::new(),
                mime: None,
                media_json: None,
                has_camera: false,
                mtime_ns: item.file.mtime_ns,
            },
            language,
        ) {
            return Some(hit);
        }
        return Some(crate::organize_match::MatchHit {
            folder: "Projects".to_string(),
            reason: item
                .reason_unit
                .clone()
                .unwrap_or_else(|| "project folder".to_string()),
            user_rule: false,
        });
    }
    match_file(
        scheme,
        &MatchFile {
            name: name.clone(),
            extension: rule_extension(&name),
            mime: item.mime.clone(),
            media_json: item.media_json.clone(),
            has_camera: media_has_camera(item.media_json.as_deref()),
            mtime_ns: item.file.mtime_ns,
        },
        language,
    )
}

fn attach_companions(items: &mut [OrganizeItem], candidates: &[(PathBuf, CatalogFile)]) {
    let mut by_parent: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for (path, _) in candidates {
        if let Some(parent) = path.parent() {
            by_parent
                .entry(parent.to_path_buf())
                .or_default()
                .push(path.clone());
        }
    }
    let mut claimed = HashSet::new();
    for item in items.iter_mut() {
        if item.is_unit {
            continue;
        }
        let siblings = item
            .path
            .parent()
            .and_then(|parent| by_parent.get(parent))
            .cloned()
            .unwrap_or_default();
        for companion in companions_of(&item.path, &siblings) {
            if claimed.insert(companion.clone()) {
                item.companions.push(companion);
            }
        }
    }
    let companion_paths: HashSet<PathBuf> = items
        .iter()
        .flat_map(|item| item.companions.iter().cloned())
        .collect();
    for item in items.iter_mut() {
        if companion_paths.contains(&item.path) {
            item.companion_of = Some(item.path.clone());
        }
    }
}

fn emit_move(
    changes: &mut Vec<PlanChangeDraft>,
    group: usize,
    item: &OrganizeItem,
    dest: &Path,
    method: MoveMethod,
    stage_root: &Path,
    clash_style: Option<ClashStyle>,
) {
    match method {
        MoveMethod::Rename => {
            changes.push(PlanChangeDraft {
                group: Some(group),
                depends_on_sequence: None,
                kind: ChangeKind::Rename,
                old_path: Some(item.path.clone()),
                new_path: Some(dest.to_path_buf()),
                keeper_path: None,
                meta_json: None,
                clash_style,
            });
        }
        MoveMethod::Copy => {
            changes.push(PlanChangeDraft {
                group: Some(group),
                depends_on_sequence: None,
                kind: ChangeKind::CopyToVolume,
                old_path: Some(item.path.clone()),
                new_path: Some(dest.to_path_buf()),
                keeper_path: None,
                meta_json: None,
                clash_style,
            });
        }
        MoveMethod::Stage => {
            let staged = stage_root.join(
                dest.file_name()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("file")),
            );
            let staged = unique_stage_path(changes, staged);
            changes.push(PlanChangeDraft {
                group: Some(group),
                depends_on_sequence: None,
                kind: ChangeKind::AddHardLink,
                old_path: Some(item.path.clone()),
                new_path: Some(staged.clone()),
                keeper_path: None,
                meta_json: None,
                clash_style: None,
            });
            changes.push(PlanChangeDraft {
                group: Some(group),
                depends_on_sequence: None,
                kind: ChangeKind::Rename,
                old_path: Some(staged.clone()),
                new_path: Some(dest.to_path_buf()),
                keeper_path: None,
                meta_json: None,
                clash_style,
            });
            changes.push(PlanChangeDraft {
                group: Some(group),
                depends_on_sequence: None,
                kind: ChangeKind::RemoveOldName,
                old_path: Some(item.path.clone()),
                new_path: Some(dest.to_path_buf()),
                keeper_path: None,
                meta_json: None,
                clash_style: None,
            });
        }
    }
}

fn create_folder_draft(path: PathBuf) -> PlanChangeDraft {
    PlanChangeDraft {
        group: None,
        depends_on_sequence: None,
        kind: ChangeKind::CreateFolder,
        old_path: None,
        new_path: Some(path),
        keeper_path: None,
        meta_json: None,
        clash_style: None,
    }
}

fn unique_stage_path(changes: &[PlanChangeDraft], staged: PathBuf) -> PathBuf {
    let taken: HashSet<PathBuf> = changes
        .iter()
        .filter_map(|change| change.new_path.clone())
        .collect();
    if !taken.contains(&staged) {
        return staged;
    }
    let parent = staged.parent().unwrap_or(Path::new("")).to_path_buf();
    let name = staged
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let mut n = 2;
    loop {
        let candidate = parent.join(format!("{n}-{name}"));
        if !taken.contains(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

fn companion_dest_name(companion: &Path, main: &Path, new_main: &str) -> String {
    let old_main = main
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let companion_name = companion
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    if companion_name
        .to_ascii_lowercase()
        .starts_with(&old_main.to_ascii_lowercase())
    {
        return format!("{new_main}{}", &companion_name[old_main.len()..]);
    }
    let old_stem = file_stem_keep_compound(main).unwrap_or(old_main);
    let new_stem =
        file_stem_keep_compound(Path::new(new_main)).unwrap_or_else(|| new_main.to_string());
    if let Some(rest) = companion_name.strip_prefix(&old_stem) {
        format!("{new_stem}{rest}")
    } else {
        companion_name
    }
}

fn collect_broken_symlinks(fs: &dyn FileSystem, path: &Path, out: &mut Vec<String>) {
    let parent = if fs
        .metadata(path)
        .ok()
        .is_some_and(|meta| meta.kind == FileKind::Directory)
    {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    let Ok(entries) = fs.read_dir(parent) else {
        return;
    };
    for entry in entries {
        if entry.meta.kind != FileKind::Symlink {
            continue;
        }
        let link = parent.join(&entry.name);
        if let Ok(target) = fs.read_link(&link)
            && (target.starts_with(path) || path.starts_with(&target) || target.is_relative())
        {
            out.push(link.display().to_string());
        }
    }
}

fn existing_names(
    fs: &dyn FileSystem,
    root: &Path,
    ignore_case: bool,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut map = BTreeMap::new();
    collect_existing(fs, root, ignore_case, &mut map);
    map
}

fn collect_existing(
    fs: &dyn FileSystem,
    dir: &Path,
    ignore_case: bool,
    map: &mut BTreeMap<String, BTreeSet<String>>,
) {
    let Ok(entries) = fs.read_dir(dir) else {
        return;
    };
    let key = folder_key(dir, ignore_case);
    for entry in entries {
        let name = entry.name.to_string_lossy().into_owned();
        map.entry(key.clone()).or_default().insert(name.clone());
        if entry.meta.kind == FileKind::Directory {
            collect_existing(fs, &dir.join(entry.name), ignore_case, map);
        }
    }
}

fn folder_key(path: &Path, ignore_case: bool) -> String {
    let text = path.to_string_lossy();
    if ignore_case {
        text.to_ascii_lowercase()
    } else {
        text.into_owned()
    }
}

fn join_rel(root: &Path, relative: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in relative.split('/') {
        if !part.is_empty() {
            path.push(part);
        }
    }
    path
}

fn default_clash(store: &Store) -> ClashStyle {
    match store.data_dir().load_config() {
        Ok(Loaded::Current(config)) => config.organize.clash_style,
        Ok(Loaded::Newer { .. }) | Err(_) => ClashStyle::Number,
    }
}

fn refresh_catalog(
    store: &Store,
    fs: Arc<dyn FileSystem>,
    request: &OrganizeRequest,
) -> Result<(), EngineError> {
    let roots = if request.paths.is_empty() {
        vec![std::env::current_dir().map_err(|source| EngineError::Io {
            path: PathBuf::from("."),
            source,
        })?]
    } else {
        request.paths.clone()
    };
    run_catalog(
        store,
        fs,
        CatalogRequest {
            roots,
            exclude_globs: Vec::new(),
            exclude_classes: Vec::new(),
            archives: dataman_model::RecurseArchives::Off,
            metadata_only: false,
            resume: false,
            include_system: false,
            include_application: request.allow_application,
            source: request.source,
            app_version: request.app_version.clone(),
        },
        &dataman_analyze::CancelToken::new(),
    )?;
    Ok(())
}

fn resolve_roots(paths: &[PathBuf]) -> Result<Vec<PathBuf>, EngineError> {
    let inputs = if paths.is_empty() {
        vec![std::env::current_dir().map_err(|source| EngineError::Io {
            path: PathBuf::from("."),
            source,
        })?]
    } else {
        paths.to_vec()
    };
    let mut roots = Vec::new();
    for path in inputs {
        let absolute = if path.is_absolute() {
            path
        } else {
            std::env::current_dir()
                .map_err(|source| EngineError::Io {
                    path: PathBuf::from("."),
                    source,
                })?
                .join(path)
        };
        if !absolute.exists() {
            return Err(EngineError::MissingRoot { path: absolute });
        }
        roots.push(absolute);
    }
    Ok(roots)
}

fn resolve_into(request: &OrganizeRequest, roots: &[PathBuf]) -> Result<PathBuf, EngineError> {
    if let Some(into) = &request.into {
        let absolute = if into.is_absolute() {
            into.clone()
        } else {
            std::env::current_dir()
                .map_err(|source| EngineError::Io {
                    path: PathBuf::from("."),
                    source,
                })?
                .join(into)
        };
        return Ok(absolute);
    }
    roots.first().cloned().ok_or_else(|| EngineError::Safety {
        message: "organize needs a folder".to_string(),
    })
}

fn path_in_roots(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| path.starts_with(root))
}
