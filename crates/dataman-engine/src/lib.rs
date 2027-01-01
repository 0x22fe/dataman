//! Engine for catalog, devices, stats, find, history, plans, undo, exact dedupe, near-duplicates, patches and organize.
//!
//! Front ends call this crate. They do not open databases or touch user files.
//! Cataloging lists names and metadata first, then reads each file once.
//! Nothing is written outside the data folder.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod catalog;
mod classify;
mod commit;
mod control;
mod dedupe;
mod devices;
mod error;
mod find;
mod glob;
mod history;
mod home;
mod lock;
mod near;
mod organize;
mod organize_match;
mod organize_units;
mod patch;
mod plan;
mod session;
mod size;
mod stats;
mod undo;

pub use catalog::{
    CatalogReport, CatalogRequest, FLAG_ONLINE_ONLY, run_catalog, run_catalog_with_control,
};
pub use commit::{CommitControl, CommitReport, CommitRequest, CrashWhen, commit_plan, resume_plan};
pub use control::{CatalogControl, CatalogProgress, CatalogStage, StuckPromptView};
pub use dedupe::{
    DedupeName, DedupePlanReport, DedupeRemoval, DedupeRequest, DedupeSet, create_dedupe_plan,
    default_removal,
};
pub use devices::{DeviceReport, list_devices};
pub use error::EngineError;
pub use find::{FindMatch, FindReport, FindRequest, parse_larger, run_find};
pub use history::{
    HistoryFileChange, HistoryLine, HistoryListReport, HistoryListRequest, HistoryShowReport,
    HistoryShowRequest, list_history, parse_since, reject_prune, show_history,
};
pub use home::{HomeSummary, home_summary};
pub use organize::{
    OrganizeMove, OrganizePlanReport, OrganizeRequest, SchemeListReport, create_organize_plan,
    list_schemes, new_scheme, validate_scheme,
};
pub use organize_match::{builtin_scheme, load_scheme};
pub use patch::{
    CLONE_WARNING, PatchCreateRequest, PatchListReport, PatchPlanReport, PatchRestoreRequest,
    PatchVerifyReport, create_patch_plan, create_restore_plan, list_patches, verify_patches,
};
pub use plan::{
    COMMIT_BATCH, CreatePlanRequest, PlanApproveReport, PlanChangeDraft, PlanEditRequest,
    PlanGroupDraft, PlanListReport, PlanListRequest, PlanShowReport, PlanShowRequest,
    RelocateCopiedPlanRequest, abandon_plan, approve_plan, create_plan, edit_plan, list_plans,
    pause_plan, relocate_copied_plan, show_plan,
};
pub use session::{
    COMMAND_QUEUE_LIMIT, EngineSession, SessionCommand, SessionSendError, SessionSnapshot,
};
pub use size::parse_size;
pub use stats::{
    StatsBreakdowns, StatsBucket, StatsBy, StatsCoverage, StatsError, StatsPathSize, StatsReport,
    StatsRequest, run_stats,
};
pub use undo::{
    ClashChoice, UndoItem, UndoPlanReport, UndoReadiness, UndoRequest, create_undo_plan,
    preview_undo,
};

pub use dataman_analyze::CancelToken;
pub use dataman_model;
pub use dataman_platform;
pub use dataman_store;
