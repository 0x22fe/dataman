//! Shared dataman types and exact path handling.
//!
//! This crate performs no I/O. Paths are stored as exact bytes: the OS bytes on
//! Unix, and WTF-8 on Windows. They become text only for display. JSON files
//! keep a Unicode path as a string and any other path as `{ "bytes": "<base64>" }`.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod codes;
mod config;
mod path;
mod profile;
mod providers;
mod scheme;
mod secret;
mod secrets;
mod wtf8;

pub use codes::{
    AnalysisState, Approval, ApprovalChannel, ArchiveEncryption, ArchiveFormat, ArchiveStatus,
    ChangeKind, ChangeState, ClashStyle, DeviceCapability, DeviceClass, EntryKind, FileClass,
    IssueCode, McpAccess, OperationCommand, OperationSource, OperationStatus, Origin, PlanKind,
    PlanState, Presence, RawHashStatus, ScanState, Sensitivity, SimilarityAlgorithm,
    SuggestionSource, TypeHashStatus, UndoReason, UndoState, WatchBackend, WatchCoverage,
};
pub use config::{
    ArchiveLimits, CatalogConfig, Config, DedupeConfig, FfmpegConfig, HistoryConfig, LiveConfig,
    LiveScope, LogLevel, LogsConfig, OrganizeConfig, OrganizeUnits, PatchConfig, PatchLocation,
    PlanConfig, RecurseArchives, RemovalConfig, RemovalDefault, SecretsConfig, UiConfig,
    UiLanguage, UiTheme,
};
pub use path::{PathError, StoredPath};
pub use profile::{ConsolidateProfile, ProfileDeduplicate, ProfileOrganize, ProfileRemove};
pub use providers::{Provider, ProviderKind, ProvidersFile};
pub use scheme::{Scheme, SchemeFolder, SchemeRule, SchemeRuleClause, UnmatchedPolicy};
pub use secret::SecretString;
pub use secrets::{SecretEntry, SecretKdf, SecretsFile, WrappedKey};
pub use wtf8::Wtf8Error;

/// Current `schema_version` written by this build for every JSON file.
pub const SCHEMA_VERSION: u32 = 1;
