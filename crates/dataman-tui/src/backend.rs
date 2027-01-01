//! Non-blocking host that the TUI polls. The UI never waits to send.

/// Why a command was not queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiBusy {
    /// The command queue is full.
    Busy,
    /// The host has stopped.
    Stopped,
}

/// Stuck-read choice from the progress screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiStuckChoice {
    /// Keep waiting for the current read.
    KeepWaiting,
    /// Skip the stuck file.
    SkipFile,
    /// Skip the stuck device.
    SkipDevice,
}

/// Deduplicate wizard answers sent to the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiDedupeRequest {
    /// Folders to search.
    pub roots: Vec<String>,
    /// MIME types or prefixes. Empty means every type.
    pub types: Vec<String>,
    /// trash or delete.
    pub removal: String,
    /// Allow application files.
    pub allow_application: bool,
    /// Also find near-duplicates.
    pub near: bool,
}

/// Organize wizard answers sent to the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiOrganizeRequest {
    /// Folders to organize.
    pub roots: Vec<String>,
    /// Scheme name.
    pub scheme: String,
    /// Destination folder. Empty means the first selected folder.
    pub into: String,
    /// Clash style name.
    pub clash: String,
    /// Allow copy across volumes.
    pub allow_cross_volume: bool,
    /// Language for built-in folder names.
    pub language: String,
}

/// Catalog wizard answers sent to the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiCatalogRequest {
    /// Folders to catalog.
    pub roots: Vec<String>,
    /// Device classes to skip, as English names.
    pub exclude_classes: Vec<String>,
    /// Archive mode: off, user or all.
    pub archives: String,
    /// Record metadata only.
    pub metadata_only: bool,
    /// Include system content.
    pub include_system: bool,
    /// Include application content.
    pub include_application: bool,
    /// Continue unfinished work.
    pub resume: bool,
}

/// Command from the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiCommand {
    /// Reload home.
    LoadHome,
    /// Load devices for the wizard.
    LoadDevices,
    /// Save wizard answers.
    SaveWizard {
        /// Step number.
        step: i64,
        /// Answers JSON.
        answers_json: String,
    },
    /// Drop saved wizard answers.
    ClearWizard,
    /// Start cataloging.
    StartCatalog(UiCatalogRequest),
    /// Build an exact-dedupe plan.
    StartDedupe(UiDedupeRequest),
    /// Build an organize plan.
    StartOrganize(UiOrganizeRequest),
    /// Build a patch plan for one near-duplicate.
    StartPatch {
        /// File that will be replaced by a patch.
        original: String,
        /// File that stays.
        keeper: String,
    },
    /// Commit an approved plan.
    CommitPlan {
        /// Plan id.
        id: String,
        /// Digest of the approved plan.
        digest: String,
    },
    /// Pause cataloging.
    Pause,
    /// Resume cataloging.
    Resume,
    /// Cancel cataloging.
    Cancel,
    /// Answer a stuck-read prompt.
    Stuck {
        /// Device name.
        device: String,
        /// Choice.
        choice: UiStuckChoice,
    },
    /// Load stats.
    LoadStats,
    /// Load history.
    LoadHistory,
    /// Show one history operation.
    ShowHistory {
        /// Operation number.
        id: i64,
    },
    /// Create an undo plan for one operation.
    CreateUndoPlan {
        /// Operation number.
        id: i64,
    },
    /// Load saved plans.
    LoadPlans,
    /// Approve the selected plan.
    ApprovePlan {
        /// Plan id.
        id: String,
    },
    /// Show one saved plan.
    ShowPlan {
        /// Plan id.
        id: String,
    },
}

/// Home summary drawn by the TUI.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiHome {
    /// Catalog age in hours, if a finished scan exists.
    pub catalog_age_hours: Option<u64>,
    /// Unfinished catalog scan.
    pub unfinished_catalog: bool,
    /// Saved wizard answers.
    pub unfinished_wizard: bool,
    /// Saved wizard step.
    pub wizard_step: Option<i64>,
    /// Saved wizard answers JSON.
    pub wizard_answers: Option<String>,
    /// Unfinished plan ids.
    pub unfinished_plans: Vec<String>,
}

/// One device line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiDevice {
    /// Display path.
    pub mount_path: String,
    /// Class name.
    pub class: String,
    /// Filesystem type.
    pub fs_type: String,
}

/// Stuck-read prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiStuck {
    /// Device name.
    pub device: String,
    /// Current file, if known.
    pub path: Option<String>,
    /// Seconds waited.
    pub waited_seconds: u64,
}

/// Catalog progress.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UiProgress {
    /// listing, analyzing or done.
    pub stage: String,
    /// Files seen.
    pub files_done: u64,
    /// Bytes seen.
    pub bytes_done: u64,
    /// Files expected, after listing.
    pub files_total: Option<u64>,
    /// Bytes expected, after listing.
    pub bytes_total: Option<u64>,
    /// Bytes per second.
    pub bytes_per_second: Option<f64>,
    /// Seconds left, after listing.
    pub seconds_left: Option<u64>,
    /// Current file.
    pub current_file: Option<String>,
    /// Waiting devices: name and seconds.
    pub waiting: Vec<(String, u64)>,
    /// Stuck prompt.
    pub stuck: Option<UiStuck>,
    /// Errors.
    pub errors: Vec<String>,
    /// Failed files.
    pub files_failed: u64,
    /// Paused.
    pub paused: bool,
    /// Cancelled.
    pub cancelled: bool,
}

/// One stats line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiStatsLine {
    /// Label.
    pub name: String,
    /// Files.
    pub files: i64,
    /// Bytes.
    pub bytes: i64,
}

/// Stats snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiStats {
    /// File count.
    pub files: i64,
    /// Logical bytes.
    pub bytes: i64,
    /// Allocated bytes.
    pub allocated: i64,
    /// MIME breakdown.
    pub mime: Vec<UiStatsLine>,
    /// Largest files.
    pub largest_files: Vec<(String, i64)>,
    /// Duplicate savings.
    pub duplicate_savings_bytes: i64,
    /// Compression estimate.
    pub compression_savings_bytes: i64,
    /// Coverage text already formatted by the host? No: raw counts.
    pub analyzed: i64,
    /// Pending analysis.
    pub pending: i64,
    /// Skipped analysis.
    pub skipped: i64,
    /// Failed analysis.
    pub failed: i64,
    /// Error lines.
    pub errors: Vec<String>,
}

/// One history line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiHistoryLine {
    /// Operation number.
    pub id: i64,
    /// Command name, English.
    pub command: String,
    /// Status name, English.
    pub status: String,
}

/// One file in a history detail view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiHistoryFile {
    /// Kind name.
    pub kind: String,
    /// Display path.
    pub path: String,
    /// Undo state name.
    pub undo_state: String,
}

/// History detail for the TUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiHistoryShow {
    /// Operation number.
    pub id: i64,
    /// Command name.
    pub command: String,
    /// Files changed.
    pub files_changed: i64,
    /// Files already undone.
    pub files_undone: i64,
    /// File lines.
    pub files: Vec<UiHistoryFile>,
    /// Undo plan id, if one was just created.
    pub undo_plan_id: Option<String>,
}

/// One duplicate set for the TUI review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiDedupeSet {
    /// Title.
    pub title: String,
    /// Reason already translated by the host? Raw code; TUI translates.
    pub reason: String,
    /// Copies.
    pub copies: usize,
    /// Size of one copy.
    pub size: i64,
    /// Display paths.
    pub names: Vec<String>,
    /// True when the matching name is kept.
    pub kept: Vec<bool>,
    /// Keep all.
    pub keep_all: bool,
    /// Preview and diff lines.
    pub preview: Vec<String>,
}

/// Dedupe plan snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiDedupePlan {
    /// Plan id.
    pub id: String,
    /// Digest.
    pub digest: String,
    /// Approved.
    pub approved: bool,
    /// Sets.
    pub sets: Vec<UiDedupeSet>,
    /// Removals.
    pub removals: usize,
    /// Empty files listed separately.
    pub empty_files: usize,
}

/// Latest host snapshot.
#[derive(Debug, Clone, Default)]
pub struct UiSnapshot {
    /// Home, when loaded.
    pub home: Option<UiHome>,
    /// Devices, when loaded.
    pub devices: Vec<UiDevice>,
    /// Progress.
    pub progress: UiProgress,
    /// True when the last catalog finished.
    pub catalog_finished: bool,
    /// Stats, when loaded.
    pub stats: Option<UiStats>,
    /// History, when loaded.
    pub history: Vec<UiHistoryLine>,
    /// Open history detail.
    pub history_show: Option<UiHistoryShow>,
    /// Last error.
    pub error: Option<String>,
    /// Host is working.
    pub busy: bool,
    /// Catalog is running.
    pub catalog_running: bool,
    /// Saved plans.
    pub plans: Vec<UiPlanLine>,
    /// Selected plan detail.
    pub plan: Option<UiPlanShow>,
    /// Last exact-dedupe plan.
    pub dedupe: Option<UiDedupePlan>,
    /// Last organize plan.
    pub organize: Option<UiOrganizePlan>,
}

/// One planned organize move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiOrganizeMove {
    /// Current path.
    pub from: String,
    /// Destination path.
    pub to: String,
    /// True when the name changed for a clash.
    pub renamed: bool,
}

/// Organize plan snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiOrganizePlan {
    /// Plan id.
    pub id: String,
    /// Digest.
    pub digest: String,
    /// Approved.
    pub approved: bool,
    /// Moves.
    pub moves: Vec<UiOrganizeMove>,
    /// Files left in place.
    pub left: Vec<String>,
    /// Project units.
    pub units: Vec<String>,
    /// Warnings.
    pub warnings: Vec<String>,
}

/// One plan in the TUI list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiPlanLine {
    /// Hex id.
    pub id: String,
    /// Kind.
    pub kind: String,
    /// State.
    pub state: String,
}

/// Plan detail for the TUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiPlanShow {
    /// Hex id.
    pub id: String,
    /// Kind.
    pub kind: String,
    /// State.
    pub state: String,
    /// Digest.
    pub digest: String,
    /// Approved.
    pub approved: bool,
    /// Change lines.
    pub changes: Vec<String>,
}

/// Host that the TUI polls. Implementations must not block the caller.
pub trait UiBackend {
    /// Queue `command` without waiting.
    ///
    /// # Errors
    ///
    /// Returns [`UiBusy`] when the queue is full or the host stopped.
    fn try_command(&self, command: UiCommand) -> Result<(), UiBusy>;

    /// Latest snapshot. Must not wait for disk or database work.
    fn snapshot(&self) -> UiSnapshot;

    /// Pause at once.
    fn pause_now(&self);

    /// Resume at once.
    fn resume_now(&self);

    /// Cancel at once.
    fn cancel_now(&self);

    /// Apply a stuck-read choice at once.
    fn decide_stuck_now(&self, device: &str, choice: UiStuckChoice);
}
