//! Exact and near-duplicate search that saves a plan.
//!
//! Disk files stay unchanged until the plan is approved and committed.
//! Hard links to one file are not duplicates. Symlinks are never followed.
//! Online-only cloud files are metadata only and are never opened.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dataman_analyze::CancelToken;
use dataman_model::{
    ChangeKind, DeviceClass, EntryKind, OperationCommand, OperationSource, Origin, PlanKind,
    RecurseArchives, Sensitivity, StoredPath,
};
use dataman_platform::{FileKind, FileSystem};
use dataman_store::{CatalogFile, Loaded, Store};
use serde::Serialize;

use crate::catalog::{CatalogRequest, FLAG_ONLINE_ONLY, run_catalog};
use crate::error::EngineError;
use crate::plan::{
    CreatePlanRequest, PlanChangeDraft, PlanGroupDraft, PlanShowReport, create_plan,
};

/// How extra copies are removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DedupeRemoval {
    /// Move extra copies to the trash.
    Trash,
    /// Delete extra copies permanently.
    Delete,
}

impl DedupeRemoval {
    /// Change kind used for extra copies.
    #[must_use]
    pub const fn change_kind(self) -> ChangeKind {
        match self {
            Self::Trash => ChangeKind::MoveToTrash,
            Self::Delete => ChangeKind::DeletePermanently,
        }
    }

    /// English name stored in JSON and `--help`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Trash => "trash",
            Self::Delete => "delete",
        }
    }
}

/// Inputs for `dataman deduplicate`.
#[derive(Debug, Clone)]
pub struct DedupeRequest {
    /// Folders to search. Empty means the current directory.
    pub paths: Vec<PathBuf>,
    /// Also find near-duplicates.
    pub near: bool,
    /// MIME types or prefixes such as `image`. Empty means every type.
    pub types: Vec<String>,
    /// Trash or permanent delete.
    pub removal: DedupeRemoval,
    /// Skip the catalog refresh.
    pub use_existing_catalog: bool,
    /// Allow application files.
    pub allow_application: bool,
    /// Remove every copy. Needs [`Self::confirm_delete_all`].
    pub delete_all: bool,
    /// Typed confirmation for delete-all.
    pub confirm_delete_all: bool,
    /// Watch folders while the plan is open.
    pub watch_folders: bool,
    /// Front end.
    pub source: OperationSource,
    /// Application version.
    pub app_version: String,
}

/// One name in a duplicate set.
#[derive(Debug, Clone, Serialize)]
pub struct DedupeName {
    /// Display path.
    pub path: String,
    /// True when this name is kept.
    pub keep: bool,
}

/// One exact-duplicate set in the saved plan.
#[derive(Debug, Clone, Serialize)]
pub struct DedupeSet {
    /// Group title.
    pub title: String,
    /// Why this set was suggested.
    pub reason: String,
    /// Size of one copy, in bytes.
    pub size: i64,
    /// Distinct file identities in the set.
    pub copies: usize,
    /// Names, keepers first.
    pub names: Vec<DedupeName>,
    /// True when the set is listed and left unchanged.
    pub keep_all: bool,
    /// Preview and diff lines for a near-duplicate pair.
    pub preview: Vec<String>,
    /// Suggested keeper path, when one copy is preferred.
    pub keeper: String,
    /// Bytes a suggested or offered patch would save, if known.
    pub patch_saving_bytes: Option<u64>,
}

/// Result of creating an exact-dedupe plan.
#[derive(Debug, Clone, Serialize)]
pub struct DedupePlanReport {
    /// Saved plan.
    pub plan: PlanShowReport,
    /// Duplicate sets, including keep-all sets.
    pub sets: Vec<DedupeSet>,
    /// Empty files, listed separately and never treated as duplicates.
    pub empty_files: Vec<String>,
    /// Extra copies the plan will remove.
    pub removals: usize,
    /// Bytes freed if every removal runs and trash is later emptied.
    pub bytes_freed: i64,
}

/// Create a saved dedupe plan. Disk files stay unchanged.
///
/// # Errors
///
/// Returns [`EngineError`] when delete-all lacks confirmation, the catalog
/// cannot be refreshed, or the journal cannot record the plan.
pub fn create_dedupe_plan(
    store: &Store,
    fs: Arc<dyn FileSystem>,
    request: DedupeRequest,
) -> Result<DedupePlanReport, EngineError> {
    crate::plan::require_changes(store)?;
    if request.delete_all && !request.confirm_delete_all {
        return Err(EngineError::DeleteAllNeedsConfirm);
    }
    if !request.use_existing_catalog {
        refresh_catalog(store, Arc::clone(&fs), &request)?;
    }
    let roots = resolve_roots(&request.paths)?;
    let catalog = store.catalog().map_err(|_| EngineError::CatalogDamaged)?;
    let reader = catalog.reader()?;
    let files = reader.present_files()?;
    let mut empty_files = Vec::new();
    let mut candidates = Vec::new();
    for file in files {
        if !path_in_roots(&file.path.to_display_string(), &roots) {
            continue;
        }
        if file.kind != EntryKind::File.code() {
            continue;
        }
        if file.flags & FLAG_ONLINE_ONLY != 0 {
            continue;
        }
        if file.size == 0 {
            empty_files.push(file.path.to_display_string());
            continue;
        }
        if file.content_id.is_none() || file.sha256.as_ref().is_none_or(Vec::is_empty) {
            continue;
        }
        if !type_matches(file.mime.as_deref(), &request.types) {
            continue;
        }
        candidates.push(file);
    }
    empty_files.sort();
    empty_files.dedup();

    let sets = build_sets(fs.as_ref(), &candidates, &roots, request.allow_application);
    let mut groups = Vec::new();
    let mut changes = Vec::new();
    let mut report_sets = Vec::new();
    let mut removals = 0_usize;
    let mut bytes_freed = 0_i64;
    let kind = request.removal.change_kind();

    for set in sets {
        let group_index = groups.len();
        groups.push(PlanGroupDraft {
            title: set.title.clone(),
            reason: set.reason.clone(),
        });
        let keep_all = set.keep_all && !request.delete_all;
        let mut names = Vec::new();
        if request.delete_all {
            for identity in &set.identities {
                for name in &identity.names {
                    names.push(DedupeName {
                        path: name.path.to_display_string(),
                        keep: false,
                    });
                    changes.push(PlanChangeDraft {
                        group: Some(group_index),
                        depends_on_sequence: None,
                        kind,
                        old_path: Some(name.path.to_path_buf()?),
                        new_path: None,
                        keeper_path: None,
                        meta_json: None,

                        clash_style: None,
                    });
                    removals += 1;
                    bytes_freed = bytes_freed.saturating_add(set.size);
                }
            }
        } else if keep_all {
            for identity in &set.identities {
                for name in &identity.names {
                    names.push(DedupeName {
                        path: name.path.to_display_string(),
                        keep: true,
                    });
                }
            }
        } else {
            let keeper = &set.identities[set.keeper];
            let keeper_path = keeper.names[0].path.to_path_buf()?;
            for (index, identity) in set.identities.iter().enumerate() {
                let keep = index == set.keeper;
                for name in &identity.names {
                    names.push(DedupeName {
                        path: name.path.to_display_string(),
                        keep,
                    });
                    if keep {
                        continue;
                    }
                    changes.push(PlanChangeDraft {
                        group: Some(group_index),
                        depends_on_sequence: None,
                        kind,
                        old_path: Some(name.path.to_path_buf()?),
                        new_path: None,
                        keeper_path: Some(keeper_path.clone()),
                        meta_json: None,

                        clash_style: None,
                    });
                    removals += 1;
                }
            }
            if set.identities.len() > 1 {
                bytes_freed = bytes_freed.saturating_add(
                    set.size
                        .saturating_mul(i64::try_from(set.identities.len() - 1).unwrap_or(0)),
                );
            }
        }
        names.sort_by(|left, right| right.keep.cmp(&left.keep).then(left.path.cmp(&right.path)));
        let keeper = names
            .iter()
            .find(|name| name.keep)
            .map(|name| name.path.clone())
            .unwrap_or_default();
        report_sets.push(DedupeSet {
            title: set.title,
            reason: set.reason,
            size: set.size,
            copies: set.identities.len(),
            names,
            keep_all,
            preview: Vec::new(),
            keeper,
            patch_saving_bytes: None,
        });
    }

    if request.near {
        let near =
            crate::near::near_sets(store, Arc::clone(&fs), &candidates, &roots, &request.types)?;
        for mut set in near {
            let group_index = groups.len();
            crate::patch::apply_near_patches(
                store,
                fs.as_ref(),
                &mut set,
                &candidates,
                &mut crate::patch::NearPatchSink {
                    removal: request.removal,
                    group_index,
                    changes: &mut changes,
                    removals: &mut removals,
                    bytes_freed: &mut bytes_freed,
                },
            )?;
            groups.push(PlanGroupDraft {
                title: set.title.clone(),
                reason: set.reason.clone(),
            });
            report_sets.push(set);
        }
    }

    let plan = create_plan(
        store,
        fs.as_ref(),
        CreatePlanRequest {
            kind: PlanKind::Deduplicate,
            groups,
            changes,
            allow_application: request.allow_application,
            watch_folders: request.watch_folders,
            source: request.source,
            app_version: request.app_version.clone(),
            extra_config: Some(serde_json::json!({
                "exact": true,
                "near": request.near,
                "remove": request.removal.as_str(),
                "delete_all": request.delete_all,
                "use_existing_catalog": request.use_existing_catalog,
            })),
            command: Some(OperationCommand::Deduplicate),
        },
    )?;
    Ok(DedupePlanReport {
        plan,
        sets: report_sets,
        empty_files,
        removals,
        bytes_freed,
    })
}

/// Default removal from `config.json`, or trash when the file cannot be read.
#[must_use]
pub fn default_removal(store: &Store) -> DedupeRemoval {
    match store.data_dir().load_config() {
        Ok(Loaded::Current(config)) => match config.removal.default {
            dataman_model::RemovalDefault::Delete => DedupeRemoval::Delete,
            dataman_model::RemovalDefault::Trash => DedupeRemoval::Trash,
        },
        _ => DedupeRemoval::Trash,
    }
}

fn refresh_catalog(
    store: &Store,
    fs: Arc<dyn FileSystem>,
    request: &DedupeRequest,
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
            exclude_classes: Vec::<DeviceClass>::new(),
            archives: RecurseArchives::Off,
            metadata_only: false,
            resume: false,
            include_system: true,
            include_application: true,
            source: request.source,
            app_version: request.app_version.clone(),
        },
        &CancelToken::new(),
    )?;
    Ok(())
}

struct NameRef {
    path: StoredPath,
}

struct IdentityGroup {
    names: Vec<NameRef>,
    size: i64,
    mtime_ns: i64,
    origin: i64,
    sensitivity: i64,
    in_project: bool,
    display: String,
}

struct DuplicateSet {
    title: String,
    reason: String,
    size: i64,
    identities: Vec<IdentityGroup>,
    keeper: usize,
    keep_all: bool,
}

fn build_sets(
    fs: &dyn FileSystem,
    files: &[CatalogFile],
    roots: &[String],
    allow_application: bool,
) -> Vec<DuplicateSet> {
    let mut by_hash: BTreeMap<Vec<u8>, Vec<&CatalogFile>> = BTreeMap::new();
    for file in files {
        if let Some(hash) = &file.sha256 {
            by_hash.entry(hash.clone()).or_default().push(file);
        }
    }
    let mut sets = Vec::new();
    for group in by_hash.into_values() {
        let identities = group_identities(fs, &group, roots);
        if identities.len() < 2 {
            continue;
        }
        let size = identities[0].size;
        let sensitive = identities
            .iter()
            .any(|identity| identity.sensitivity != Sensitivity::None.code());
        let system = identities
            .iter()
            .any(|identity| identity.origin == Origin::System.code());
        let application = identities
            .iter()
            .any(|identity| identity.origin == Origin::Application.code());
        let all_project = identities.iter().all(|identity| identity.in_project);
        let keep_all = sensitive || system || all_project || (application && !allow_application);
        let keeper = pick_keeper(&identities);
        let title = identities[keeper]
            .names
            .first()
            .map(|name| {
                name.path
                    .to_path_buf()
                    .ok()
                    .and_then(|path| {
                        path.file_name()
                            .map(|value| value.to_string_lossy().into_owned())
                    })
                    .unwrap_or_else(|| identities[keeper].display.clone())
            })
            .unwrap_or_else(|| "duplicates".to_string());
        let reason = if sensitive {
            "dedupe-keep-sensitive".to_string()
        } else if system {
            "dedupe-keep-system".to_string()
        } else if all_project {
            "dedupe-keep-project".to_string()
        } else if application && !allow_application {
            "dedupe-keep-application".to_string()
        } else {
            "dedupe-keep-one".to_string()
        };
        sets.push(DuplicateSet {
            title,
            reason,
            size,
            identities,
            keeper,
            keep_all,
        });
    }
    sets.sort_by(|left, right| left.title.cmp(&right.title));
    sets
}

fn group_identities(
    fs: &dyn FileSystem,
    files: &[&CatalogFile],
    roots: &[String],
) -> Vec<IdentityGroup> {
    let mut map: HashMap<IdentityKey, IdentityGroup> = HashMap::new();
    for file in files {
        let key = identity_key(file);
        let path = file.path.clone();
        let display = path.to_display_string();
        let in_project = in_project_folder(fs, &path, roots);
        map.entry(key)
            .and_modify(|group| {
                group.names.push(NameRef { path: path.clone() });
                group.in_project |= in_project;
                if display < group.display {
                    group.display = display.clone();
                }
            })
            .or_insert_with(|| IdentityGroup {
                names: vec![NameRef { path }],
                size: file.size,
                mtime_ns: file.mtime_ns.unwrap_or(i64::MAX),
                origin: file.origin,
                sensitivity: file.sensitivity,
                in_project,
                display,
            });
    }
    let mut identities: Vec<IdentityGroup> = map.into_values().collect();
    for identity in &mut identities {
        identity.names.sort_by(|left, right| {
            left.path
                .to_display_string()
                .cmp(&right.path.to_display_string())
        });
    }
    identities.sort_by(|left, right| left.display.cmp(&right.display));
    identities
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct IdentityKey {
    device: String,
    file_id: Vec<u8>,
    fallback: i64,
}

fn identity_key(file: &CatalogFile) -> IdentityKey {
    match &file.file_id {
        Some(file_id) if !file_id.is_empty() => IdentityKey {
            device: file.device_key.clone(),
            file_id: file_id.clone(),
            fallback: 0,
        },
        _ => IdentityKey {
            device: file.device_key.clone(),
            file_id: Vec::new(),
            fallback: file.id,
        },
    }
}

fn pick_keeper(identities: &[IdentityGroup]) -> usize {
    let mut best = 0;
    for (index, identity) in identities.iter().enumerate().skip(1) {
        if keeper_better(identity, &identities[best]) {
            best = index;
        }
    }
    best
}

fn keeper_better(candidate: &IdentityGroup, current: &IdentityGroup) -> bool {
    let candidate_rank = keeper_rank(candidate);
    let current_rank = keeper_rank(current);
    candidate_rank > current_rank
        || (candidate_rank == current_rank && candidate.mtime_ns < current.mtime_ns)
        || (candidate_rank == current_rank
            && candidate.mtime_ns == current.mtime_ns
            && candidate.display < current.display)
}

fn keeper_rank(identity: &IdentityGroup) -> i32 {
    let mut rank = 0;
    if identity.in_project {
        rank += 8;
    }
    if !in_casual_folder(&identity.display) {
        rank += 4;
    }
    if !copy_like_name(&identity.display) {
        rank += 2;
    }
    rank
}

fn in_casual_folder(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("/downloads/")
        || lower.contains("\\downloads\\")
        || lower.contains("/desktop/")
        || lower.contains("\\desktop\\")
        || lower.contains("/tmp/")
        || lower.contains("/var/tmp/")
        || lower.contains("/temp/")
        || lower.contains("\\temp\\")
}

fn copy_like_name(path: &str) -> bool {
    let name = Path::new(path)
        .file_name()
        .map(|value| value.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    name.contains("copy") || name.contains("(1)")
}

fn in_project_folder(fs: &dyn FileSystem, path: &StoredPath, roots: &[String]) -> bool {
    let Ok(mut current) = path.to_path_buf() else {
        return false;
    };
    if !current.pop() {
        return false;
    }
    loop {
        if is_never_unit(&current, roots) {
            return false;
        }
        if folder_is_unit(fs, &current) {
            return true;
        }
        if !current.pop() {
            return false;
        }
    }
}

fn is_never_unit(path: &Path, roots: &[String]) -> bool {
    let text = path.display().to_string();
    if roots.iter().any(|root| path_eq(&text, root)) {
        return true;
    }
    if path.parent().is_none() {
        return true;
    }
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(name.as_str(), "desktop" | "documents" | "home")
        || text == "/"
        || text.ends_with(":\\")
}

fn folder_is_unit(fs: &dyn FileSystem, path: &Path) -> bool {
    const ALWAYS: &[&str] = &[
        ".git",
        ".hg",
        ".svn",
        ".jj",
        "Cargo.toml",
        "package.json",
        "pyproject.toml",
        "go.mod",
        "pom.xml",
        "CMakeLists.txt",
        ".sln",
    ];
    let Ok(entries) = fs.read_dir(path) else {
        return false;
    };
    let names: HashSet<String> = entries
        .iter()
        .filter(|entry| entry.meta.kind != FileKind::Symlink)
        .map(|entry| entry.name.to_string_lossy().into_owned())
        .collect();
    if ALWAYS.iter().any(|marker| names.contains(*marker)) {
        return true;
    }
    names.iter().any(|name| name.ends_with(".sln"))
}

fn type_matches(mime: Option<&str>, types: &[String]) -> bool {
    if types.is_empty() {
        return true;
    }
    let Some(mime) = mime else {
        return types.iter().any(|wanted| wanted == "unknown");
    };
    types.iter().any(|wanted| {
        mime == wanted
            || mime.starts_with(&format!("{wanted}/"))
            || wanted
                .strip_suffix("/*")
                .is_some_and(|prefix| mime.starts_with(&format!("{prefix}/")))
    })
}

fn resolve_roots(paths: &[PathBuf]) -> Result<Vec<String>, EngineError> {
    let mut roots = Vec::new();
    let inputs = if paths.is_empty() {
        vec![std::env::current_dir().map_err(|source| EngineError::Io {
            path: PathBuf::from("."),
            source,
        })?]
    } else {
        paths.to_vec()
    };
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
        roots.push(absolute.display().to_string());
        if let Ok(canonical) = absolute.canonicalize() {
            let text = canonical.display().to_string();
            if !roots.contains(&text) {
                roots.push(text);
            }
        }
    }
    Ok(roots)
}

fn path_in_roots(path: &str, roots: &[String]) -> bool {
    if roots.is_empty() {
        return true;
    }
    roots
        .iter()
        .any(|root| path_is_inside(path, root) || path_eq(path, root))
}

fn path_is_inside(path: &str, root: &str) -> bool {
    if path_eq(path, root) {
        return true;
    }
    let trimmed = root.trim_end_matches(['/', '\\']);
    path.starts_with(&format!("{trimmed}/")) || path.starts_with(&format!("{trimmed}\\"))
}

fn path_eq(left: &str, right: &str) -> bool {
    left.trim_end_matches(['/', '\\']) == right.trim_end_matches(['/', '\\'])
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::{copy_like_name, in_casual_folder, type_matches};

    #[test]
    fn copy_names_and_casual_folders_are_detected() {
        assert!(copy_like_name("/tmp/photo copy.jpg"));
        assert!(copy_like_name("/photos/IMG (1).jpeg"));
        assert!(!copy_like_name("/photos/IMG.jpeg"));
        assert!(in_casual_folder("/home/me/Downloads/a.txt"));
        assert!(!in_casual_folder("/home/me/Documents/a.txt"));
    }

    #[test]
    fn type_filter_accepts_prefixes() {
        assert!(type_matches(Some("image/jpeg"), &["image".to_string()]));
        assert!(type_matches(Some("image/jpeg"), &["image/*".to_string()]));
        assert!(!type_matches(Some("text/plain"), &["image".to_string()]));
        assert!(type_matches(Some("text/plain"), &[]));
    }
}
