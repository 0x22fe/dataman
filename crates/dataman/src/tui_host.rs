//! Maps the TUI backend trait onto the engine session.

use std::path::PathBuf;
use std::sync::Arc;

use dataman_engine::{
    CatalogRequest, DedupeRemoval, DedupeRequest, EngineSession, OrganizeRequest, SessionCommand,
    SessionSendError, SessionSnapshot,
};
use dataman_model::{ClashStyle, DeviceClass, OperationSource, RecurseArchives};
use dataman_platform::FileSystem;
use dataman_store::Store;
use dataman_tui::{
    UiBackend, UiBusy, UiCatalogRequest, UiCommand, UiDedupePlan, UiDedupeRequest, UiDedupeSet,
    UiDevice, UiHistoryFile, UiHistoryLine, UiHistoryShow, UiHome, UiOrganizeMove, UiOrganizePlan,
    UiOrganizeRequest, UiPlanLine, UiPlanShow, UiProgress, UiSnapshot, UiStats, UiStatsLine,
    UiStuck, UiStuckChoice,
};
use dataman_worker::StuckChoice;

/// TUI host backed by a background engine session.
pub struct TuiHost {
    session: EngineSession,
}

impl TuiHost {
    /// Start a host that owns `store` and `fs`.
    #[must_use]
    pub fn start(store: Store, fs: Arc<dyn FileSystem>, app_version: String) -> Self {
        Self {
            session: EngineSession::start(store, fs, app_version),
        }
    }
}

impl UiBackend for TuiHost {
    fn try_command(&self, command: UiCommand) -> Result<(), UiBusy> {
        let mapped = map_command(command);
        self.session.try_send(mapped).map_err(|error| match error {
            SessionSendError::Busy => UiBusy::Busy,
            SessionSendError::Stopped => UiBusy::Stopped,
        })
    }

    fn snapshot(&self) -> UiSnapshot {
        map_snapshot(self.session.snapshot())
    }

    fn pause_now(&self) {
        self.session.pause_now();
    }

    fn resume_now(&self) {
        self.session.resume_now();
    }

    fn cancel_now(&self) {
        self.session.cancel_now();
    }

    fn decide_stuck_now(&self, device: &str, choice: UiStuckChoice) {
        self.session.decide_stuck_now(device, map_choice(choice));
    }
}

fn map_choice(choice: UiStuckChoice) -> StuckChoice {
    match choice {
        UiStuckChoice::KeepWaiting => StuckChoice::KeepWaiting,
        UiStuckChoice::SkipFile => StuckChoice::SkipFile,
        UiStuckChoice::SkipDevice => StuckChoice::SkipDevice,
    }
}

fn map_command(command: UiCommand) -> SessionCommand {
    match command {
        UiCommand::LoadHome => SessionCommand::LoadHome,
        UiCommand::LoadDevices => SessionCommand::LoadDevices,
        UiCommand::SaveWizard { step, answers_json } => {
            SessionCommand::SaveWizard { step, answers_json }
        }
        UiCommand::ClearWizard => SessionCommand::ClearWizard,
        UiCommand::StartCatalog(request) => SessionCommand::StartCatalog(map_request(request)),
        UiCommand::StartDedupe(request) => SessionCommand::StartDedupe(map_dedupe(request)),
        UiCommand::StartOrganize(request) => SessionCommand::StartOrganize(map_organize(request)),
        UiCommand::StartPatch { original, keeper } => SessionCommand::StartPatch {
            original: PathBuf::from(original),
            keeper: PathBuf::from(keeper),
        },
        UiCommand::CommitPlan { id, digest } => SessionCommand::CommitPlan { id, digest },
        UiCommand::Pause => SessionCommand::Pause,
        UiCommand::Resume => SessionCommand::Resume,
        UiCommand::Cancel => SessionCommand::Cancel,
        UiCommand::Stuck { device, choice } => SessionCommand::Stuck {
            device,
            choice: map_choice(choice),
        },
        UiCommand::LoadStats => SessionCommand::LoadStats,
        UiCommand::LoadHistory => SessionCommand::LoadHistory,
        UiCommand::ShowHistory { id } => SessionCommand::ShowHistory { id },
        UiCommand::CreateUndoPlan { id } => SessionCommand::CreateUndoPlan { id },
        UiCommand::LoadPlans => SessionCommand::LoadPlans,
        UiCommand::ApprovePlan { id } => SessionCommand::ApprovePlan { id },
        UiCommand::ShowPlan { id } => SessionCommand::ShowPlan { id },
    }
}

fn map_request(request: UiCatalogRequest) -> CatalogRequest {
    CatalogRequest {
        roots: request.roots.into_iter().map(PathBuf::from).collect(),
        exclude_globs: Vec::new(),
        exclude_classes: request
            .exclude_classes
            .iter()
            .filter_map(|name| parse_class(name))
            .collect(),
        archives: match request.archives.as_str() {
            "user" => RecurseArchives::UserContent,
            "all" => RecurseArchives::All,
            _ => RecurseArchives::Off,
        },
        metadata_only: request.metadata_only,
        resume: request.resume,
        include_system: request.include_system,
        include_application: request.include_application,
        source: OperationSource::Tui,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

fn map_organize(request: UiOrganizeRequest) -> OrganizeRequest {
    OrganizeRequest {
        paths: request.roots.into_iter().map(PathBuf::from).collect(),
        scheme: request.scheme,
        into: if request.into.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(request.into))
        },
        clash_style: ClashStyle::parse(&request.clash),
        provider: None,
        use_existing_catalog: false,
        allow_application: false,
        allow_cross_volume: request.allow_cross_volume,
        watch_folders: true,
        language: request.language,
        source: OperationSource::Tui,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

fn map_dedupe(request: UiDedupeRequest) -> DedupeRequest {
    DedupeRequest {
        paths: request.roots.into_iter().map(PathBuf::from).collect(),
        near: request.near,
        types: request.types,
        removal: if request.removal == "delete" {
            DedupeRemoval::Delete
        } else {
            DedupeRemoval::Trash
        },
        use_existing_catalog: false,
        allow_application: request.allow_application,
        delete_all: false,
        confirm_delete_all: false,
        watch_folders: true,
        source: OperationSource::Tui,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

fn parse_class(name: &str) -> Option<DeviceClass> {
    match name {
        "internal" => Some(DeviceClass::Internal),
        "external" => Some(DeviceClass::External),
        "removable" => Some(DeviceClass::Removable),
        "network" => Some(DeviceClass::Network),
        "cloud" => Some(DeviceClass::Cloud),
        "virtual" => Some(DeviceClass::Virtual),
        "optical" => Some(DeviceClass::Optical),
        _ => None,
    }
}

fn map_snapshot(snapshot: SessionSnapshot) -> UiSnapshot {
    UiSnapshot {
        home: snapshot.home.map(|home| UiHome {
            catalog_age_hours: home.catalog_age_hours,
            unfinished_catalog: home.unfinished_catalog,
            unfinished_wizard: home.unfinished_wizard,
            wizard_step: home.wizard_step,
            wizard_answers: home.wizard_answers,
            unfinished_plans: home.unfinished_plans,
        }),
        devices: snapshot
            .devices
            .map(|report| {
                report
                    .devices
                    .into_iter()
                    .map(|device| UiDevice {
                        mount_path: device.mount_path,
                        class: device.class,
                        fs_type: device.fs_type,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        progress: UiProgress {
            stage: match snapshot.progress.stage {
                dataman_engine::CatalogStage::Listing => "listing".to_string(),
                dataman_engine::CatalogStage::Analyzing => "analyzing".to_string(),
                dataman_engine::CatalogStage::Done => "done".to_string(),
            },
            files_done: snapshot.progress.files_done,
            bytes_done: snapshot.progress.bytes_done,
            files_total: snapshot.progress.files_total,
            bytes_total: snapshot.progress.bytes_total,
            bytes_per_second: snapshot.progress.bytes_per_second,
            seconds_left: snapshot.progress.seconds_left,
            current_file: snapshot.progress.current_file,
            waiting: snapshot.progress.waiting,
            stuck: snapshot.progress.stuck.map(|stuck| UiStuck {
                device: stuck.device,
                path: stuck.path,
                waited_seconds: stuck.waited_seconds,
            }),
            errors: snapshot.progress.errors,
            files_failed: snapshot.progress.files_failed,
            paused: snapshot.progress.paused,
            cancelled: snapshot.progress.cancelled,
        },
        catalog_finished: snapshot.catalog.is_some(),
        stats: snapshot.stats.map(|stats| UiStats {
            files: stats.files,
            bytes: stats.bytes,
            allocated: stats.allocated,
            mime: stats
                .breakdowns
                .mime
                .into_iter()
                .map(|bucket| UiStatsLine {
                    name: bucket.name,
                    files: bucket.files,
                    bytes: bucket.bytes,
                })
                .collect(),
            largest_files: stats
                .largest_files
                .into_iter()
                .map(|item| (item.path, item.bytes))
                .collect(),
            duplicate_savings_bytes: stats.duplicate_savings_bytes,
            compression_savings_bytes: stats.compression_savings_bytes,
            analyzed: stats.coverage.analyzed,
            pending: stats.coverage.pending,
            skipped: stats.coverage.skipped,
            failed: stats.coverage.failed,
            errors: stats
                .errors
                .into_iter()
                .map(|error| format!("{}: {}", error.path, error.message))
                .collect(),
        }),
        history: snapshot
            .history
            .map(|report| {
                report
                    .operations
                    .into_iter()
                    .map(|line| UiHistoryLine {
                        id: line.id,
                        command: line.command,
                        status: line.status,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        history_show: snapshot.history_show.map(|report| UiHistoryShow {
            id: report.id,
            command: report.command,
            files_changed: report.files_changed,
            files_undone: report.files_undone,
            files: report
                .files
                .into_iter()
                .map(|file| UiHistoryFile {
                    kind: file.kind,
                    path: file.new_path.or(file.old_path).unwrap_or_default(),
                    undo_state: file.undo_state,
                })
                .collect(),
            undo_plan_id: snapshot.undo_plan.as_ref().map(|plan| plan.plan.id.clone()),
        }),
        error: snapshot.error,
        busy: snapshot.busy,
        catalog_running: snapshot.catalog_running,
        plans: snapshot
            .plans
            .map(|report| {
                report
                    .plans
                    .into_iter()
                    .map(|line| UiPlanLine {
                        id: line.id,
                        kind: line.kind,
                        state: line.state,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        dedupe: snapshot.dedupe.map(|report| UiDedupePlan {
            id: report.plan.id,
            digest: report.plan.digest,
            approved: report.plan.approved,
            removals: report.removals,
            empty_files: report.empty_files.len(),
            sets: report
                .sets
                .into_iter()
                .map(|set| UiDedupeSet {
                    title: set.title,
                    reason: set.reason,
                    copies: set.copies,
                    size: set.size,
                    keep_all: set.keep_all,
                    preview: set.preview.clone(),
                    names: set.names.iter().map(|name| name.path.clone()).collect(),
                    kept: set.names.iter().map(|name| name.keep).collect(),
                })
                .collect(),
        }),
        organize: snapshot.organize.map(|report| UiOrganizePlan {
            id: report.plan.id,
            digest: report.plan.digest,
            approved: report.plan.approved,
            moves: report
                .moves
                .into_iter()
                .map(|item| UiOrganizeMove {
                    from: item.from,
                    to: item.to,
                    renamed: item.renamed,
                })
                .collect(),
            left: report.left,
            units: report.units,
            warnings: report.warnings,
        }),
        plan: snapshot.plan.map(|plan| UiPlanShow {
            id: plan.id,
            kind: plan.kind,
            state: plan.state,
            digest: plan.digest,
            approved: plan.approved,
            changes: plan
                .changes
                .into_iter()
                .map(|change| {
                    format!(
                        "{} {} {} -> {}",
                        change.sequence,
                        change.kind,
                        change.old_path.unwrap_or_default(),
                        change.new_path.unwrap_or_default()
                    )
                })
                .collect(),
        }),
    }
}
