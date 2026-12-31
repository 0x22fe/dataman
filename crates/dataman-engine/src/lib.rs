//! Engine for catalog, devices, stats, find, history and later file-changing commands.
//!
//! Front ends call this crate. They do not open databases or touch user files.
//! Cataloging lists names and metadata first, then reads each file once.
//! Nothing is written outside the data folder.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod catalog;
mod classify;
mod control;
mod devices;
mod error;
mod find;
mod glob;
mod history;
mod home;
mod lock;
mod session;
mod size;
mod stats;

pub use catalog::{CatalogReport, CatalogRequest, run_catalog, run_catalog_with_control};
pub use control::{CatalogControl, CatalogProgress, CatalogStage, StuckPromptView};
pub use devices::{DeviceReport, list_devices};
pub use error::EngineError;
pub use find::{FindMatch, FindReport, FindRequest, parse_larger, run_find};
pub use history::{
    HistoryFileChange, HistoryLine, HistoryListReport, HistoryListRequest, HistoryShowReport,
    HistoryShowRequest, list_history, parse_since, reject_prune, reject_undo, show_history,
};
pub use home::{HomeSummary, home_summary};
pub use session::{
    COMMAND_QUEUE_LIMIT, EngineSession, SessionCommand, SessionSendError, SessionSnapshot,
};
pub use size::parse_size;
pub use stats::{
    StatsBreakdowns, StatsBucket, StatsBy, StatsCoverage, StatsError, StatsPathSize, StatsReport,
    StatsRequest, run_stats,
};

pub use dataman_analyze::CancelToken;
pub use dataman_model;
pub use dataman_platform;
pub use dataman_store;
