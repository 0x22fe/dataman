//! `dataman find`: search the catalog by name, MIME, size and sensitivity.

use dataman_model::{EntryKind, OperationCommand, OperationSource, OperationStatus, Sensitivity};
use dataman_store::Store;
use serde::Serialize;

use crate::devices::{finish_read_only_full, start_read_only};
use crate::error::EngineError;
use crate::size::parse_size;

/// Inputs for one find run.
#[derive(Debug, Clone)]
pub struct FindRequest {
    /// Optional name or path fragment.
    pub query: Option<String>,
    /// MIME type or `type/*` prefix.
    pub mime: Option<String>,
    /// Keep files strictly larger than this many bytes.
    pub larger_than: Option<u64>,
    /// Keep only files marked sensitive.
    pub sensitive: bool,
    /// Front end that started the run.
    pub source: OperationSource,
    /// Application version stored with the operation.
    pub app_version: String,
}

/// Matches from one find run.
#[derive(Debug, Clone, Serialize)]
pub struct FindReport {
    /// Matching files.
    pub matches: Vec<FindMatch>,
    /// Journal operation number, if recorded.
    pub operation_id: Option<i64>,
}

/// One matching file.
#[derive(Debug, Clone, Serialize)]
pub struct FindMatch {
    /// Display path.
    pub path: String,
    /// Size in bytes.
    pub size: i64,
    /// MIME type, if known.
    pub mime: Option<String>,
    /// Sensitivity name.
    pub sensitivity: String,
}

/// Search the catalog and record the operation.
///
/// # Errors
///
/// Returns [`EngineError`] when the catalog cannot be read.
pub fn run_find(store: &Store, request: FindRequest) -> Result<FindReport, EngineError> {
    let settings = serde_json::json!({
        "query": request.query,
        "mime": request.mime,
        "larger_than": request.larger_than,
        "sensitive": request.sensitive,
    })
    .to_string();
    let operation_id = start_read_only(
        store,
        OperationCommand::Find,
        request.source,
        &settings,
        &request.app_version,
    );
    let result = compute_find(store, &request, operation_id);
    match result {
        Ok(report) => {
            finish_read_only_full(
                store,
                operation_id,
                OperationStatus::Finished,
                dataman_store::OperationProgress {
                    files_seen: i64::try_from(report.matches.len()).unwrap_or(0),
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

/// Parse `--larger SIZE` for find.
///
/// # Errors
///
/// Returns [`EngineError::BadSize`] when `text` is not a size.
pub fn parse_larger(text: &str) -> Result<u64, EngineError> {
    parse_size(text)
}

fn compute_find(
    store: &Store,
    request: &FindRequest,
    operation_id: Option<i64>,
) -> Result<FindReport, EngineError> {
    let catalog = store.catalog().map_err(|_| EngineError::CatalogDamaged)?;
    let reader = catalog.reader()?;
    let query = request
        .query
        .as_ref()
        .map(|value| value.to_lowercase())
        .filter(|value| !value.is_empty());
    let mut matches = Vec::new();
    for file in reader.present_files()? {
        if file.kind != EntryKind::File.code() {
            continue;
        }
        if request.sensitive && file.sensitivity == Sensitivity::None.code() {
            continue;
        }
        if let Some(min) = request.larger_than
            && u64::try_from(file.size).unwrap_or(0) <= min
        {
            continue;
        }
        if let Some(wanted) = &request.mime
            && !mime_matches(file.mime.as_deref(), wanted)
        {
            continue;
        }
        let path = file.path.to_display_string();
        if let Some(query) = &query
            && !path.to_lowercase().contains(query)
        {
            continue;
        }
        matches.push(FindMatch {
            path,
            size: file.size,
            mime: file.mime,
            sensitivity: sensitivity_name(file.sensitivity),
        });
    }
    matches.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(FindReport {
        matches,
        operation_id,
    })
}

fn mime_matches(actual: Option<&str>, wanted: &str) -> bool {
    let Some(actual) = actual else {
        return false;
    };
    if let Some(prefix) = wanted.strip_suffix("/*") {
        actual
            .split_once('/')
            .is_some_and(|(kind, _)| kind.eq_ignore_ascii_case(prefix))
    } else {
        actual.eq_ignore_ascii_case(wanted)
    }
}

fn sensitivity_name(code: i64) -> String {
    match Sensitivity::from_code(code) {
        Some(Sensitivity::PrivateKey) => "private_key".to_string(),
        Some(Sensitivity::Credentials) => "credentials".to_string(),
        Some(Sensitivity::LockedArchive) => "locked_archive".to_string(),
        Some(Sensitivity::MarkedByUser) => "marked_by_user".to_string(),
        _ => "none".to_string(),
    }
}
