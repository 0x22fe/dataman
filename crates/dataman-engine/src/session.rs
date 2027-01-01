//! Background session used by the TUI.
//!
//! Commands go through a bounded queue. The UI never waits to send: a full
//! queue is busy. Progress is one slot that workers overwrite.

use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use dataman_model::OperationSource;
use dataman_platform::FileSystem;
use dataman_store::Store;
use dataman_worker::StuckChoice;

use crate::catalog::{CatalogReport, CatalogRequest, run_catalog_with_control};
use crate::commit::{CommitControl, CommitRequest, commit_plan};
use crate::control::{CatalogControl, CatalogProgress};
use crate::dedupe::{DedupePlanReport, DedupeRequest, create_dedupe_plan};
use crate::devices::{DeviceReport, list_devices};
use crate::error::EngineError;
use crate::history::{
    HistoryListReport, HistoryListRequest, HistoryShowReport, HistoryShowRequest, list_history,
    show_history,
};
use crate::home::{HomeSummary, home_summary};
use crate::organize::{OrganizePlanReport, OrganizeRequest, create_organize_plan};
use crate::plan::{
    PlanListReport, PlanListRequest, PlanShowReport, PlanShowRequest, approve_plan, list_plans,
    show_plan,
};
use crate::stats::{StatsReport, StatsRequest, run_stats};
use crate::undo::{ClashChoice, UndoPlanReport, UndoRequest, create_undo_plan};

/// Bound on the UI-to-engine command queue.
pub const COMMAND_QUEUE_LIMIT: usize = 8;

/// Work the TUI can start.
#[derive(Debug, Clone)]
pub enum SessionCommand {
    /// Reload the home summary.
    LoadHome,
    /// List devices for the catalog wizard.
    LoadDevices,
    /// Save catalog wizard answers.
    SaveWizard {
        /// Current step.
        step: i64,
        /// Answers JSON.
        answers_json: String,
    },
    /// Drop saved catalog wizard answers.
    ClearWizard,
    /// Start a catalog run.
    StartCatalog(CatalogRequest),
    /// Build an exact-dedupe plan.
    StartDedupe(DedupeRequest),
    /// Build an organize plan.
    StartOrganize(OrganizeRequest),
    /// Build a patch plan.
    StartPatch {
        /// File that will be replaced.
        original: std::path::PathBuf,
        /// File that stays.
        keeper: std::path::PathBuf,
    },
    /// Commit an approved plan.
    CommitPlan {
        /// Plan id.
        id: String,
        /// Digest of the approved plan.
        digest: String,
    },
    /// Pause the current catalog.
    Pause,
    /// Resume a paused catalog.
    Resume,
    /// Cancel the current catalog.
    Cancel,
    /// Answer a stuck-read prompt.
    Stuck {
        /// Device key or label.
        device: String,
        /// User choice.
        choice: StuckChoice,
    },
    /// Load stats for the whole catalog.
    LoadStats,
    /// Load read-only history.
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
    /// Show one saved plan.
    ShowPlan {
        /// Plan id.
        id: String,
    },
    /// Approve a saved plan.
    ApprovePlan {
        /// Plan id.
        id: String,
    },
    /// Stop the session. Hung reads are left behind.
    Shutdown,
}

/// Latest results the TUI can draw.
#[derive(Debug, Clone, Default)]
pub struct SessionSnapshot {
    /// Home summary, when loaded.
    pub home: Option<HomeSummary>,
    /// Devices, when loaded.
    pub devices: Option<DeviceReport>,
    /// Catalog progress.
    pub progress: CatalogProgress,
    /// Last catalog report.
    pub catalog: Option<CatalogReport>,
    /// Last stats report.
    pub stats: Option<StatsReport>,
    /// Last history list.
    pub history: Option<HistoryListReport>,
    /// Last history detail.
    pub history_show: Option<HistoryShowReport>,
    /// Last undo plan.
    pub undo_plan: Option<UndoPlanReport>,
    /// Last plan list.
    pub plans: Option<PlanListReport>,
    /// Last plan detail.
    pub plan: Option<PlanShowReport>,
    /// Last exact-dedupe plan.
    pub dedupe: Option<DedupePlanReport>,
    /// Last organize plan.
    pub organize: Option<OrganizePlanReport>,
    /// Last error text.
    pub error: Option<String>,
    /// True while a command is running.
    pub busy: bool,
    /// True when a catalog is running.
    pub catalog_running: bool,
}

/// Why a command was not queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionSendError {
    /// The command queue is full.
    Busy,
    /// The session has stopped.
    Stopped,
}

struct Shared {
    snapshot: Mutex<SessionSnapshot>,
    control: Mutex<CatalogControl>,
}

/// Engine session running on its own thread.
pub struct EngineSession {
    tx: SyncSender<SessionCommand>,
    shared: Arc<Shared>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl EngineSession {
    /// Start a session that owns `store` and `fs`.
    #[must_use]
    pub fn start(store: Store, fs: Arc<dyn FileSystem>, app_version: String) -> Self {
        let (tx, rx) = mpsc::sync_channel(COMMAND_QUEUE_LIMIT);
        let shared = Arc::new(Shared {
            snapshot: Mutex::new(SessionSnapshot::default()),
            control: Mutex::new(CatalogControl::new(dataman_analyze::CancelToken::new())),
        });
        let worker_shared = Arc::clone(&shared);
        let join = thread::Builder::new()
            .name("dataman-engine".to_string())
            .spawn(move || session_loop(store, fs, app_version, rx, worker_shared))
            .ok();
        Self {
            tx,
            shared,
            join: Mutex::new(join),
        }
    }

    /// Queue `command` without waiting. A full queue is [`SessionSendError::Busy`].
    ///
    /// # Errors
    ///
    /// Returns [`SessionSendError`] when the queue is full or the session stopped.
    pub fn try_send(&self, command: SessionCommand) -> Result<(), SessionSendError> {
        match self.tx.try_send(command) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err(SessionSendError::Busy),
            Err(TrySendError::Disconnected(_)) => Err(SessionSendError::Stopped),
        }
    }

    /// Latest snapshot. Never waits for disk or database work.
    #[must_use]
    pub fn snapshot(&self) -> SessionSnapshot {
        let mut snapshot = self
            .shared
            .snapshot
            .try_lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        if let Ok(control) = self.shared.control.try_lock() {
            snapshot.progress = control.progress();
        }
        snapshot
    }

    /// Pause without waiting for the command queue.
    pub fn pause_now(&self) {
        if let Ok(control) = self.shared.control.try_lock() {
            control.pause();
        } else {
            let _ = self.try_send(SessionCommand::Pause);
        }
    }

    /// Resume without waiting for the command queue.
    pub fn resume_now(&self) {
        if let Ok(control) = self.shared.control.try_lock() {
            control.resume();
        } else {
            let _ = self.try_send(SessionCommand::Resume);
        }
    }

    /// Cancel without waiting for the command queue.
    pub fn cancel_now(&self) {
        if let Ok(control) = self.shared.control.try_lock() {
            control.cancel();
        } else {
            let _ = self.try_send(SessionCommand::Cancel);
        }
    }

    /// Apply a stuck-read choice without waiting for the command queue.
    pub fn decide_stuck_now(&self, device: &str, choice: StuckChoice) {
        if let Ok(control) = self.shared.control.try_lock() {
            control.decide_stuck(device, choice);
        } else {
            let _ = self.try_send(SessionCommand::Stuck {
                device: device.to_string(),
                choice,
            });
        }
    }
}

impl Drop for EngineSession {
    fn drop(&mut self) {
        self.cancel_now();
        let _ = self.tx.try_send(SessionCommand::Shutdown);
        // Do not join: a stuck read must never hold up quit.
        if let Ok(mut join) = self.join.lock() {
            let _ = join.take();
        }
    }
}

fn session_loop(
    store: Store,
    fs: Arc<dyn FileSystem>,
    app_version: String,
    rx: Receiver<SessionCommand>,
    shared: Arc<Shared>,
) {
    while let Ok(command) = rx.recv() {
        match command {
            SessionCommand::Shutdown => break,
            SessionCommand::Pause => {
                if let Ok(control) = shared.control.lock() {
                    control.pause();
                }
            }
            SessionCommand::Resume => {
                if let Ok(control) = shared.control.lock() {
                    control.resume();
                }
            }
            SessionCommand::Cancel => {
                if let Ok(control) = shared.control.lock() {
                    control.cancel();
                }
            }
            SessionCommand::Stuck { device, choice } => {
                if let Ok(control) = shared.control.lock() {
                    control.decide_stuck(&device, choice);
                }
            }
            SessionCommand::LoadHome => {
                set_busy(&shared, true);
                match home_summary(&store) {
                    Ok(home) => update(&shared, |snapshot| {
                        snapshot.home = Some(home);
                        snapshot.error = None;
                    }),
                    Err(error) => set_error(&shared, error),
                }
                set_busy(&shared, false);
            }
            SessionCommand::LoadDevices => {
                set_busy(&shared, true);
                match list_devices(&store, fs.as_ref(), OperationSource::Tui, &app_version) {
                    Ok(devices) => update(&shared, |snapshot| {
                        snapshot.devices = Some(devices);
                        snapshot.error = None;
                    }),
                    Err(error) => set_error(&shared, error),
                }
                set_busy(&shared, false);
            }
            SessionCommand::SaveWizard { step, answers_json } => {
                let _ = store.journal().save_wizard(
                    dataman_model::OperationCommand::Catalog.code(),
                    step,
                    answers_json,
                );
            }
            SessionCommand::ClearWizard => {
                let _ = store
                    .journal()
                    .clear_wizard(dataman_model::OperationCommand::Catalog.code());
            }
            SessionCommand::StartDedupe(request) => {
                set_busy(&shared, true);
                match create_dedupe_plan(&store, Arc::clone(&fs), request) {
                    Ok(report) => update(&shared, |snapshot| {
                        snapshot.dedupe = Some(report);
                        snapshot.error = None;
                    }),
                    Err(error) => set_error(&shared, error),
                }
                set_busy(&shared, false);
            }
            SessionCommand::StartOrganize(request) => {
                set_busy(&shared, true);
                match create_organize_plan(&store, Arc::clone(&fs), request) {
                    Ok(report) => update(&shared, |snapshot| {
                        snapshot.organize = Some(report);
                        snapshot.error = None;
                    }),
                    Err(error) => set_error(&shared, error),
                }
                set_busy(&shared, false);
            }
            SessionCommand::StartPatch { original, keeper } => {
                set_busy(&shared, true);
                match crate::patch::create_patch_plan(
                    &store,
                    Arc::clone(&fs),
                    crate::patch::PatchCreateRequest {
                        original,
                        keeper,
                        force: false,
                        removal: crate::dedupe::DedupeRemoval::Trash,
                        watch_folders: true,
                        source: OperationSource::Tui,
                        app_version: app_version.clone(),
                    },
                ) {
                    Ok(report) => update(&shared, |snapshot| {
                        snapshot.plan = Some(report.plan);
                        snapshot.error = report.warning;
                    }),
                    Err(error) => set_error(&shared, error),
                }
                set_busy(&shared, false);
            }
            SessionCommand::CommitPlan { id, digest } => {
                set_busy(&shared, true);
                match commit_plan(
                    &store,
                    Arc::clone(&fs),
                    CommitRequest {
                        id: Some(id.clone()),
                        approve_digest: Some(digest),
                        no_watch: false,
                        resume: false,
                        source: OperationSource::Tui,
                        app_version: app_version.clone(),
                    },
                    &CommitControl::new(),
                ) {
                    Ok(_) => {
                        load_plan_detail(&store, &shared, &app_version, &id);
                        update(&shared, |snapshot| {
                            if let Some(dedupe) = snapshot.dedupe.as_mut()
                                && dedupe.plan.id == id
                            {
                                dedupe.plan.approved = true;
                                dedupe.plan.state = "committed".to_string();
                            }
                        });
                    }
                    Err(error) => set_error(&shared, error),
                }
                set_busy(&shared, false);
            }
            SessionCommand::StartCatalog(request) => {
                let control = CatalogControl::new(dataman_analyze::CancelToken::new());
                if let Ok(mut slot) = shared.control.lock() {
                    *slot = control.clone();
                }
                update(&shared, |snapshot| {
                    snapshot.catalog_running = true;
                    snapshot.busy = true;
                    snapshot.catalog = None;
                    snapshot.error = None;
                });
                let result = run_catalog_with_control(&store, Arc::clone(&fs), request, &control);
                match result {
                    Ok(report) => update(&shared, |snapshot| {
                        snapshot.catalog = Some(report);
                        snapshot.catalog_running = false;
                    }),
                    Err(error) => {
                        set_error(&shared, error);
                        update(&shared, |snapshot| {
                            snapshot.catalog_running = false;
                        });
                    }
                }
                set_busy(&shared, false);
            }
            SessionCommand::LoadStats => {
                set_busy(&shared, true);
                match run_stats(
                    &store,
                    StatsRequest {
                        paths: Vec::new(),
                        by: None,
                        top: 10,
                        source: OperationSource::Tui,
                        app_version: app_version.clone(),
                    },
                ) {
                    Ok(stats) => update(&shared, |snapshot| {
                        snapshot.stats = Some(stats);
                        snapshot.error = None;
                    }),
                    Err(error) => set_error(&shared, error),
                }
                set_busy(&shared, false);
            }
            SessionCommand::LoadHistory => {
                set_busy(&shared, true);
                match list_history(
                    &store,
                    HistoryListRequest {
                        all: true,
                        command: None,
                        path: None,
                        since_ms: None,
                        source: OperationSource::Tui,
                        app_version: app_version.clone(),
                    },
                ) {
                    Ok(history) => update(&shared, |snapshot| {
                        snapshot.history = Some(history);
                        snapshot.error = None;
                    }),
                    Err(error) => set_error(&shared, error),
                }
                set_busy(&shared, false);
            }
            SessionCommand::ShowHistory { id } => {
                set_busy(&shared, true);
                match show_history(
                    &store,
                    HistoryShowRequest {
                        id,
                        files: true,
                        failed: false,
                        source: OperationSource::Tui,
                        app_version: app_version.clone(),
                    },
                ) {
                    Ok(report) => update(&shared, |snapshot| {
                        snapshot.history_show = Some(report);
                        snapshot.error = None;
                    }),
                    Err(error) => set_error(&shared, error),
                }
                set_busy(&shared, false);
            }
            SessionCommand::CreateUndoPlan { id } => {
                set_busy(&shared, true);
                match create_undo_plan(
                    &store,
                    fs.as_ref(),
                    UndoRequest {
                        id,
                        groups: Vec::new(),
                        files: Vec::new(),
                        on_clash: ClashChoice::Skip,
                        include_later: true,
                        watch_folders: true,
                        source: OperationSource::Tui,
                        app_version: app_version.clone(),
                    },
                ) {
                    Ok(report) => update(&shared, |snapshot| {
                        snapshot.undo_plan = Some(report);
                        snapshot.error = None;
                    }),
                    Err(error) => set_error(&shared, error),
                }
                set_busy(&shared, false);
            }
            SessionCommand::LoadPlans => {
                set_busy(&shared, true);
                match list_plans(
                    &store,
                    PlanListRequest {
                        source: OperationSource::Tui,
                        app_version: app_version.clone(),
                    },
                ) {
                    Ok(plans) => {
                        let first = plans.plans.first().map(|line| line.id.clone());
                        update(&shared, |snapshot| {
                            snapshot.plans = Some(plans);
                            snapshot.error = None;
                        });
                        if let Some(id) = first {
                            load_plan_detail(&store, &shared, &app_version, &id);
                        } else {
                            update(&shared, |snapshot| snapshot.plan = None);
                        }
                    }
                    Err(error) => set_error(&shared, error),
                }
                set_busy(&shared, false);
            }
            SessionCommand::ShowPlan { id } => {
                set_busy(&shared, true);
                load_plan_detail(&store, &shared, &app_version, &id);
                set_busy(&shared, false);
            }
            SessionCommand::ApprovePlan { id } => {
                set_busy(&shared, true);
                match approve_plan(
                    &store,
                    Some(&id),
                    dataman_model::ApprovalChannel::Tui,
                    OperationSource::Tui,
                    &app_version,
                ) {
                    Ok(_) => {
                        load_plan_detail(&store, &shared, &app_version, &id);
                        update(&shared, |snapshot| {
                            if let Some(dedupe) = snapshot.dedupe.as_mut()
                                && dedupe.plan.id == id
                            {
                                dedupe.plan.approved = true;
                            }
                            if let Some(organize) = snapshot.organize.as_mut()
                                && organize.plan.id == id
                            {
                                organize.plan.approved = true;
                            }
                        });
                    }
                    Err(error) => set_error(&shared, error),
                }
                set_busy(&shared, false);
            }
        }
    }
}

fn load_plan_detail(store: &Store, shared: &Shared, app_version: &str, id: &str) {
    match show_plan(
        store,
        PlanShowRequest {
            id: Some(id.to_string()),
            source: OperationSource::Tui,
            app_version: app_version.to_string(),
            record: true,
        },
    ) {
        Ok(plan) => update(shared, |snapshot| {
            snapshot.plan = Some(plan);
            snapshot.error = None;
        }),
        Err(error) => set_error(shared, error),
    }
}

fn set_busy(shared: &Shared, busy: bool) {
    update(shared, |snapshot| snapshot.busy = busy);
}

fn set_error(shared: &Shared, error: EngineError) {
    update(shared, |snapshot| {
        snapshot.error = Some(error.to_string());
    });
}

fn update(shared: &Shared, edit: impl FnOnce(&mut SessionSnapshot)) {
    if let Ok(mut snapshot) = shared.snapshot.lock() {
        edit(&mut snapshot);
    }
}
