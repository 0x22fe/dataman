//! Home-screen summary: catalog age and unfinished work.

use dataman_model::{OperationCommand, ScanState};
use dataman_store::Store;

use crate::error::EngineError;

/// Snapshot shown on the TUI home screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeSummary {
    /// Age of the latest finished catalog, in hours, if any.
    pub catalog_age_hours: Option<u64>,
    /// True when a catalog scan did not finish.
    pub unfinished_catalog: bool,
    /// Unfinished scan id, if any.
    pub unfinished_scan_id: Option<i64>,
    /// True when catalog wizard answers were saved.
    pub unfinished_wizard: bool,
    /// Saved wizard step, if any.
    pub wizard_step: Option<i64>,
    /// Saved wizard answers JSON, if any.
    pub wizard_answers: Option<String>,
    /// Unfinished plan ids, newest first.
    pub unfinished_plans: Vec<String>,
}

/// Read catalog age and unfinished work. Does not record an operation.
///
/// # Errors
///
/// Returns [`EngineError`] when the catalog or journal cannot be read.
pub fn home_summary(store: &Store) -> Result<HomeSummary, EngineError> {
    let catalog = store.catalog().map_err(|_| EngineError::CatalogDamaged)?;
    let reader = catalog.reader()?;
    let unfinished = reader.unfinished_scan()?;
    let complete = reader.latest_complete_scan()?;
    let now = now_ms();
    let catalog_age_hours = complete.map(|scan| {
        let finished = scan.finished_ms.unwrap_or(scan.started_ms);
        let age_ms = now.saturating_sub(finished).max(0);
        u64::try_from(age_ms / 3_600_000).unwrap_or(0)
    });
    let wizard = store.journal().reader().ok().and_then(|journal| {
        journal
            .wizard(OperationCommand::Catalog.code())
            .ok()
            .flatten()
    });
    let unfinished_plans = store
        .journal()
        .reader()
        .ok()
        .and_then(|journal| journal.unfinished_plans().ok())
        .unwrap_or_default()
        .into_iter()
        .map(|plan| dataman_store::plan_id_hex(&plan.id))
        .collect();
    Ok(HomeSummary {
        catalog_age_hours,
        unfinished_catalog: unfinished
            .as_ref()
            .is_some_and(|scan| scan.state != ScanState::Complete),
        unfinished_scan_id: unfinished.map(|scan| scan.id),
        unfinished_wizard: wizard.is_some(),
        wizard_step: wizard.as_ref().map(|row| row.step),
        wizard_answers: wizard.map(|row| row.answers_json),
        unfinished_plans,
    })
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
