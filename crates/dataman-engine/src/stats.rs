//! `dataman stats`: counts, sizes, space used, breakdowns and coverage.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use dataman_model::{
    AnalysisState, DeviceClass, EntryKind, FileClass, OperationCommand, OperationSource,
    OperationStatus, Origin,
};
use dataman_store::{CatalogFile, CatalogFolder, Store};
use serde::Serialize;

use crate::devices::{finish_read_only_full, start_read_only};
use crate::error::EngineError;

/// Breakdown key for `--by`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatsBy {
    /// MIME type.
    Mime,
    /// File class.
    Class,
    /// Origin.
    Origin,
    /// Device.
    Device,
}

/// Inputs for one stats run.
#[derive(Debug, Clone)]
pub struct StatsRequest {
    /// Paths to include. Empty means the whole catalog.
    pub paths: Vec<PathBuf>,
    /// Breakdown to emphasise. JSON still includes every breakdown.
    pub by: Option<StatsBy>,
    /// How many largest files and folders to keep.
    pub top: usize,
    /// Front end that started the run.
    pub source: OperationSource,
    /// Application version stored with the operation.
    pub app_version: String,
}

/// Totals from one stats run.
#[derive(Debug, Clone, Serialize)]
pub struct StatsReport {
    /// Regular files counted.
    pub files: i64,
    /// Logical size of those files, counting every name.
    pub bytes: i64,
    /// Bytes really used on disk, counting each file identity once.
    pub allocated: i64,
    /// Breakdowns by MIME, class, origin and device.
    pub breakdowns: StatsBreakdowns,
    /// Largest files.
    pub largest_files: Vec<StatsPathSize>,
    /// Largest folders.
    pub largest_folders: Vec<StatsPathSize>,
    /// Exact-duplicate savings already present in the catalog.
    pub duplicate_savings_bytes: i64,
    /// Near-duplicate savings already present in the catalog.
    pub near_duplicate_savings_bytes: i64,
    /// Estimated compression savings. Always an estimate.
    pub compression_savings_bytes: i64,
    /// True because compression savings are estimated.
    pub compression_is_estimate: bool,
    /// Coverage of analysis.
    pub coverage: StatsCoverage,
    /// Catalog errors from the latest scan.
    pub errors: Vec<StatsError>,
    /// Breakdown requested by `--by`, if any.
    pub by: Option<String>,
    /// Journal operation number, if recorded.
    pub operation_id: Option<i64>,
}

/// All breakdowns.
#[derive(Debug, Clone, Serialize)]
pub struct StatsBreakdowns {
    /// By MIME type.
    pub mime: Vec<StatsBucket>,
    /// By file class.
    pub class: Vec<StatsBucket>,
    /// By origin.
    pub origin: Vec<StatsBucket>,
    /// By device.
    pub device: Vec<StatsBucket>,
}

/// One breakdown row.
#[derive(Debug, Clone, Serialize)]
pub struct StatsBucket {
    /// Bucket name.
    pub name: String,
    /// Files in the bucket.
    pub files: i64,
    /// Logical bytes.
    pub bytes: i64,
    /// Bytes really used, counting identities once inside the bucket.
    pub allocated: i64,
}

/// One path and its size.
#[derive(Debug, Clone, Serialize)]
pub struct StatsPathSize {
    /// Display path.
    pub path: String,
    /// Size in bytes.
    pub bytes: i64,
}

/// Analysis coverage.
#[derive(Debug, Clone, Serialize)]
pub struct StatsCoverage {
    /// Latest scan id, if any.
    pub scan_id: Option<i64>,
    /// Latest scan state name.
    pub scan_state: Option<String>,
    /// Files whose analysis finished.
    pub analyzed: i64,
    /// Files still waiting.
    pub pending: i64,
    /// Files skipped.
    pub skipped: i64,
    /// Files that failed.
    pub failed: i64,
    /// Catalog issues.
    pub issues: i64,
}

/// One catalog error.
#[derive(Debug, Clone, Serialize)]
pub struct StatsError {
    /// Display path.
    pub path: String,
    /// Issue code name.
    pub code: String,
    /// Message.
    pub message: String,
}

/// Compute stats from the catalog and record the operation.
///
/// # Errors
///
/// Returns [`EngineError`] when the catalog cannot be read.
pub fn run_stats(store: &Store, request: StatsRequest) -> Result<StatsReport, EngineError> {
    let settings = serde_json::json!({
        "paths": request.paths.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
        "by": request.by.map(stats_by_name),
        "top": request.top,
    })
    .to_string();
    let operation_id = start_read_only(
        store,
        OperationCommand::Stats,
        request.source,
        &settings,
        &request.app_version,
    );
    let result = compute_stats(store, &request, operation_id);
    match result {
        Ok(report) => {
            finish_read_only_full(
                store,
                operation_id,
                OperationStatus::Finished,
                dataman_store::OperationProgress {
                    files_seen: report.files,
                    files_failed: report.coverage.failed,
                    ..dataman_store::OperationProgress::default()
                },
                serde_json::to_string(&report).unwrap_or_else(|_| "{}".to_string()),
                None,
            );
            Ok(report)
        }
        Err(error) => {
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
    }
}

fn compute_stats(
    store: &Store,
    request: &StatsRequest,
    operation_id: Option<i64>,
) -> Result<StatsReport, EngineError> {
    let catalog = store.catalog().map_err(|_| EngineError::CatalogDamaged)?;
    let reader = catalog.reader()?;
    let roots = resolve_filter_roots(&request.paths)?;
    let files: Vec<CatalogFile> = reader
        .present_files()?
        .into_iter()
        .filter(|file| file.kind == EntryKind::File.code())
        .filter(|file| path_in_roots(&file.path.to_display_string(), &roots))
        .collect();
    let folders = reader.folders()?;
    let issues = reader.latest_issues()?;
    let pairs = reader.similar_pairs()?;
    let scan_id = reader.latest_scan_id()?;
    let scan = match scan_id {
        Some(id) => reader.scan(id)?,
        None => None,
    };

    let mut bytes = 0_i64;
    let mut identities: HashMap<IdentityKey, i64> = HashMap::new();
    let mut mime = BucketMap::default();
    let mut class = BucketMap::default();
    let mut origin = BucketMap::default();
    let mut device = BucketMap::default();
    let mut coverage = StatsCoverage {
        scan_id,
        scan_state: scan
            .as_ref()
            .map(|row| format!("{:?}", row.state).to_ascii_lowercase()),
        analyzed: 0,
        pending: 0,
        skipped: 0,
        failed: 0,
        issues: 0,
    };
    let mut largest: Vec<StatsPathSize> = Vec::new();
    let mut content_files: HashMap<i64, Vec<&CatalogFile>> = HashMap::new();
    let mut compression = 0_i64;
    let mut compressed_contents: HashSet<i64> = HashSet::new();

    for file in &files {
        bytes = bytes.saturating_add(file.size);
        let allocated = file.allocated.unwrap_or(file.size).max(0);
        let key = identity_key(file);
        identities.entry(key.clone()).or_insert(allocated);
        mime.add(
            file.mime.clone().unwrap_or_else(|| "unknown".to_string()),
            file,
            allocated,
            &key,
        );
        class.add(class_name(file.class), file, allocated, &key);
        origin.add(origin_name(file.origin), file, allocated, &key);
        device.add(device_name(file), file, allocated, &key);
        match AnalysisState::from_code(file.analysis_state) {
            Some(AnalysisState::Done) => coverage.analyzed += 1,
            Some(AnalysisState::Pending) => coverage.pending += 1,
            Some(AnalysisState::Skipped) => coverage.skipped += 1,
            Some(AnalysisState::Failed) => coverage.failed += 1,
            None => coverage.failed += 1,
        }
        largest.push(StatsPathSize {
            path: file.path.to_display_string(),
            bytes: file.size,
        });
        if let Some(content_id) = file.content_id {
            content_files.entry(content_id).or_default().push(file);
            if compressed_contents.insert(content_id) {
                compression = compression.saturating_add(estimate_compression(file));
            }
        } else {
            compression = compression.saturating_add(estimate_compression(file));
        }
    }

    largest.sort_by(|left, right| {
        right
            .bytes
            .cmp(&left.bytes)
            .then(left.path.cmp(&right.path))
    });
    largest.truncate(request.top.max(1));

    let allocated = identities.values().copied().sum();
    let folder_sizes = folder_totals(&files, &folders, &roots);
    let mut largest_folders: Vec<StatsPathSize> = folder_sizes
        .into_iter()
        .map(|(path, bytes)| StatsPathSize { path, bytes })
        .collect();
    largest_folders.sort_by(|left, right| {
        right
            .bytes
            .cmp(&left.bytes)
            .then(left.path.cmp(&right.path))
    });
    largest_folders.truncate(request.top.max(1));

    let duplicate_savings_bytes = duplicate_savings(&content_files);
    let near_duplicate_savings_bytes = near_duplicate_savings(&pairs, &content_files);

    let errors: Vec<StatsError> = issues
        .into_iter()
        .filter(|issue| path_in_roots(&issue.path.to_display_string(), &roots))
        .map(|issue| StatsError {
            path: issue.path.to_display_string(),
            code: issue_name(issue.code),
            message: issue.message,
        })
        .collect();
    coverage.issues = i64::try_from(errors.len()).unwrap_or(0);

    Ok(StatsReport {
        files: i64::try_from(files.len()).unwrap_or(0),
        bytes,
        allocated,
        breakdowns: StatsBreakdowns {
            mime: mime.finish(),
            class: class.finish(),
            origin: origin.finish(),
            device: device.finish(),
        },
        largest_files: largest,
        largest_folders,
        duplicate_savings_bytes,
        near_duplicate_savings_bytes,
        compression_savings_bytes: compression,
        compression_is_estimate: true,
        coverage,
        errors,
        by: request.by.map(stats_by_name).map(str::to_string),
        operation_id,
    })
}

#[derive(Default)]
struct BucketMap {
    rows: BTreeMap<String, BucketAcc>,
}

#[derive(Default)]
struct BucketAcc {
    files: i64,
    bytes: i64,
    identities: HashMap<IdentityKey, i64>,
}

impl BucketMap {
    fn add(&mut self, name: String, file: &CatalogFile, allocated: i64, key: &IdentityKey) {
        let row = self.rows.entry(name).or_default();
        row.files += 1;
        row.bytes = row.bytes.saturating_add(file.size);
        row.identities.entry(key.clone()).or_insert(allocated);
    }

    fn finish(self) -> Vec<StatsBucket> {
        let mut rows: Vec<StatsBucket> = self
            .rows
            .into_iter()
            .map(|(name, acc)| StatsBucket {
                name,
                files: acc.files,
                bytes: acc.bytes,
                allocated: acc.identities.values().copied().sum(),
            })
            .collect();
        rows.sort_by(|left, right| {
            right
                .bytes
                .cmp(&left.bytes)
                .then(left.name.cmp(&right.name))
        });
        rows
    }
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

fn estimate_compression(file: &CatalogFile) -> i64 {
    if file.size <= 0 {
        return 0;
    }
    if let Some(permille) = file.sample_permille {
        let kept = file.size.saturating_mul(permille.clamp(0, 1000)) / 1000;
        return file.size.saturating_sub(kept).max(0);
    }
    if let Some(entropy) = file.entropy_milli {
        let kept = file.size.saturating_mul(entropy.clamp(0, 8000)) / 8000;
        return file.size.saturating_sub(kept).max(0);
    }
    0
}

fn duplicate_savings(content_files: &HashMap<i64, Vec<&CatalogFile>>) -> i64 {
    let mut savings = 0_i64;
    for group in content_files.values() {
        let mut identities = HashSet::new();
        let mut size = 0_i64;
        for file in group {
            if identities.insert(identity_key(file)) {
                size = file.size;
            }
        }
        if identities.len() > 1 {
            savings = savings.saturating_add(
                size.saturating_mul(i64::try_from(identities.len() - 1).unwrap_or(0)),
            );
        }
    }
    savings
}

fn near_duplicate_savings(
    pairs: &[dataman_store::SimilarPairRow],
    content_files: &HashMap<i64, Vec<&CatalogFile>>,
) -> i64 {
    let mut savings = 0_i64;
    let mut seen = HashSet::new();
    for pair in pairs {
        if !content_files.contains_key(&pair.content_a)
            || !content_files.contains_key(&pair.content_b)
        {
            continue;
        }
        let extra = pair.size_a.min(pair.size_b);
        if seen.insert((pair.content_a, pair.content_b)) {
            savings = savings.saturating_add(extra);
        }
    }
    savings
}

fn folder_totals(
    files: &[CatalogFile],
    folders: &[CatalogFolder],
    roots: &[String],
) -> HashMap<String, i64> {
    let mut totals = HashMap::new();
    for folder in folders {
        let path = folder.path.to_display_string();
        if path_in_roots(&path, roots) || roots.is_empty() {
            totals.insert(path, 0_i64);
        }
    }
    for file in files {
        let display = file.path.to_display_string();
        for folder in folders {
            let folder_path = folder.path.to_display_string();
            if !totals.contains_key(&folder_path) {
                continue;
            }
            if path_is_inside(&display, &folder_path)
                && let Some(total) = totals.get_mut(&folder_path)
            {
                *total = total.saturating_add(file.size);
            }
        }
    }
    totals.retain(|_, bytes| *bytes > 0);
    totals
}

fn resolve_filter_roots(paths: &[PathBuf]) -> Result<Vec<String>, EngineError> {
    let mut roots = Vec::new();
    for path in paths {
        let absolute = if path.is_absolute() {
            path.clone()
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
        .any(|root| path_is_inside(path, root) || path == root)
}

fn path_is_inside(path: &str, root: &str) -> bool {
    if path == root {
        return true;
    }
    let trimmed = root.trim_end_matches(['/', '\\']);
    path.starts_with(&format!("{trimmed}/")) || path.starts_with(&format!("{trimmed}\\"))
}

fn class_name(code: i64) -> String {
    match FileClass::from_code(code) {
        Some(FileClass::Asset) => "asset".to_string(),
        Some(FileClass::Executable) => "executable".to_string(),
        Some(FileClass::Config) => "config".to_string(),
        _ => "unknown".to_string(),
    }
}

fn origin_name(code: i64) -> String {
    match Origin::from_code(code) {
        Some(Origin::User) => "user".to_string(),
        Some(Origin::Application) => "application".to_string(),
        Some(Origin::System) => "system".to_string(),
        _ => "unknown".to_string(),
    }
}

fn device_name(file: &CatalogFile) -> String {
    file.device_label
        .clone()
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| {
            if file.device_key.is_empty() {
                DeviceClass::from_code(file.device_class)
                    .map(|class| format!("{class:?}").to_ascii_lowercase())
                    .unwrap_or_else(|| "unknown".to_string())
            } else {
                file.device_key.clone()
            }
        })
}

fn issue_name(code: i64) -> String {
    match dataman_model::IssueCode::from_code(code) {
        Some(dataman_model::IssueCode::NotPermitted) => "not_permitted".to_string(),
        Some(dataman_model::IssueCode::Vanished) => "vanished".to_string(),
        Some(dataman_model::IssueCode::ChangedWhileReading) => "changed_while_reading".to_string(),
        Some(dataman_model::IssueCode::TimedOut) => "timed_out".to_string(),
        None => format!("code_{code}"),
    }
}

fn stats_by_name(by: StatsBy) -> &'static str {
    match by {
        StatsBy::Mime => "mime",
        StatsBy::Class => "class",
        StatsBy::Origin => "origin",
        StatsBy::Device => "device",
    }
}
