//! Data folder, versioned JSON files, and the catalog and journal databases.
//!
//! `catalog.db` can be rebuilt by scanning again. `journal.db` holds every
//! operation and every file change. Each database has one writer thread.
//! Readers use separate connections. A damaged catalog is offered for rebuild.
//! A damaged journal is kept, the last backup is restored, and file changes
//! stop until the restored history is compared with the disk. The platform
//! layer records what is on disk; recovery decisions wait for the plan engine.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod catalog;
mod catalog_index;
mod catalog_query;
mod catalog_similarity;
mod data_dir;
mod error;
mod journal;
mod journal_patch;
mod journal_plan;
mod json_file;
mod keys;
mod process;
mod schema;
mod sqlite;
mod store;
mod test_crash;

pub use catalog::{
    CATALOG_BATCH_INTERVAL, CATALOG_BATCH_ROWS, CatalogDb, CatalogOptions, CatalogReader,
    CatalogWrite, DeviceRow, IssueRow, ScanInsert,
};
pub use catalog_index::{
    CatalogSnapshot, ContentInsert, DirectoryRow, EntryAnalysis, EntryRow, PendingEntry,
    ScanRootRow, ScanRow, ScanUpdate, SnapshotFile, StoredEntry,
};
pub use catalog_query::{CatalogFile, CatalogFolder, CatalogIssue, SimilarPairRow};
pub use catalog_similarity::{
    PendingTypeHash, SimilarPairInsert, SimilarityInsert, SimilarityRow, TypeHashUpdate,
};
pub use data_dir::{DataDir, DataDirError};
pub use error::StoreError;
pub use journal::{
    FileChangeInsert, FileChangeRow, JournalDb, JournalOpen, JournalReader,
    OPERATION_UPDATE_INTERVAL_MS, OperationDetail, OperationFinish, OperationListFilter,
    OperationProgress, OperationRow, OperationStart, PlanInsert, WizardRow,
};
pub use journal_patch::{PatchInsert, PatchRow};
pub use journal_plan::{
    ApprovalInsert, ApprovalRow, FileChangeDone, FileChangeDraft, FileChangeRetarget,
    FileChangeStart, PlanFileChange, PlanGroupInsert, PlanGroupRow, PlanRow, parse_plan_id,
    plan_id_from_bytes, plan_id_hex, plan_kind_name, plan_state_name,
};
pub use json_file::{Loaded, load_json, save_json};
pub use keys::{file_key, path_key, sha256_key};
pub use process::{ProcessIdentity, current_process, process_is_alive};
pub use schema::{PublishedSchema, published_schema, write_published_schemas};
pub use sqlite::{MIN_SQLITE_VERSION, sqlite_version_ok};
pub use store::{CatalogHealth, Store};
pub use test_crash::{
    after_file_change, after_journal_write, before_file_change, before_journal_write,
    crash_steps_seen,
};

pub use dataman_model;
pub use dataman_platform;
