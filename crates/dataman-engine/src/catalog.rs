//! Two-stage catalog: list names and metadata, then read contents once.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dataman_analyze::{CancelToken, MemoryBudget, hash_typed};
use dataman_model::{
    AnalysisState, DeviceClass, EntryKind, FileClass, IssueCode, OperationCommand, OperationSource,
    OperationStatus, Origin, Presence, RecurseArchives, ScanState, Sensitivity, StoredPath,
    TypeHashStatus,
};
use dataman_platform::{DataFolderExclusion, DeviceInfo, FileKind, FileMeta, FileSystem};
use dataman_store::{
    CatalogWrite, ContentInsert, DeviceRow, DirectoryRow, EntryAnalysis, EntryRow, IssueRow,
    OperationProgress, ScanInsert, ScanRootRow, ScanUpdate, SimilarityInsert, Store,
    TypeHashUpdate,
};
use dataman_worker::{WorkerConfig, WorkerPool};
use serde::Serialize;

use crate::classify::{class_for, origin_for, sensitivity_from_header, sensitivity_from_name};
use crate::control::{CatalogControl, CatalogStage};
use crate::devices::{finish_read_only_full, start_read_only_resume};
use crate::error::EngineError;
use crate::glob::glob_match;
use crate::lock::CatalogLock;

/// Hidden flag.
pub const FLAG_HIDDEN: i64 = 1 << 0;
/// Read-only flag.
pub const FLAG_READ_ONLY: i64 = 1 << 1;
/// Online-only cloud placeholder.
pub const FLAG_ONLINE_ONLY: i64 = 1 << 3;

/// Inputs for one catalog run.
#[derive(Debug, Clone)]
pub struct CatalogRequest {
    /// Roots to catalog. Empty means the current directory.
    pub roots: Vec<PathBuf>,
    /// Extra exclude globs.
    pub exclude_globs: Vec<String>,
    /// Device classes to skip.
    pub exclude_classes: Vec<DeviceClass>,
    /// Archive recursion. Extraction is not in this revision.
    pub archives: RecurseArchives,
    /// Record metadata only; do not read contents.
    pub metadata_only: bool,
    /// Continue the latest unfinished scan.
    pub resume: bool,
    /// Include files classified as system content.
    pub include_system: bool,
    /// Include files classified as application content.
    pub include_application: bool,
    /// Front end that started the run.
    pub source: OperationSource,
    /// Application version stored with the scan.
    pub app_version: String,
}

/// Totals from one catalog run.
#[derive(Debug, Clone, Serialize)]
pub struct CatalogReport {
    /// Scan id.
    pub scan_id: i64,
    /// Files seen.
    pub files_seen: i64,
    /// Bytes seen.
    pub bytes_seen: i64,
    /// Bytes hashed.
    pub bytes_hashed: i64,
    /// Files skipped.
    pub files_skipped: i64,
    /// Files that failed.
    pub files_failed: i64,
    /// Journal operation number, if recorded.
    pub operation_id: Option<i64>,
    /// True when some files were skipped.
    pub finished_with_skips: bool,
}

struct Counters {
    files_seen: i64,
    bytes_seen: i64,
    bytes_hashed: i64,
    files_skipped: i64,
    files_failed: i64,
}

/// Run a catalog scan.
///
/// # Errors
///
/// Returns [`EngineError`] when the scan cannot start, is cancelled, or the
/// catalog cannot be written.
pub fn run_catalog(
    store: &Store,
    fs: Arc<dyn FileSystem>,
    request: CatalogRequest,
    cancel: &CancelToken,
) -> Result<CatalogReport, EngineError> {
    run_catalog_with_control(store, fs, request, &CatalogControl::new(cancel.clone()))
}

/// Run a catalog scan and publish progress through `control`.
///
/// # Errors
///
/// Returns [`EngineError`] when the scan cannot start, is cancelled, or the
/// catalog cannot be written.
pub fn run_catalog_with_control(
    store: &Store,
    fs: Arc<dyn FileSystem>,
    request: CatalogRequest,
    control: &CatalogControl,
) -> Result<CatalogReport, EngineError> {
    let _lock = CatalogLock::acquire(store.data_dir().root())?;
    let catalog = store.catalog().map_err(|_| EngineError::CatalogDamaged)?;
    let exclusion = store
        .data_dir()
        .exclusion()
        .map_err(|error| EngineError::Io {
            path: store.data_dir().root().to_path_buf(),
            source: std::io::Error::other(error.to_string()),
        })?;

    let config = match store.data_dir().load_config() {
        Ok(dataman_store::Loaded::Current(config)) => config,
        Ok(dataman_store::Loaded::Newer { .. }) | Err(_) => dataman_model::Config::default(),
    };
    let mut exclude_globs = config.catalog.exclude_globs.clone();
    exclude_globs.extend(request.exclude_globs.iter().cloned());
    let exclude_classes = if request.exclude_classes.is_empty() {
        config.catalog.exclude_device_classes.clone()
    } else {
        request.exclude_classes.clone()
    };

    let settings = serde_json::json!({
        "roots": request.roots.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
        "exclude_globs": exclude_globs,
        "exclude_classes": exclude_classes,
        "archives": request.archives,
        "metadata_only": request.metadata_only,
        "resume": request.resume,
        "include_system": request.include_system,
        "include_application": request.include_application,
    })
    .to_string();

    let resumes_id = if request.resume {
        store.journal().reader().ok().and_then(|reader| {
            reader
                .latest_interrupted(OperationCommand::Catalog)
                .ok()
                .flatten()
        })
    } else {
        None
    };
    let operation_id = start_read_only_resume(
        store,
        OperationCommand::Catalog,
        request.source,
        &settings,
        &request.app_version,
        resumes_id,
    );

    let result = run_catalog_inner(
        store,
        catalog,
        fs,
        &request,
        &exclude_globs,
        &exclude_classes,
        &exclusion,
        control,
        &config,
        operation_id,
    );
    control.finish();

    match result {
        Ok(report) => {
            let status = if report.finished_with_skips {
                OperationStatus::FinishedWithSkips
            } else {
                OperationStatus::Finished
            };
            finish_read_only_full(
                store,
                operation_id,
                status,
                OperationProgress {
                    files_seen: report.files_seen,
                    files_skipped: report.files_skipped,
                    files_failed: report.files_failed,
                    bytes_read: report.bytes_hashed,
                    ..OperationProgress::default()
                },
                serde_json::to_string(&report).unwrap_or_else(|_| "{}".to_string()),
                None,
            );
            Ok(report)
        }
        Err(error) => {
            let status = if matches!(error, EngineError::Interrupted) {
                OperationStatus::Interrupted
            } else {
                OperationStatus::Failed
            };
            finish_read_only_full(
                store,
                operation_id,
                status,
                OperationProgress::default(),
                "{}".to_string(),
                Some(error.to_string()),
            );
            Err(error)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_catalog_inner(
    store: &Store,
    catalog: &dataman_store::CatalogDb,
    fs: Arc<dyn FileSystem>,
    request: &CatalogRequest,
    exclude_globs: &[String],
    exclude_classes: &[DeviceClass],
    exclusion: &DataFolderExclusion,
    control: &CatalogControl,
    config: &dataman_model::Config,
    operation_id: Option<i64>,
) -> Result<CatalogReport, EngineError> {
    let mut counters = Counters {
        files_seen: 0,
        bytes_seen: 0,
        bytes_hashed: 0,
        files_skipped: 0,
        files_failed: 0,
    };
    let mut last_journal = Instant::now();

    let (scan_id, roots) = if request.resume {
        resume_scan(catalog, fs.as_ref())?
    } else {
        start_scan(catalog, fs.as_ref(), request, exclude_classes)?
    };

    catalog.write(CatalogWrite::UpdateScan(ScanUpdate {
        id: scan_id,
        state: ScanState::Listing,
        files_seen: 0,
        bytes_seen: 0,
        bytes_hashed: 0,
        finished: false,
    }))?;

    for (root, device) in &roots {
        if !control.wait_if_paused() {
            interrupt_scan(catalog, scan_id, &counters)?;
            return Err(EngineError::Interrupted);
        }
        if exclude_classes.contains(&device.class) {
            counters.files_skipped += 1;
            continue;
        }
        catalog.write(CatalogWrite::UpsertDevice(device_row(device)?))?;
        let device_id = catalog
            .reader()?
            .device_id(&device.stable_key)?
            .ok_or(EngineError::CatalogDamaged)?;
        catalog.write(CatalogWrite::InsertScanRoot(ScanRootRow {
            scan_id,
            device_id,
            path: StoredPath::from_path(root)?,
        }))?;
        if let Err(error) = list_root(
            catalog,
            fs.as_ref(),
            scan_id,
            root,
            device,
            device_id,
            exclude_globs,
            exclude_classes,
            exclusion,
            request.metadata_only,
            request.include_system,
            request.include_application,
            control,
            &mut counters,
        ) {
            if matches!(error, EngineError::Interrupted) {
                interrupt_scan(catalog, scan_id, &counters)?;
            }
            return Err(error);
        }
        maybe_update_journal(store, operation_id, &counters, &mut last_journal);
        control.record(
            CatalogStage::Listing,
            u64::try_from(counters.files_seen).unwrap_or(0),
            u64::try_from(counters.bytes_seen).unwrap_or(0),
            u64::try_from(counters.files_failed).unwrap_or(0),
            None,
            None,
            None,
        );
    }

    catalog.flush()?;
    catalog.write(CatalogWrite::UpdateScan(ScanUpdate {
        id: scan_id,
        state: ScanState::Analyzing,
        files_seen: counters.files_seen,
        bytes_seen: counters.bytes_seen,
        bytes_hashed: counters.bytes_hashed,
        finished: false,
    }))?;
    control.record(
        CatalogStage::Analyzing,
        u64::try_from(counters.files_seen).unwrap_or(0),
        u64::try_from(counters.bytes_hashed).unwrap_or(0),
        u64::try_from(counters.files_failed).unwrap_or(0),
        None,
        u64::try_from(counters.files_seen).ok(),
        u64::try_from(counters.bytes_seen).ok(),
    );

    if !request.metadata_only {
        if let Err(error) = analyze_pending(
            catalog,
            fs,
            scan_id,
            control,
            config,
            &mut counters,
            store,
            operation_id,
            &mut last_journal,
        ) {
            if matches!(error, EngineError::Interrupted) {
                interrupt_scan(catalog, scan_id, &counters)?;
            }
            return Err(error);
        }
    } else {
        skip_pending(catalog, scan_id, &mut counters)?;
    }

    if control.is_cancelled() {
        interrupt_scan(catalog, scan_id, &counters)?;
        return Err(EngineError::Interrupted);
    }

    catalog.write(CatalogWrite::UpdateScan(ScanUpdate {
        id: scan_id,
        state: ScanState::Complete,
        files_seen: counters.files_seen,
        bytes_seen: counters.bytes_seen,
        bytes_hashed: counters.bytes_hashed,
        finished: true,
    }))?;
    catalog.flush()?;

    Ok(CatalogReport {
        scan_id,
        files_seen: counters.files_seen,
        bytes_seen: counters.bytes_seen,
        bytes_hashed: counters.bytes_hashed,
        files_skipped: counters.files_skipped,
        files_failed: counters.files_failed,
        operation_id,
        finished_with_skips: counters.files_skipped > 0 || counters.files_failed > 0,
    })
}

fn start_scan(
    catalog: &dataman_store::CatalogDb,
    fs: &dyn FileSystem,
    request: &CatalogRequest,
    exclude_classes: &[DeviceClass],
) -> Result<(i64, Vec<(PathBuf, DeviceInfo)>), EngineError> {
    let roots = resolve_roots(&request.roots)?;
    let config_json = serde_json::to_string(&serde_json::json!({
        "roots": roots.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
        "metadata_only": request.metadata_only,
        "archives": request.archives,
        "exclude_classes": exclude_classes,
    }))?;
    let scan_id = catalog.write(CatalogWrite::InsertScan(ScanInsert {
        state: ScanState::Listing,
        config_json,
        app_version: request.app_version.clone(),
    }))?;
    let mut resolved = Vec::new();
    for root in roots {
        let meta = fs
            .metadata(&root)
            .map_err(|_| EngineError::MissingRoot { path: root.clone() })?;
        let _ = meta;
        let device = fs.device_for_path(&root)?;
        resolved.push((root, device));
    }
    Ok((scan_id, resolved))
}

fn resume_scan(
    catalog: &dataman_store::CatalogDb,
    fs: &dyn FileSystem,
) -> Result<(i64, Vec<(PathBuf, DeviceInfo)>), EngineError> {
    let reader = catalog.reader()?;
    let scan = reader
        .unfinished_scan()?
        .ok_or(EngineError::NothingToResume)?;
    let roots = reader.scan_roots(scan.id)?;
    let mut resolved = Vec::new();
    for root in roots {
        let path = root.path.to_path_buf()?;
        let device = fs.device_for_path(&path)?;
        resolved.push((path, device));
    }
    if resolved.is_empty() {
        return Err(EngineError::NothingToResume);
    }
    Ok((scan.id, resolved))
}

fn resolve_roots(roots: &[PathBuf]) -> Result<Vec<PathBuf>, EngineError> {
    if roots.is_empty() {
        let cwd = std::env::current_dir().map_err(|source| EngineError::Io {
            path: PathBuf::from("."),
            source,
        })?;
        return Ok(vec![cwd]);
    }
    let mut resolved = Vec::new();
    for root in roots {
        resolved.push(root.clone());
    }
    Ok(resolved)
}

#[allow(clippy::too_many_arguments)]
fn list_root(
    catalog: &dataman_store::CatalogDb,
    fs: &dyn FileSystem,
    scan_id: i64,
    root: &Path,
    device: &DeviceInfo,
    device_id: i64,
    exclude_globs: &[String],
    exclude_classes: &[DeviceClass],
    exclusion: &DataFolderExclusion,
    metadata_only: bool,
    include_system: bool,
    include_application: bool,
    control: &CatalogControl,
    counters: &mut Counters,
) -> Result<(), EngineError> {
    let meta = fs.metadata(root)?;
    if meta.kind == FileKind::File || meta.kind == FileKind::Symlink || meta.kind == FileKind::Other
    {
        let parent = root.parent().unwrap_or(root);
        let parent_meta = fs.metadata(parent)?;
        let dir_id = upsert_dir(
            catalog,
            device_id,
            None,
            parent,
            &parent_meta,
            origin_for(parent),
        )?;
        record_entry(
            catalog,
            fs,
            scan_id,
            dir_id,
            root,
            &meta,
            metadata_only,
            counters,
        )?;
        catalog.write(CatalogWrite::MarkUnseenInDirectory {
            directory_id: dir_id,
            scan_id,
        })?;
        catalog.write(CatalogWrite::MarkDirectoryListed {
            directory_id: dir_id,
            scan_id,
        })?;
        catalog.flush()?;
        return Ok(());
    }
    let dir_id = upsert_dir(catalog, device_id, None, root, &meta, origin_for(root))?;
    list_directory(
        catalog,
        fs,
        scan_id,
        root,
        dir_id,
        device,
        device_id,
        exclude_globs,
        exclude_classes,
        exclusion,
        metadata_only,
        include_system,
        include_application,
        control,
        counters,
    )
}

#[allow(clippy::too_many_arguments)]
fn list_directory(
    catalog: &dataman_store::CatalogDb,
    fs: &dyn FileSystem,
    scan_id: i64,
    path: &Path,
    directory_id: i64,
    device: &DeviceInfo,
    device_id: i64,
    exclude_globs: &[String],
    exclude_classes: &[DeviceClass],
    exclusion: &DataFolderExclusion,
    metadata_only: bool,
    include_system: bool,
    include_application: bool,
    control: &CatalogControl,
    counters: &mut Counters,
) -> Result<(), EngineError> {
    if !control.wait_if_paused() {
        return Err(EngineError::Interrupted);
    }
    if catalog.reader()?.directory_listed_scan(directory_id)? == Some(scan_id) {
        return Ok(());
    }
    if exclusion.excludes(fs, path).unwrap_or(false) {
        catalog.write(CatalogWrite::MarkDirectoryListed {
            directory_id,
            scan_id,
        })?;
        return Ok(());
    }

    let children = match fs.read_dir(path) {
        Ok(children) => children,
        Err(error) => {
            record_issue(catalog, scan_id, path, &error)?;
            counters.files_failed += 1;
            catalog.write(CatalogWrite::MarkDirectoryListed {
                directory_id,
                scan_id,
            })?;
            catalog.flush()?;
            return Ok(());
        }
    };

    for child in children {
        if !control.wait_if_paused() {
            return Err(EngineError::Interrupted);
        }
        if should_skip(
            fs,
            &child.path,
            exclude_globs,
            exclude_classes,
            exclusion,
            include_system,
            include_application,
        )? {
            counters.files_skipped += 1;
            continue;
        }
        match child.meta.kind {
            FileKind::Directory => {
                let child_id = upsert_dir(
                    catalog,
                    device_id,
                    Some(directory_id),
                    &child.path,
                    &child.meta,
                    origin_for(&child.path),
                )?;
                // Child directory rows use one name, not the full path.
                let _ = device;
                list_directory(
                    catalog,
                    fs,
                    scan_id,
                    &child.path,
                    child_id,
                    device,
                    device_id,
                    exclude_globs,
                    exclude_classes,
                    exclusion,
                    metadata_only,
                    include_system,
                    include_application,
                    control,
                    counters,
                )?;
                control.record(
                    CatalogStage::Listing,
                    u64::try_from(counters.files_seen).unwrap_or(0),
                    u64::try_from(counters.bytes_seen).unwrap_or(0),
                    u64::try_from(counters.files_failed).unwrap_or(0),
                    Some(&child.path),
                    None,
                    None,
                );
            }
            FileKind::File | FileKind::Symlink | FileKind::Other => {
                record_entry(
                    catalog,
                    fs,
                    scan_id,
                    directory_id,
                    &child.path,
                    &child.meta,
                    metadata_only,
                    counters,
                )?;
                control.record(
                    CatalogStage::Listing,
                    u64::try_from(counters.files_seen).unwrap_or(0),
                    u64::try_from(counters.bytes_seen).unwrap_or(0),
                    u64::try_from(counters.files_failed).unwrap_or(0),
                    Some(&child.path),
                    None,
                    None,
                );
            }
        }
    }

    catalog.write(CatalogWrite::MarkUnseenInDirectory {
        directory_id,
        scan_id,
    })?;
    catalog.write(CatalogWrite::MarkDirectoryListed {
        directory_id,
        scan_id,
    })?;
    catalog.flush()?;
    Ok(())
}

fn upsert_dir(
    catalog: &dataman_store::CatalogDb,
    device_id: i64,
    parent_id: Option<i64>,
    path: &Path,
    meta: &FileMeta,
    origin: Origin,
) -> Result<i64, EngineError> {
    let name = if parent_id.is_none() {
        StoredPath::from_path(path)?
    } else {
        StoredPath::from_path(
            path.file_name()
                .map(PathBuf::from)
                .unwrap_or_else(|| path.to_path_buf()),
        )?
    };
    catalog
        .write(CatalogWrite::UpsertDirectory(DirectoryRow {
            device_id: Some(device_id),
            parent_id,
            name,
            file_id: meta.file_id.as_ref().map(|id| id.as_bytes().to_vec()),
            mtime_ns: meta.mtime_ns.and_then(i128_to_i64),
            origin,
        }))
        .map_err(EngineError::from)
}

#[allow(clippy::too_many_arguments)]
fn record_entry(
    catalog: &dataman_store::CatalogDb,
    fs: &dyn FileSystem,
    scan_id: i64,
    directory_id: i64,
    path: &Path,
    meta: &FileMeta,
    metadata_only: bool,
    counters: &mut Counters,
) -> Result<(), EngineError> {
    let name = StoredPath::from_path(
        path.file_name()
            .map(PathBuf::from)
            .unwrap_or_else(|| path.to_path_buf()),
    )?;
    let existing = catalog.reader()?.entry_by_name(directory_id, &name)?;
    let unchanged = existing.as_ref().is_some_and(|entry| {
        entry.file_id.as_deref()
            == meta
                .file_id
                .as_ref()
                .map(dataman_platform::FileId::as_bytes)
            && entry.size == i64::try_from(meta.size).unwrap_or(i64::MAX)
            && entry.mtime_ns == meta.mtime_ns.and_then(i128_to_i64)
            && entry.ctime_ns == meta.ctime_ns.and_then(i128_to_i64)
            && entry.analysis_state == AnalysisState::Done.code()
    });

    let kind = match meta.kind {
        FileKind::File => EntryKind::File,
        FileKind::Symlink => EntryKind::Symlink,
        FileKind::Directory | FileKind::Other => EntryKind::Other,
    };
    let mut flags = 0;
    if meta.hidden {
        flags |= FLAG_HIDDEN;
    }
    if meta.cloud_placeholder {
        flags |= FLAG_ONLINE_ONLY;
    }
    if meta.mode.is_some_and(|mode| mode & 0o222 == 0) {
        flags |= FLAG_READ_ONLY;
    }
    let extra_json = if meta.kind == FileKind::Symlink {
        fs.read_link(path).ok().map(|target| {
            serde_json::json!({ "symlink_target": target.display().to_string() }).to_string()
        })
    } else {
        None
    };
    let name_text = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let sensitivity = sensitivity_from_name(&name_text);
    let analysis_state = if unchanged {
        AnalysisState::Done
    } else if metadata_only || meta.kind != FileKind::File || meta.cloud_placeholder {
        AnalysisState::Skipped
    } else {
        AnalysisState::Pending
    };
    if meta.cloud_placeholder || meta.kind == FileKind::Symlink {
        counters.files_skipped += 1;
    }
    catalog.write(CatalogWrite::UpsertEntry(EntryRow {
        directory_id,
        name,
        kind,
        size: i64::try_from(meta.size).unwrap_or(0),
        allocated: meta.allocated.and_then(|value| i64::try_from(value).ok()),
        mtime_ns: meta.mtime_ns.and_then(i128_to_i64),
        ctime_ns: meta.ctime_ns.and_then(i128_to_i64),
        file_id: meta.file_id.as_ref().map(|id| id.as_bytes().to_vec()),
        link_count: meta.link_count.and_then(|value| i64::try_from(value).ok()),
        mode: meta.mode.map(i64::from),
        flags,
        content_id: if unchanged {
            existing.as_ref().and_then(|entry| entry.content_id)
        } else {
            None
        },
        mime_id: None,
        class: class_for(&name_text, None, meta.mode),
        origin: origin_for(path),
        sensitivity,
        analysis_state,
        presence: Presence::Present,
        seen_scan_id: scan_id,
        extra_json,
    }))?;
    counters.files_seen += 1;
    counters.bytes_seen += i64::try_from(meta.size).unwrap_or(0);
    Ok(())
}

fn should_skip(
    fs: &dyn FileSystem,
    path: &Path,
    exclude_globs: &[String],
    exclude_classes: &[DeviceClass],
    exclusion: &DataFolderExclusion,
    include_system: bool,
    include_application: bool,
) -> Result<bool, EngineError> {
    if exclusion.excludes(fs, path).unwrap_or(false) {
        return Ok(true);
    }
    if path.file_name().is_some_and(|name| {
        name == ".dataman"
            || name == "catalog.lock"
            || name.to_string_lossy().starts_with(".dataman-stage-")
    }) {
        return Ok(true);
    }
    let display = path.to_string_lossy();
    if exclude_globs
        .iter()
        .any(|pattern| glob_match(pattern, &display))
    {
        return Ok(true);
    }
    if let Ok(device) = fs.device_for_path(path)
        && exclude_classes.contains(&device.class)
    {
        return Ok(true);
    }
    match origin_for(path) {
        Origin::System if !include_system => return Ok(true),
        Origin::Application if !include_application => return Ok(true),
        _ => {}
    }
    Ok(false)
}

fn skip_pending(
    catalog: &dataman_store::CatalogDb,
    scan_id: i64,
    counters: &mut Counters,
) -> Result<(), EngineError> {
    let pending = catalog.reader()?.pending_entries(scan_id)?;
    for entry in pending {
        catalog.write(CatalogWrite::ApplyEntryAnalysis(EntryAnalysis {
            entry_id: entry.id,
            content_id: None,
            mime_id: None,
            analysis_state: AnalysisState::Skipped,
            sensitivity: Sensitivity::None,
            class: FileClass::Unknown,
        }))?;
        counters.files_skipped += 1;
    }
    catalog.flush()?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn analyze_pending(
    catalog: &dataman_store::CatalogDb,
    fs: Arc<dyn FileSystem>,
    scan_id: i64,
    control: &CatalogControl,
    config: &dataman_model::Config,
    counters: &mut Counters,
    store: &Store,
    operation_id: Option<i64>,
    last_journal: &mut Instant,
) -> Result<(), EngineError> {
    let pending = catalog.reader()?.pending_entries(scan_id)?;
    if pending.is_empty() {
        return Ok(());
    }

    let pool = Arc::new(WorkerPool::new(WorkerConfig::from_catalog(
        config.catalog.memory_limit_bytes,
        config.catalog.stuck_read_seconds,
    )));
    control.set_pool(Arc::clone(&pool));
    let mut devices_added = HashSet::new();
    let mut by_identity: HashMap<Vec<u8>, Vec<dataman_store::PendingEntry>> = HashMap::new();
    let mut singles = Vec::new();
    for entry in pending {
        if let Some(file_id) = entry.file_id.clone() {
            by_identity.entry(file_id).or_default().push(entry);
        } else {
            singles.push(entry);
        }
    }

    let mut jobs: HashMap<PathBuf, Vec<i64>> = HashMap::new();
    for group in by_identity
        .into_values()
        .chain(singles.into_iter().map(|entry| vec![entry]))
    {
        let first = &group[0];
        let path = first.path.to_path_buf()?;
        if !devices_added.contains(&first.device_key)
            && let Ok(info) = fs.device_for_path(&path)
        {
            pool.add_device(info, Arc::clone(&fs));
            devices_added.insert(first.device_key.clone());
        }
        jobs.insert(path.clone(), group.iter().map(|entry| entry.id).collect());
        loop {
            if !control.wait_if_paused() {
                pool.cancel();
                return Err(EngineError::Interrupted);
            }
            match pool.try_submit(&first.device_key, path.clone()) {
                Ok(()) => break,
                Err(dataman_worker::SubmitError::Busy) => {
                    drain_jobs(catalog, pool.as_ref(), scan_id, &mut jobs, counters)?;
                    publish_analysis(control, pool.as_ref(), counters);
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => {
                    for id in jobs.remove(&path).unwrap_or_default() {
                        fail_entry(catalog, id)?;
                        counters.files_failed += 1;
                    }
                    break;
                }
            }
        }
        drain_jobs(catalog, pool.as_ref(), scan_id, &mut jobs, counters)?;
        publish_analysis(control, pool.as_ref(), counters);
        maybe_update_journal(store, operation_id, counters, last_journal);
    }

    while !jobs.is_empty() {
        if !control.wait_if_paused() {
            pool.cancel();
            return Err(EngineError::Interrupted);
        }
        drain_jobs(catalog, pool.as_ref(), scan_id, &mut jobs, counters)?;
        publish_analysis(control, pool.as_ref(), counters);
        if !jobs.is_empty() {
            std::thread::sleep(Duration::from_millis(10));
        }
        maybe_update_journal(store, operation_id, counters, last_journal);
    }
    catalog.flush()?;
    pool.shutdown();
    control.clear_pool();
    Ok(())
}

fn publish_analysis(control: &CatalogControl, pool: &WorkerPool, counters: &Counters) {
    let progress = pool.progress();
    let current = progress.current.first();
    control.record(
        CatalogStage::Analyzing,
        progress.files_done,
        progress.bytes_read,
        u64::try_from(counters.files_failed).unwrap_or(0),
        current,
        u64::try_from(counters.files_seen).ok(),
        u64::try_from(counters.bytes_seen).ok(),
    );
    for result_error in progress
        .devices
        .iter()
        .filter(|device| device.unavailable)
        .map(|device| format!("{} unavailable", device.label))
    {
        control.push_error(result_error);
    }
}

fn drain_jobs(
    catalog: &dataman_store::CatalogDb,
    pool: &WorkerPool,
    scan_id: i64,
    jobs: &mut HashMap<PathBuf, Vec<i64>>,
    counters: &mut Counters,
) -> Result<(), EngineError> {
    for result in pool.drain_results() {
        let Some(entry_ids) = jobs.remove(&result.path) else {
            continue;
        };
        if result.timed_out {
            for id in entry_ids {
                fail_entry(catalog, id)?;
            }
            counters.files_failed += 1;
            let _ = catalog.queue(CatalogWrite::InsertIssue(IssueRow {
                scan_id,
                path: StoredPath::from_path(&result.path)?,
                code: IssueCode::TimedOut,
                message: "timed out".to_string(),
            }));
            continue;
        }
        let Some(analysis) = result.analysis else {
            for id in entry_ids {
                fail_entry(catalog, id)?;
            }
            counters.files_failed += 1;
            continue;
        };
        let mime_id = match &analysis.mime {
            Some(name) => Some(catalog.write(CatalogWrite::UpsertMime(name.clone()))?),
            None => None,
        };
        let content_id = catalog.write(CatalogWrite::InsertContent(ContentInsert {
            sha256: analysis.sha256,
            size: i64::try_from(analysis.size).unwrap_or(0),
            header: analysis.header.clone(),
            entropy_milli: analysis.entropy_milli,
            sample_permille: analysis.sample_permille,
            mime: analysis.mime.clone(),
            raw_hash: analysis.raw_hash.clone(),
            raw_hash_status: analysis.raw_hash_status,
            type_hash_status: analysis.type_hash_status,
            analysis_version: analysis.analysis_version,
        }))?;
        let name = result
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let sensitivity = sensitivity_from_header(&analysis.header, sensitivity_from_name(&name));
        let class = class_for(&name, analysis.mime.as_deref(), None);
        for id in entry_ids {
            catalog.write(CatalogWrite::ApplyEntryAnalysis(EntryAnalysis {
                entry_id: id,
                content_id: Some(content_id),
                mime_id,
                analysis_state: AnalysisState::Done,
                sensitivity,
                class,
            }))?;
        }
        store_type_hash(catalog, content_id, &analysis)?;
        counters.bytes_hashed += i64::try_from(analysis.size).unwrap_or(0);
    }
    Ok(())
}

fn store_type_hash(
    catalog: &dataman_store::CatalogDb,
    content_id: i64,
    analysis: &dataman_analyze::Analysis,
) -> Result<(), EngineError> {
    if analysis.type_hash_status != TypeHashStatus::Pending {
        return Ok(());
    }
    let Some(bytes) = analysis.bytes.as_deref() else {
        return Ok(());
    };
    let typed = hash_typed(
        bytes,
        analysis.mime.as_deref(),
        analysis.kind,
        &MemoryBudget::default(),
    );
    catalog.write(CatalogWrite::UpdateTypeHash(TypeHashUpdate {
        content_id,
        status: typed.status,
        media_json: typed.media_json.clone(),
    }))?;
    if typed.status == TypeHashStatus::Done && !typed.hash.is_empty() {
        catalog.write(CatalogWrite::UpsertSimilarity(SimilarityInsert {
            content_id,
            algorithm: typed.algorithm,
            algo_version: typed.algo_version,
            quality: typed.quality,
            hash: typed.hash,
        }))?;
    }
    Ok(())
}

fn fail_entry(catalog: &dataman_store::CatalogDb, entry_id: i64) -> Result<(), EngineError> {
    catalog.write(CatalogWrite::ApplyEntryAnalysis(EntryAnalysis {
        entry_id,
        content_id: None,
        mime_id: None,
        analysis_state: AnalysisState::Failed,
        sensitivity: Sensitivity::None,
        class: FileClass::Unknown,
    }))?;
    Ok(())
}

fn record_issue(
    catalog: &dataman_store::CatalogDb,
    scan_id: i64,
    path: &Path,
    error: &dataman_platform::PlatformError,
) -> Result<(), EngineError> {
    let code = match error.io_kind() {
        Some(std::io::ErrorKind::PermissionDenied) => IssueCode::NotPermitted,
        Some(std::io::ErrorKind::NotFound) => IssueCode::Vanished,
        _ => IssueCode::NotPermitted,
    };
    catalog.queue(CatalogWrite::InsertIssue(IssueRow {
        scan_id,
        path: StoredPath::from_path(path)?,
        code,
        message: error.to_string(),
    }))?;
    Ok(())
}

fn interrupt_scan(
    catalog: &dataman_store::CatalogDb,
    scan_id: i64,
    counters: &Counters,
) -> Result<(), EngineError> {
    catalog.write(CatalogWrite::UpdateScan(ScanUpdate {
        id: scan_id,
        state: ScanState::Interrupted,
        files_seen: counters.files_seen,
        bytes_seen: counters.bytes_seen,
        bytes_hashed: counters.bytes_hashed,
        finished: true,
    }))?;
    catalog.flush()?;
    Ok(())
}

fn maybe_update_journal(
    store: &Store,
    operation_id: Option<i64>,
    counters: &Counters,
    last: &mut Instant,
) {
    let Some(id) = operation_id else {
        return;
    };
    if last.elapsed() < Duration::from_millis(dataman_store::OPERATION_UPDATE_INTERVAL_MS as u64) {
        return;
    }
    let _ = store.journal().update_operation(
        id,
        OperationProgress {
            files_seen: counters.files_seen,
            files_skipped: counters.files_skipped,
            files_failed: counters.files_failed,
            bytes_read: counters.bytes_hashed,
            ..OperationProgress::default()
        },
    );
    *last = Instant::now();
}

fn device_row(device: &DeviceInfo) -> Result<DeviceRow, EngineError> {
    Ok(DeviceRow {
        stable_key: device.stable_key.clone(),
        label: device.label.clone(),
        class: device.class,
        fs_type: device.fs_type.clone(),
        mount_path: StoredPath::from_path(&device.mount_path)?,
        capabilities: device.capabilities,
        total_bytes: device
            .total_bytes
            .and_then(|value| i64::try_from(value).ok()),
        free_bytes: device
            .free_bytes
            .and_then(|value| i64::try_from(value).ok()),
    })
}

fn i128_to_i64(value: i128) -> Option<i64> {
    i64::try_from(value).ok()
}
