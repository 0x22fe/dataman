//! Errors from engine commands.

use std::path::PathBuf;

/// Failure while running an engine command.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// The store failed.
    #[error(transparent)]
    Store(#[from] dataman_store::StoreError),
    /// The file layer failed.
    #[error(transparent)]
    Platform(#[from] dataman_platform::PlatformError),
    /// A path could not be stored exactly.
    #[error("{0}")]
    Path(#[from] dataman_model::PathError),
    /// JSON settings could not be written.
    #[error("{0}")]
    Json(#[from] serde_json::Error),
    /// Live cataloging is not in this revision.
    #[error("live cataloging is not available yet")]
    LiveUnavailable,
    /// `--resume` was given but no unfinished scan exists.
    #[error("there is no unfinished catalog to resume")]
    NothingToResume,
    /// Another catalog is already running.
    #[error("another catalog is already running")]
    CatalogBusy,
    /// A requested root does not exist.
    #[error("{path}: path does not exist")]
    MissingRoot {
        /// Root that was requested.
        path: PathBuf,
    },
    /// Cataloging was cancelled or interrupted.
    #[error("catalog interrupted")]
    Interrupted,
    /// The catalog database is damaged.
    #[error("the catalog is damaged and must be rebuilt")]
    CatalogDamaged,
    /// A size argument could not be parsed.
    #[error("cannot read size {value}")]
    BadSize {
        /// Text that was given.
        value: String,
    },
    /// A date argument could not be parsed.
    #[error("cannot read date {value}")]
    BadDate {
        /// Text that was given.
        value: String,
    },
    /// A history command name is unknown.
    #[error("unknown command {name}")]
    BadCommand {
        /// Name that was given.
        name: String,
    },
    /// `history show` named an operation that does not exist.
    #[error("there is no operation {id}")]
    HistoryMissing {
        /// Requested operation number.
        id: i64,
    },
    /// Undo is not in this revision.
    #[error("undo is not available yet")]
    UndoUnavailable,
    /// Per-file details were removed, so the operation cannot be undone.
    #[error("details were removed from operation {id}; it can't be undone")]
    DetailsRemoved {
        /// Operation number.
        id: i64,
    },
    /// Nothing in the selection can be undone.
    #[error("nothing in operation {id} can be undone")]
    NothingToUndo {
        /// Operation number.
        id: i64,
    },
    /// History prune is not in this revision.
    #[error("history prune is not available yet")]
    PruneUnavailable,
    /// Near-duplicate search is not in this revision.
    #[error("near-duplicate search is not available yet")]
    NearUnavailable,
    /// Delete-all needs a typed confirmation.
    #[error("delete all copies needs confirmation")]
    DeleteAllNeedsConfirm,
    /// Another commit is already running.
    #[error("another commit is already running")]
    CommitBusy,
    /// The plan id is not in the journal.
    #[error("there is no plan {id}")]
    PlanMissing {
        /// Requested plan id.
        id: String,
    },
    /// The plan cannot be changed in its current state.
    #[error("plan {id} is {state}")]
    PlanState {
        /// Plan id.
        id: String,
        /// Current state name.
        state: String,
    },
    /// Commit needs a matching approval.
    #[error("plan {id} needs approval")]
    NeedsApproval {
        /// Plan id.
        id: String,
    },
    /// The supplied digest does not match the plan.
    #[error("approval digest does not match the plan")]
    DigestMismatch,
    /// Recovery found a change that matches no recovery row.
    #[error("plan {id} needs attention")]
    NeedsAttention {
        /// Plan id.
        id: String,
    },
    /// Journal writes are blocked.
    #[error("file changes are stopped until the journal is recovered")]
    ChangesBlocked,
    /// A safety rule refused the change.
    #[error("{message}")]
    Safety {
        /// Why the change was refused.
        message: String,
    },
    /// Tests stop a commit at a chosen step.
    #[error("commit stopped at a test crash point")]
    SimulatedCrash,
    /// The commit was paused.
    #[error("commit paused")]
    Paused,
    /// I/O outside the store.
    #[error("{path}: {source}")]
    Io {
        /// Path that failed.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
}

impl EngineError {
    /// Process exit code for this error.
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Interrupted | Self::Paused => 130,
            Self::BadSize { .. }
            | Self::BadDate { .. }
            | Self::BadCommand { .. }
            | Self::DeleteAllNeedsConfirm => 2,
            Self::NeedsApproval { .. } | Self::DigestMismatch => 5,
            Self::NeedsAttention { .. } => 4,
            _ => 1,
        }
    }
}
