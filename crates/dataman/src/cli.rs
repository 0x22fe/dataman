//! Command-line interface for the `dataman` binary.

use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::Arc;

use clap::{Parser, Subcommand, ValueEnum};
use dataman_engine::{
    CancelToken, CatalogRequest, ClashChoice, CommitControl, CommitRequest, DedupeRemoval,
    DedupeRequest, EngineError, FindRequest, HistoryListRequest, HistoryShowRequest,
    OrganizeRequest, PatchCreateRequest, PatchRestoreRequest, PlanEditRequest, PlanListRequest,
    PlanShowRequest, StatsBy, StatsRequest, UndoRequest, abandon_plan, approve_plan, commit_plan,
    create_dedupe_plan, create_organize_plan, create_patch_plan, create_restore_plan,
    create_undo_plan, default_removal, edit_plan, list_devices, list_history, list_patches,
    list_plans, list_schemes, load_scheme, new_scheme, parse_larger, parse_since, pause_plan,
    reject_prune, resume_plan, run_catalog, run_find, run_stats, show_history, show_plan,
    validate_scheme, verify_patches,
};
use dataman_locale::{LanguageChoice, Locale, is_yes, resolve_language};
use dataman_model::ApprovalChannel;
use dataman_model::{ClashStyle, DeviceClass, LogsConfig, OperationSource, RecurseArchives};
use dataman_platform::RealFs;
use dataman_store::{CatalogHealth, DataDir, Loaded, Store};

/// Top-level arguments for `dataman`.
///
/// `--help`, `--version` and shell completions are not recorded as operations.
/// `--help` stays in English.
#[derive(Debug, Parser)]
#[command(
    name = "dataman",
    version,
    about = "Catalog, deduplicate and organize large sets of files.",
    long_about = "dataman catalogs files, finds duplicates and reorganizes folders.\n\
                  It will run as a TUI by default, as a CLI, or as a local MCP server.\n\
                  With no command it opens the TUI. This build catalogs files, lists devices,
                  shows stats, finds files, lists history, undoes a saved operation,
                  builds exact-dedupe, patch and organize plans and commits saved plans. The MCP server lands later."
)]
pub struct Cli {
    /// Interface language: en, fr or es. Regional tags such as fr-CA use French.
    #[arg(long, global = true)]
    pub lang: Option<String>,
    /// Write JSON to stdout. JSON stays in English.
    #[arg(long, global = true)]
    pub json: bool,
    /// Turn off folder watching for this run.
    #[arg(long, global = true)]
    pub no_watch: bool,
    /// Command to run. With no command this build opens the TUI.
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// CLI commands in this revision.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// List names and metadata, then read file contents.
    Catalog {
        /// Folders or files to catalog. Defaults to the current directory.
        paths: Vec<PathBuf>,
        /// Skip names that match this glob. Repeatable.
        #[arg(long = "exclude")]
        exclude: Vec<String>,
        /// Skip this device class. Repeatable.
        #[arg(long = "exclude-class")]
        exclude_class: Vec<DeviceClassArg>,
        /// Archive recursion. Extraction is not in this revision; default off.
        #[arg(long, value_enum, default_value_t = ArchivesArg::Off)]
        archives: ArchivesArg,
        /// Record metadata only. Do not read file contents.
        #[arg(long)]
        metadata_only: bool,
        /// Live cataloging. Not available yet.
        #[arg(long)]
        live: bool,
        /// Continue the latest unfinished scan.
        #[arg(long)]
        resume: bool,
    },
    /// List mounted devices.
    Devices,
    /// Show counts, sizes and space used from the catalog.
    Stats {
        /// Paths to include. Empty means the whole catalog.
        paths: Vec<PathBuf>,
        /// Breakdown to print: mime, class, origin or device.
        #[arg(long, value_enum)]
        by: Option<StatsByArg>,
        /// How many largest files and folders to show.
        #[arg(long, default_value_t = 10)]
        top: usize,
    },
    /// Find exact copies and save a plan. Disk files stay unchanged until commit.
    Deduplicate {
        /// Folders to search. Defaults to the current directory.
        paths: Vec<PathBuf>,
        /// Also find near-duplicates.
        #[arg(long)]
        near: bool,
        /// MIME types or prefixes, comma-separated, such as image,text.
        #[arg(long)]
        types: Option<String>,
        /// How to remove extra copies: trash or delete.
        #[arg(long, value_enum)]
        remove: Option<RemoveArg>,
        /// Use the existing catalog and skip the refresh.
        #[arg(long)]
        use_existing_catalog: bool,
        /// Allow application files.
        #[arg(long)]
        allow_application: bool,
        /// Remove every copy. Needs `--confirm-delete-all`.
        #[arg(long)]
        delete_all: bool,
        /// Confirm that every copy may be removed.
        #[arg(long)]
        confirm_delete_all: bool,
    },
    /// Find cataloged files.
    Find {
        /// Name or path fragment. Empty matches every file.
        query: Option<String>,
        /// MIME type, or a prefix such as image/*.
        #[arg(long)]
        mime: Option<String>,
        /// Keep files strictly larger than this size, such as 10K or 2MiB.
        #[arg(long)]
        larger: Option<String>,
        /// Keep only files marked sensitive.
        #[arg(long)]
        sensitive: bool,
    },
    /// List recorded operations, or show one.
    History {
        /// Include read-only operations.
        #[arg(long)]
        all: bool,
        /// Keep only this command name.
        #[arg(long)]
        command: Option<String>,
        /// Keep operations that mention this path.
        #[arg(long)]
        path: Option<PathBuf>,
        /// Keep operations started on or after this date, YYYY-MM-DD.
        #[arg(long)]
        since: Option<String>,
        /// History action. With no action, list operations.
        #[command(subcommand)]
        action: Option<HistoryCommand>,
    },
    /// List, show, edit, approve, commit, pause, resume or abandon a plan.
    Plan {
        /// Plan action.
        #[command(subcommand)]
        action: PlanCommand,
    },
    /// Create, restore, verify or list byte-exact patches.
    Patch {
        /// Patch action.
        #[command(subcommand)]
        action: PatchCommand,
    },
    /// Organize files into a scheme and save a plan. Disk files stay unchanged until commit.
    Organize {
        /// Folders to organize. Defaults to the current directory.
        paths: Vec<PathBuf>,
        /// Scheme name: saved, `os` or `topic`.
        #[arg(long)]
        scheme: String,
        /// Destination folder. Defaults to the first selected folder.
        #[arg(long)]
        into: Option<PathBuf>,
        /// Clash style: number, date, month, date_time, original_folder, content_code or no_rename.
        #[arg(long)]
        clash: Option<String>,
        /// Model provider. Ignored in this revision; matching uses rules only.
        #[arg(long)]
        provider: Option<String>,
        /// Use the existing catalog and skip the refresh.
        #[arg(long)]
        use_existing_catalog: bool,
        /// Allow application files.
        #[arg(long)]
        allow_application: bool,
        /// Allow copy, hash check and removal across volumes.
        #[arg(long)]
        allow_cross_volume: bool,
    },
    /// List, show, create or validate organize schemes.
    Scheme {
        /// Scheme action.
        #[command(subcommand)]
        action: SchemeCommand,
    },
}

/// Scheme subcommands.
#[derive(Debug, Subcommand)]
pub enum SchemeCommand {
    /// List built-in and saved schemes.
    List,
    /// Show one scheme as JSON.
    Show {
        /// Scheme name.
        name: String,
    },
    /// Save a new empty scheme.
    New {
        /// Scheme name.
        name: String,
    },
    /// Check that a scheme can be loaded.
    Validate {
        /// Scheme name.
        name: String,
    },
    /// Suggest a scheme. Not available until classifiers land.
    Suggest,
}

/// Patch subcommands.
#[derive(Debug, Subcommand)]
pub enum PatchCommand {
    /// Build a patch and save a plan. Disk files stay unchanged until commit.
    Create {
        /// File that will be replaced by a patch.
        original: PathBuf,
        /// File that stays.
        keeper: PathBuf,
        /// Create even when the saving is below the threshold.
        #[arg(long)]
        force: bool,
        /// How to remove the original after the patch is written: trash or delete.
        #[arg(long, value_enum)]
        remove: Option<RemoveArg>,
    },
    /// Save a plan that restores the original from a patch.
    Restore {
        /// Patch file.
        patch: PathBuf,
    },
    /// Check that a patch, or every recorded patch, restores exactly.
    Verify {
        /// Patch file. With no path, check every recorded patch.
        patch: Option<PathBuf>,
    },
    /// List recorded patches.
    List,
}

/// Removal method for extra copies.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum RemoveArg {
    /// Move extra copies to the trash.
    Trash,
    /// Delete extra copies permanently.
    Delete,
}

/// Clash handling for `history undo`.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ClashArg {
    /// Leave the occupying file and skip this undo.
    Skip,
    /// Restore beside it under a numbered name.
    Rename,
}

/// History subcommands in this revision.
#[derive(Debug, Subcommand)]
pub enum HistoryCommand {
    /// Show one operation.
    Show {
        /// Operation number.
        id: i64,
        /// Include file changes.
        #[arg(long)]
        files: bool,
        /// Keep only failed file changes.
        #[arg(long)]
        failed: bool,
    },
    /// Create an undo plan for an operation. Disk files stay unchanged until commit.
    Undo {
        /// Operation number.
        id: i64,
        /// Groups to undo.
        #[arg(long = "group")]
        group: Vec<i64>,
        /// Files to undo.
        #[arg(long = "file")]
        file: Vec<PathBuf>,
        /// What to do when the original path is occupied: skip or rename.
        #[arg(long, value_enum, default_value_t = ClashArg::Skip)]
        on_clash: ClashArg,
        /// Leave later operations that changed the same files out of the plan.
        #[arg(long)]
        no_later: bool,
    },
    /// Remove old history details. Not available yet.
    Prune {
        /// Remove details older than this many days.
        #[arg(long)]
        older_than: Option<u32>,
    },
}

/// Plan subcommands.
#[derive(Debug, Subcommand)]
pub enum PlanCommand {
    /// List saved plans.
    List,
    /// Show one plan and its digest.
    Show {
        /// Plan id. Empty means the latest unfinished plan.
        id: Option<String>,
    },
    /// Reject or reopen changes. Any edit cancels approval.
    Edit {
        /// Plan id. Empty means the latest unfinished plan.
        id: Option<String>,
        /// Sequences to reject.
        #[arg(long = "reject")]
        reject: Vec<i64>,
        /// Sequences to mark waiting again.
        #[arg(long = "reopen")]
        reopen: Vec<i64>,
    },
    /// Approve the exact current plan.
    Approve {
        /// Plan id. Empty means the latest unfinished plan.
        id: Option<String>,
    },
    /// Commit an approved plan. Asks for confirmation unless `--approve-digest` is set.
    Commit {
        /// Plan id. Empty means the latest unfinished plan.
        id: Option<String>,
        /// Digest of the exact plan the caller saw.
        #[arg(long)]
        approve_digest: Option<String>,
    },
    /// Pause a plan. A running commit stops after the current batch.
    Pause {
        /// Plan id. Empty means the latest unfinished plan.
        id: Option<String>,
    },
    /// Resume a paused or interrupted plan.
    Resume {
        /// Plan id. Empty means the latest unfinished plan.
        id: Option<String>,
        /// Digest of the exact plan the caller saw.
        #[arg(long)]
        approve_digest: Option<String>,
    },
    /// Abandon a plan. Files already changed stay as they are.
    Abandon {
        /// Plan id. Empty means the latest unfinished plan.
        id: Option<String>,
    },
}

/// Breakdown names accepted by `stats --by`.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum StatsByArg {
    /// MIME type.
    Mime,
    /// File class.
    Class,
    /// Origin.
    Origin,
    /// Device.
    Device,
}

impl StatsByArg {
    fn to_by(self) -> StatsBy {
        match self {
            Self::Mime => StatsBy::Mime,
            Self::Class => StatsBy::Class,
            Self::Origin => StatsBy::Origin,
            Self::Device => StatsBy::Device,
        }
    }
}

/// Device class names accepted by `--exclude-class`.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum DeviceClassArg {
    /// Internal disk.
    Internal,
    /// External disk.
    External,
    /// Removable media.
    Removable,
    /// Network mount.
    Network,
    /// Cloud volume.
    Cloud,
    /// Virtual filesystem.
    Virtual,
    /// Optical disc.
    Optical,
}

impl DeviceClassArg {
    fn to_class(self) -> DeviceClass {
        match self {
            Self::Internal => DeviceClass::Internal,
            Self::External => DeviceClass::External,
            Self::Removable => DeviceClass::Removable,
            Self::Network => DeviceClass::Network,
            Self::Cloud => DeviceClass::Cloud,
            Self::Virtual => DeviceClass::Virtual,
            Self::Optical => DeviceClass::Optical,
        }
    }
}

/// Archive recursion names accepted by `--archives`.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ArchivesArg {
    /// Do not look inside archives.
    Off,
    /// User archives only. Extraction lands in a later pull request.
    User,
    /// Every archive. Extraction lands in a later pull request.
    All,
}

impl ArchivesArg {
    fn to_recurse(self) -> RecurseArchives {
        match self {
            Self::Off => RecurseArchives::Off,
            Self::User => RecurseArchives::UserContent,
            Self::All => RecurseArchives::All,
        }
    }
}

/// Outcome of one CLI run.
#[derive(Debug)]
pub struct CliOutcome {
    /// Process exit code.
    pub code: u8,
}

impl Cli {
    /// Run the selected front end.
    ///
    /// With no subcommand the tool opens the TUI.
    ///
    /// # Errors
    ///
    /// Returns an error message when startup fails before a command can run.
    pub fn run(&self) -> Result<CliOutcome, String> {
        let data_dir = match DataDir::open() {
            Ok(dir) => Some(dir),
            Err(error) => {
                let language = resolve_language(LanguageChoice {
                    flag: self.lang.as_deref(),
                    config: dataman_model::UiLanguage::Auto,
                    system: None,
                });
                if let Ok(locale) = Locale::load(language) {
                    if matches!(error, dataman_store::DataDirError::NetworkDrive { .. }) {
                        eprintln!("{}", locale.text("error-network-data-folder"));
                    } else {
                        eprintln!(
                            "{}",
                            locale
                                .text_args("error-data-folder", &[("message", error.to_string())])
                        );
                    }
                }
                None
            }
        };
        let config_language = data_dir
            .as_ref()
            .and_then(|dir| match dir.load_config() {
                Ok(Loaded::Current(config)) => Some(config.ui.language),
                _ => None,
            })
            .unwrap_or(dataman_model::UiLanguage::Auto);
        let language = resolve_language(LanguageChoice {
            flag: self.lang.as_deref(),
            config: config_language,
            system: None,
        });
        let locale = Locale::load(language).map_err(|error| error.to_string())?;

        let store = if let Some(dir) = data_dir.as_ref() {
            match Store::open(dir.clone()) {
                Ok(store) => {
                    if matches!(store.catalog_health(), CatalogHealth::Damaged { .. }) {
                        eprintln!("{}", locale.text("error-catalog-damaged"));
                    }
                    let journal = store.journal_health();
                    if journal.changes_blocked {
                        eprintln!("{}", locale.text("error-journal-damaged"));
                    }
                    if store.disk_comparison().is_some() {
                        eprintln!("{}", locale.text("error-journal-compared"));
                    }
                    Some(store)
                }
                Err(error) => {
                    eprintln!(
                        "{}",
                        locale.text_args(
                            "error-journal-unreadable",
                            &[("message", error.to_string())]
                        )
                    );
                    None
                }
            }
        } else {
            None
        };

        let _log = data_dir.as_ref().and_then(|dir| {
            let logs = match dir.load_config() {
                Ok(Loaded::Current(config)) => config.logs,
                _ => LogsConfig::default(),
            };
            match dataman_log::init(dir.logs_path(), &logs) {
                Ok(guard) => {
                    tracing::info!("dataman started");
                    Some(guard)
                }
                Err(error) => {
                    eprintln!("dataman: logs unavailable: {error}");
                    None
                }
            }
        });

        match &self.command {
            None => {
                let Some(store) = store else {
                    return Ok(CliOutcome { code: 1 });
                };
                if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
                    eprintln!("{}", locale.text("tui-needs-terminal"));
                    return Ok(CliOutcome { code: 1 });
                }
                let ui = match data_dir.as_ref().map(|dir| dir.load_config()) {
                    Some(Ok(Loaded::Current(config))) => config.ui,
                    _ => dataman_model::UiConfig::default(),
                };
                let host = crate::tui_host::TuiHost::start(
                    store,
                    Arc::new(RealFs::new()),
                    env!("CARGO_PKG_VERSION").to_string(),
                );
                match dataman_tui::run(
                    dataman_tui::TuiOptions {
                        locale: locale.clone(),
                        ui,
                    },
                    &host,
                ) {
                    Ok(()) => Ok(CliOutcome { code: 0 }),
                    Err(error) => {
                        eprintln!(
                            "{}",
                            locale.text_args("error-tui", &[("message", error.to_string())])
                        );
                        Ok(CliOutcome { code: 1 })
                    }
                }
            }
            Some(Command::Devices) => {
                let Some(store) = store.as_ref() else {
                    return Ok(CliOutcome { code: 1 });
                };
                match list_devices(
                    store,
                    &RealFs::new(),
                    OperationSource::Cli,
                    env!("CARGO_PKG_VERSION"),
                ) {
                    Ok(report) => {
                        if self.json {
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&report)
                                    .unwrap_or_else(|_| "{}".into())
                            );
                        } else {
                            println!(
                                "{}",
                                locale.text_count(
                                    "device-count",
                                    i64::try_from(report.devices.len()).unwrap_or(0)
                                )
                            );
                            for device in &report.devices {
                                println!(
                                    "{}",
                                    locale.text_args(
                                        "device-line",
                                        &[
                                            ("path", device.mount_path.clone()),
                                            ("class", device.class.clone()),
                                            ("fs", device.fs_type.clone()),
                                        ]
                                    )
                                );
                            }
                        }
                        Ok(CliOutcome { code: 0 })
                    }
                    Err(error) => {
                        eprintln!("{}", locale_error(&locale, &error));
                        Ok(CliOutcome {
                            code: error.exit_code(),
                        })
                    }
                }
            }
            Some(Command::Catalog {
                paths,
                exclude,
                exclude_class,
                archives,
                metadata_only,
                live,
                resume,
            }) => {
                if *live {
                    eprintln!("{}", locale.text("error-live-unavailable"));
                    return Ok(CliOutcome { code: 1 });
                }
                let Some(store) = store.as_ref() else {
                    return Ok(CliOutcome { code: 1 });
                };
                if !self.json {
                    eprintln!("{}", locale.text("catalog-listing"));
                }
                let request = CatalogRequest {
                    roots: paths.clone(),
                    exclude_globs: exclude.clone(),
                    exclude_classes: exclude_class.iter().map(|class| class.to_class()).collect(),
                    archives: archives.to_recurse(),
                    metadata_only: *metadata_only,
                    resume: *resume,
                    include_system: true,
                    include_application: true,
                    source: OperationSource::Cli,
                    app_version: env!("CARGO_PKG_VERSION").to_string(),
                };
                let cancel = CancelToken::new();
                match run_catalog(store, Arc::new(RealFs::new()), request, &cancel) {
                    Ok(report) => {
                        if self.json {
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&report)
                                    .unwrap_or_else(|_| "{}".into())
                            );
                        } else {
                            println!(
                                "{}",
                                locale.text_args(
                                    "catalog-finished",
                                    &[
                                        ("files", report.files_seen.to_string()),
                                        ("bytes", report.bytes_seen.to_string()),
                                    ]
                                )
                            );
                        }
                        let code = if report.finished_with_skips { 3 } else { 0 };
                        Ok(CliOutcome { code })
                    }
                    Err(error) => {
                        eprintln!("{}", locale_error(&locale, &error));
                        Ok(CliOutcome {
                            code: error.exit_code(),
                        })
                    }
                }
            }
            Some(Command::Stats { paths, by, top }) => {
                let Some(store) = store.as_ref() else {
                    return Ok(CliOutcome { code: 1 });
                };
                progress(&locale, self.json, "stats-progress");
                match run_stats(
                    store,
                    StatsRequest {
                        paths: paths.clone(),
                        by: by.map(StatsByArg::to_by),
                        top: *top,
                        source: OperationSource::Cli,
                        app_version: env!("CARGO_PKG_VERSION").to_string(),
                    },
                ) {
                    Ok(report) => {
                        if self.json {
                            print_json(&report);
                        } else {
                            print_stats(&locale, &report);
                        }
                        Ok(CliOutcome { code: 0 })
                    }
                    Err(error) => {
                        eprintln!("{}", locale_error(&locale, &error));
                        Ok(CliOutcome {
                            code: error.exit_code(),
                        })
                    }
                }
            }
            Some(Command::Deduplicate {
                paths,
                near,
                types,
                remove,
                use_existing_catalog,
                allow_application,
                delete_all,
                confirm_delete_all,
            }) => {
                let Some(store) = store.as_ref() else {
                    return Ok(CliOutcome { code: 1 });
                };
                progress(&locale, self.json, "dedupe-progress");
                let removal = match remove {
                    Some(RemoveArg::Trash) => DedupeRemoval::Trash,
                    Some(RemoveArg::Delete) => DedupeRemoval::Delete,
                    None => default_removal(store),
                };
                let types = types
                    .as_deref()
                    .unwrap_or("")
                    .split(',')
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(ToOwned::to_owned)
                    .collect();
                match create_dedupe_plan(
                    store,
                    Arc::new(process_fs()),
                    DedupeRequest {
                        paths: paths.clone(),
                        near: *near,
                        types,
                        removal,
                        use_existing_catalog: *use_existing_catalog,
                        allow_application: *allow_application,
                        delete_all: *delete_all,
                        confirm_delete_all: *confirm_delete_all,
                        watch_folders: !self.no_watch,
                        source: OperationSource::Cli,
                        app_version: env!("CARGO_PKG_VERSION").to_string(),
                    },
                ) {
                    Ok(report) => {
                        if self.json {
                            print_json(&report);
                        } else {
                            print_dedupe_plan(&locale, &report);
                        }
                        Ok(CliOutcome { code: 0 })
                    }
                    Err(error) => {
                        eprintln!("{}", locale_error(&locale, &error));
                        Ok(CliOutcome {
                            code: error.exit_code(),
                        })
                    }
                }
            }
            Some(Command::Find {
                query,
                mime,
                larger,
                sensitive,
            }) => {
                let Some(store) = store.as_ref() else {
                    return Ok(CliOutcome { code: 1 });
                };
                let larger_than = match larger.as_deref() {
                    Some(text) => match parse_larger(text) {
                        Ok(value) => Some(value),
                        Err(error) => {
                            eprintln!("{}", locale_error(&locale, &error));
                            return Ok(CliOutcome {
                                code: error.exit_code(),
                            });
                        }
                    },
                    None => None,
                };
                progress(&locale, self.json, "find-progress");
                match run_find(
                    store,
                    FindRequest {
                        query: query.clone(),
                        mime: mime.clone(),
                        larger_than,
                        sensitive: *sensitive,
                        source: OperationSource::Cli,
                        app_version: env!("CARGO_PKG_VERSION").to_string(),
                    },
                ) {
                    Ok(report) => {
                        if self.json {
                            print_json(&report);
                        } else {
                            println!(
                                "{}",
                                locale.text_count(
                                    "find-count",
                                    i64::try_from(report.matches.len()).unwrap_or(0)
                                )
                            );
                            for item in &report.matches {
                                println!(
                                    "{}",
                                    locale.text_args(
                                        "find-line",
                                        &[
                                            ("path", item.path.clone()),
                                            ("bytes", item.size.to_string()),
                                            (
                                                "mime",
                                                item.mime.clone().unwrap_or_else(|| "-".into())
                                            ),
                                        ]
                                    )
                                );
                            }
                        }
                        Ok(CliOutcome { code: 0 })
                    }
                    Err(error) => {
                        eprintln!("{}", locale_error(&locale, &error));
                        Ok(CliOutcome {
                            code: error.exit_code(),
                        })
                    }
                }
            }
            Some(Command::History {
                all,
                command,
                path,
                since,
                action,
            }) => {
                let Some(store) = store.as_ref() else {
                    return Ok(CliOutcome { code: 1 });
                };
                match action {
                    Some(HistoryCommand::Undo {
                        id,
                        group,
                        file,
                        on_clash,
                        no_later,
                    }) => {
                        progress(&locale, self.json, "history-undo-progress");
                        match create_undo_plan(
                            store,
                            &process_fs(),
                            UndoRequest {
                                id: *id,
                                groups: group.clone(),
                                files: file.clone(),
                                on_clash: match on_clash {
                                    ClashArg::Skip => ClashChoice::Skip,
                                    ClashArg::Rename => ClashChoice::Rename,
                                },
                                include_later: !*no_later,
                                watch_folders: !self.no_watch,
                                source: OperationSource::Cli,
                                app_version: env!("CARGO_PKG_VERSION").to_string(),
                            },
                        ) {
                            Ok(report) => {
                                if self.json {
                                    print_json(&report);
                                } else {
                                    print_undo_plan(&locale, &report);
                                }
                                Ok(CliOutcome { code: 0 })
                            }
                            Err(error) => {
                                eprintln!("{}", locale_error(&locale, &error));
                                Ok(CliOutcome {
                                    code: error.exit_code(),
                                })
                            }
                        }
                    }
                    Some(HistoryCommand::Prune { .. }) => {
                        match reject_prune(store, OperationSource::Cli, env!("CARGO_PKG_VERSION")) {
                            Ok(()) => Ok(CliOutcome { code: 1 }),
                            Err(error) => {
                                eprintln!("{}", locale_error(&locale, &error));
                                Ok(CliOutcome {
                                    code: error.exit_code(),
                                })
                            }
                        }
                    }
                    Some(HistoryCommand::Show { id, files, failed }) => {
                        progress(&locale, self.json, "history-progress");
                        match show_history(
                            store,
                            HistoryShowRequest {
                                id: *id,
                                files: *files,
                                failed: *failed,
                                source: OperationSource::Cli,
                                app_version: env!("CARGO_PKG_VERSION").to_string(),
                            },
                        ) {
                            Ok(report) => {
                                if self.json {
                                    print_json(&report);
                                } else {
                                    print_history_show(&locale, &report);
                                }
                                Ok(CliOutcome { code: 0 })
                            }
                            Err(error) => {
                                eprintln!("{}", locale_error(&locale, &error));
                                Ok(CliOutcome {
                                    code: error.exit_code(),
                                })
                            }
                        }
                    }
                    None => {
                        let since_ms = match since.as_deref() {
                            Some(text) => match parse_since(text) {
                                Ok(value) => Some(value),
                                Err(error) => {
                                    eprintln!("{}", locale_error(&locale, &error));
                                    return Ok(CliOutcome {
                                        code: error.exit_code(),
                                    });
                                }
                            },
                            None => None,
                        };
                        progress(&locale, self.json, "history-progress");
                        match list_history(
                            store,
                            HistoryListRequest {
                                all: *all,
                                command: command.clone(),
                                path: path.as_ref().map(|value| value.display().to_string()),
                                since_ms,
                                source: OperationSource::Cli,
                                app_version: env!("CARGO_PKG_VERSION").to_string(),
                            },
                        ) {
                            Ok(report) => {
                                if self.json {
                                    print_json(&report);
                                } else if report.operations.is_empty() {
                                    println!("{}", locale.text("history-empty"));
                                } else {
                                    for line in &report.operations {
                                        println!(
                                            "{}",
                                            locale.text_args(
                                                "history-line",
                                                &[
                                                    ("id", line.id.to_string()),
                                                    ("command", line.command.clone()),
                                                    ("status", line.status.clone()),
                                                    ("when", line.started_ms.to_string()),
                                                ]
                                            )
                                        );
                                    }
                                }
                                Ok(CliOutcome { code: 0 })
                            }
                            Err(error) => {
                                eprintln!("{}", locale_error(&locale, &error));
                                Ok(CliOutcome {
                                    code: error.exit_code(),
                                })
                            }
                        }
                    }
                }
            }
            Some(Command::Plan { action }) => {
                let Some(store) = store.as_ref() else {
                    return Ok(CliOutcome { code: 1 });
                };
                run_plan(self, store, &locale, action)
            }
            Some(Command::Patch { action }) => {
                let Some(store) = store.as_ref() else {
                    return Ok(CliOutcome { code: 1 });
                };
                run_patch(self, store, &locale, action)
            }
            Some(Command::Organize {
                paths,
                scheme,
                into,
                clash,
                provider,
                use_existing_catalog,
                allow_application,
                allow_cross_volume,
            }) => {
                let Some(store) = store.as_ref() else {
                    return Ok(CliOutcome { code: 1 });
                };
                progress(&locale, self.json, "organize-progress");
                let clash_style = match clash.as_deref() {
                    Some(name) => match ClashStyle::parse(name) {
                        Some(style) => Some(style),
                        None => {
                            eprintln!(
                                "{}",
                                locale.text_args("error-bad-clash", &[("value", name.to_string())])
                            );
                            return Ok(CliOutcome { code: 2 });
                        }
                    },
                    None => None,
                };
                match create_organize_plan(
                    store,
                    Arc::new(process_fs()),
                    OrganizeRequest {
                        paths: paths.clone(),
                        scheme: scheme.clone(),
                        into: into.clone(),
                        clash_style,
                        provider: provider.clone(),
                        use_existing_catalog: *use_existing_catalog,
                        allow_application: *allow_application,
                        allow_cross_volume: *allow_cross_volume,
                        watch_folders: !self.no_watch,
                        language: locale.language().as_str().to_string(),
                        source: OperationSource::Cli,
                        app_version: env!("CARGO_PKG_VERSION").to_string(),
                    },
                ) {
                    Ok(report) => {
                        if self.json {
                            print_json(&report);
                        } else {
                            print_organize_plan(&locale, &report);
                        }
                        Ok(CliOutcome { code: 0 })
                    }
                    Err(error) => {
                        eprintln!("{}", locale_error(&locale, &error));
                        Ok(CliOutcome {
                            code: error.exit_code(),
                        })
                    }
                }
            }
            Some(Command::Scheme { action }) => {
                let Some(store) = store.as_ref() else {
                    return Ok(CliOutcome { code: 1 });
                };
                run_scheme(self, store, &locale, action)
            }
        }
    }
}

fn run_plan(
    cli: &Cli,
    store: &Store,
    locale: &Locale,
    action: &PlanCommand,
) -> Result<CliOutcome, String> {
    let version = env!("CARGO_PKG_VERSION").to_string();
    match action {
        PlanCommand::List => {
            progress(locale, cli.json, "plan-progress");
            match list_plans(
                store,
                PlanListRequest {
                    source: OperationSource::Cli,
                    app_version: version,
                },
            ) {
                Ok(report) => {
                    if cli.json {
                        print_json(&report);
                    } else if report.plans.is_empty() {
                        println!("{}", locale.text("plan-empty"));
                    } else {
                        for line in &report.plans {
                            println!(
                                "{}",
                                locale.text_args(
                                    "plan-line",
                                    &[
                                        ("id", line.id.clone()),
                                        ("kind", line.kind.clone()),
                                        ("state", line.state.clone()),
                                        ("changes", line.changes.to_string()),
                                    ]
                                )
                            );
                        }
                    }
                    Ok(CliOutcome { code: 0 })
                }
                Err(error) => plan_error(locale, error),
            }
        }
        PlanCommand::Show { id } => {
            progress(locale, cli.json, "plan-progress");
            match show_plan(
                store,
                PlanShowRequest {
                    id: id.clone(),
                    source: OperationSource::Cli,
                    app_version: version,
                    record: true,
                },
            ) {
                Ok(report) => {
                    print_plan(locale, cli.json, &report);
                    Ok(CliOutcome { code: 0 })
                }
                Err(error) => plan_error(locale, error),
            }
        }
        PlanCommand::Edit { id, reject, reopen } => match edit_plan(
            store,
            PlanEditRequest {
                id: id.clone(),
                reject: reject.clone(),
                reopen: reopen.clone(),
                source: OperationSource::Cli,
                app_version: version,
            },
        ) {
            Ok(report) => {
                print_plan(locale, cli.json, &report);
                Ok(CliOutcome { code: 0 })
            }
            Err(error) => plan_error(locale, error),
        },
        PlanCommand::Approve { id } => match approve_plan(
            store,
            id.as_deref(),
            ApprovalChannel::Cli,
            OperationSource::Cli,
            &version,
        ) {
            Ok(report) => {
                if cli.json {
                    print_json(&report);
                } else {
                    println!(
                        "{}",
                        locale.text_args(
                            "plan-approve-done",
                            &[("id", report.id.clone()), ("digest", report.digest.clone())]
                        )
                    );
                }
                Ok(CliOutcome { code: 0 })
            }
            Err(error) => plan_error(locale, error),
        },
        PlanCommand::Commit { id, approve_digest } => commit_from_cli(
            cli,
            store,
            locale,
            id.clone(),
            approve_digest.clone(),
            false,
        ),
        PlanCommand::Resume { id, approve_digest } => {
            commit_from_cli(cli, store, locale, id.clone(), approve_digest.clone(), true)
        }
        PlanCommand::Pause { id } => {
            match pause_plan(store, id.as_deref(), OperationSource::Cli, &version) {
                Ok(report) => {
                    if !cli.json {
                        println!("{}", locale.text("plan-paused"));
                    }
                    print_plan(locale, cli.json, &report);
                    Ok(CliOutcome { code: 0 })
                }
                Err(error) => plan_error(locale, error),
            }
        }
        PlanCommand::Abandon { id } => {
            match abandon_plan(store, id.as_deref(), OperationSource::Cli, &version) {
                Ok(report) => {
                    if !cli.json {
                        println!("{}", locale.text("plan-abandoned"));
                    }
                    print_plan(locale, cli.json, &report);
                    Ok(CliOutcome { code: 0 })
                }
                Err(error) => plan_error(locale, error),
            }
        }
    }
}

fn run_scheme(
    cli: &Cli,
    store: &Store,
    locale: &Locale,
    action: &SchemeCommand,
) -> Result<CliOutcome, String> {
    let version = env!("CARGO_PKG_VERSION").to_string();
    let language = locale.language().as_str();
    match action {
        SchemeCommand::List => match list_schemes(store, OperationSource::Cli, &version) {
            Ok(report) => {
                if cli.json {
                    print_json(&report);
                } else if report.schemes.is_empty() {
                    println!("{}", locale.text("scheme-empty"));
                } else {
                    for name in &report.schemes {
                        println!(
                            "{}",
                            locale.text_args("scheme-line", &[("name", name.clone())])
                        );
                    }
                }
                Ok(CliOutcome { code: 0 })
            }
            Err(error) => {
                eprintln!("{}", locale_error(locale, &error));
                Ok(CliOutcome {
                    code: error.exit_code(),
                })
            }
        },
        SchemeCommand::Show { name } => match load_scheme(store, name, language) {
            Ok(scheme) => {
                if cli.json {
                    print_json(&scheme);
                } else {
                    println!(
                        "{}",
                        locale.text_args("scheme-show", &[("name", scheme.name.clone())])
                    );
                    for folder in &scheme.folders {
                        println!(
                            "{}",
                            locale.text_args("scheme-folder", &[("name", folder.name.clone())])
                        );
                    }
                }
                Ok(CliOutcome { code: 0 })
            }
            Err(error) => {
                eprintln!("{}", locale_error(locale, &error));
                Ok(CliOutcome {
                    code: error.exit_code(),
                })
            }
        },
        SchemeCommand::New { name } => match new_scheme(store, name) {
            Ok(scheme) => {
                if cli.json {
                    print_json(&scheme);
                } else {
                    println!(
                        "{}",
                        locale.text_args("scheme-created", &[("name", scheme.name.clone())])
                    );
                }
                Ok(CliOutcome { code: 0 })
            }
            Err(error) => {
                eprintln!("{}", locale_error(locale, &error));
                Ok(CliOutcome {
                    code: error.exit_code(),
                })
            }
        },
        SchemeCommand::Validate { name } => match validate_scheme(store, name, language) {
            Ok(()) => {
                if !cli.json {
                    println!(
                        "{}",
                        locale.text_args("scheme-valid", &[("name", name.clone())])
                    );
                } else {
                    print_json(&serde_json::json!({ "name": name, "valid": true }));
                }
                Ok(CliOutcome { code: 0 })
            }
            Err(error) => {
                eprintln!("{}", locale_error(locale, &error));
                Ok(CliOutcome {
                    code: error.exit_code(),
                })
            }
        },
        SchemeCommand::Suggest => {
            eprintln!("{}", locale.text("scheme-suggest-later"));
            Ok(CliOutcome { code: 1 })
        }
    }
}

fn run_patch(
    cli: &Cli,
    store: &Store,
    locale: &Locale,
    action: &PatchCommand,
) -> Result<CliOutcome, String> {
    let version = env!("CARGO_PKG_VERSION").to_string();
    match action {
        PatchCommand::Create {
            original,
            keeper,
            force,
            remove,
        } => {
            let removal = match remove {
                Some(RemoveArg::Trash) => DedupeRemoval::Trash,
                Some(RemoveArg::Delete) => DedupeRemoval::Delete,
                None => default_removal(store),
            };
            match create_patch_plan(
                store,
                Arc::new(process_fs()),
                PatchCreateRequest {
                    original: original.clone(),
                    keeper: keeper.clone(),
                    force: *force,
                    removal,
                    watch_folders: !cli.no_watch,
                    source: OperationSource::Cli,
                    app_version: version,
                },
            ) {
                Ok(report) => {
                    if cli.json {
                        print_json(&report);
                    } else {
                        print_patch_plan(locale, &report);
                    }
                    Ok(CliOutcome { code: 0 })
                }
                Err(error) => {
                    eprintln!("{}", locale_error(locale, &error));
                    Ok(CliOutcome {
                        code: error.exit_code(),
                    })
                }
            }
        }
        PatchCommand::Restore { patch } => match create_restore_plan(
            store,
            Arc::new(process_fs()),
            PatchRestoreRequest {
                patch: patch.clone(),
                watch_folders: !cli.no_watch,
                source: OperationSource::Cli,
                app_version: version,
            },
        ) {
            Ok(report) => {
                if cli.json {
                    print_json(&report);
                } else {
                    print_patch_plan(locale, &report);
                }
                Ok(CliOutcome { code: 0 })
            }
            Err(error) => {
                eprintln!("{}", locale_error(locale, &error));
                Ok(CliOutcome {
                    code: error.exit_code(),
                })
            }
        },
        PatchCommand::Verify { patch } => match verify_patches(
            store,
            &process_fs(),
            patch.as_deref(),
            OperationSource::Cli,
            &version,
        ) {
            Ok(report) => {
                if cli.json {
                    print_json(&report);
                } else {
                    print_patch_verify(locale, &report);
                }
                Ok(CliOutcome {
                    code: if report.failed.is_empty() { 0 } else { 1 },
                })
            }
            Err(error) => {
                eprintln!("{}", locale_error(locale, &error));
                Ok(CliOutcome {
                    code: error.exit_code(),
                })
            }
        },
        PatchCommand::List => match list_patches(store, OperationSource::Cli, &version) {
            Ok(report) => {
                if cli.json {
                    print_json(&report);
                } else {
                    print_patch_list(locale, &report);
                }
                Ok(CliOutcome { code: 0 })
            }
            Err(error) => {
                eprintln!("{}", locale_error(locale, &error));
                Ok(CliOutcome {
                    code: error.exit_code(),
                })
            }
        },
    }
}

fn commit_from_cli(
    cli: &Cli,
    store: &Store,
    locale: &Locale,
    id: Option<String>,
    approve_digest: Option<String>,
    resume: bool,
) -> Result<CliOutcome, String> {
    let version = env!("CARGO_PKG_VERSION").to_string();
    let shown = match show_plan(
        store,
        PlanShowRequest {
            id: id.clone(),
            source: OperationSource::Cli,
            app_version: version.clone(),
            record: true,
        },
    ) {
        Ok(report) => report,
        Err(error) => return plan_error(locale, error),
    };
    let digest = if let Some(digest) = approve_digest {
        digest
    } else if io::stdin().is_terminal() && io::stdout().is_terminal() {
        print_plan(locale, false, &shown);
        eprint!("{}", locale.text("plan-commit-confirm"));
        let _ = io::stderr().flush();
        let mut line = String::new();
        if io::stdin().read_line(&mut line).is_err() || !is_yes(line.trim()) {
            eprintln!("{}", locale.text("error-needs-approval"));
            return Ok(CliOutcome { code: 5 });
        }
        if !shown.approved {
            match approve_plan(
                store,
                Some(&shown.id),
                ApprovalChannel::Cli,
                OperationSource::Cli,
                &version,
            ) {
                Ok(report) => report.digest,
                Err(error) => return plan_error(locale, error),
            }
        } else {
            shown.digest.clone()
        }
    } else {
        eprintln!("{}", locale.text("error-needs-approval"));
        return Ok(CliOutcome { code: 5 });
    };
    if digest == shown.digest
        && !shown.approved
        && let Err(error) = approve_plan(
            store,
            Some(&shown.id),
            ApprovalChannel::Cli,
            OperationSource::Cli,
            &version,
        )
    {
        return plan_error(locale, error);
    }
    let request = CommitRequest {
        id: Some(shown.id.clone()),
        approve_digest: Some(digest),
        no_watch: cli.no_watch,
        resume,
        source: OperationSource::Cli,
        app_version: version,
    };
    let control = CommitControl::new();
    let fs = Arc::new(process_fs());
    let result = if resume {
        resume_plan(store, fs, request, &control)
    } else {
        commit_plan(store, fs, request, &control)
    };
    match result {
        Ok(report) => {
            if cli.json {
                print_json(&report);
            } else {
                println!(
                    "{}",
                    locale.text_args(
                        "plan-commit-done",
                        &[
                            ("id", report.id.clone()),
                            ("changed", report.files_changed.to_string()),
                            ("skipped", report.files_skipped.to_string()),
                            ("state", report.state.clone()),
                        ]
                    )
                );
            }
            let code = if report.needs_attention > 0 {
                4
            } else if report.files_skipped > 0 {
                3
            } else {
                0
            };
            Ok(CliOutcome { code })
        }
        Err(error) => plan_error(locale, error),
    }
}

fn print_plan(locale: &Locale, json: bool, report: &dataman_engine::PlanShowReport) {
    if json {
        print_json(report);
        return;
    }
    println!(
        "{}",
        locale.text_args(
            "plan-show-header",
            &[
                ("id", report.id.clone()),
                ("kind", report.kind.clone()),
                ("state", report.state.clone()),
            ]
        )
    );
    println!(
        "{}",
        locale.text_args("plan-show-digest", &[("digest", report.digest.clone())])
    );
    println!(
        "{}",
        locale.text_args(
            "plan-show-approved",
            &[(
                "approved",
                if report.approved {
                    locale.text("yes")
                } else {
                    locale.text("no")
                }
            )]
        )
    );
    for change in &report.changes {
        println!(
            "{}",
            locale.text_args(
                "plan-change-line",
                &[
                    ("sequence", change.sequence.to_string()),
                    ("kind", change.kind.clone()),
                    ("approval", change.approval.clone()),
                    ("state", change.state.clone()),
                    (
                        "path",
                        change
                            .new_path
                            .clone()
                            .or_else(|| change.old_path.clone())
                            .unwrap_or_default()
                    ),
                ]
            )
        );
    }
}

fn plan_error(locale: &Locale, error: EngineError) -> Result<CliOutcome, String> {
    eprintln!("{}", locale_error(locale, &error));
    Ok(CliOutcome {
        code: error.exit_code(),
    })
}

fn locale_error(locale: &Locale, error: &EngineError) -> String {
    match error {
        EngineError::LiveUnavailable => locale.text("error-live-unavailable"),
        EngineError::NothingToResume => locale.text("error-nothing-to-resume"),
        EngineError::CatalogBusy => locale.text("error-catalog-busy"),
        EngineError::Interrupted => locale.text("catalog-interrupted"),
        EngineError::CatalogDamaged => locale.text("error-catalog-damaged"),
        EngineError::UndoUnavailable => locale.text("error-undo-unavailable"),
        EngineError::DetailsRemoved { id } => {
            locale.text_args("error-details-removed", &[("id", id.to_string())])
        }
        EngineError::NothingToUndo { id } => {
            locale.text_args("error-nothing-to-undo", &[("id", id.to_string())])
        }
        EngineError::PruneUnavailable => locale.text("error-prune-unavailable"),
        EngineError::NearUnavailable => locale.text("error-near-unavailable"),
        EngineError::DeleteAllNeedsConfirm => locale.text("error-delete-all-confirm"),
        EngineError::HistoryMissing { id } => {
            locale.text_args("error-history-missing", &[("id", id.to_string())])
        }
        EngineError::BadSize { value } => {
            locale.text_args("error-bad-size", &[("value", value.clone())])
        }
        EngineError::BadDate { value } => {
            locale.text_args("error-bad-date", &[("value", value.clone())])
        }
        EngineError::BadCommand { name } => {
            locale.text_args("error-bad-command", &[("name", name.clone())])
        }
        EngineError::CommitBusy => locale.text("error-commit-busy"),
        EngineError::PlanMissing { id } => {
            locale.text_args("error-plan-missing", &[("id", id.clone())])
        }
        EngineError::PlanState { id, state } => locale.text_args(
            "error-plan-state",
            &[("id", id.clone()), ("state", state.clone())],
        ),
        EngineError::NeedsApproval { .. } => locale.text("error-needs-approval"),
        EngineError::DigestMismatch => locale.text("error-digest-mismatch"),
        EngineError::NeedsAttention { id } => {
            locale.text_args("error-needs-attention", &[("id", id.clone())])
        }
        EngineError::ChangesBlocked => locale.text("error-changes-blocked"),
        EngineError::Safety { message } => {
            locale.text_args("error-safety", &[("message", message.clone())])
        }
        EngineError::Paused => locale.text("error-paused"),
        other => locale.text_args("error-generic", &[("message", other.to_string())]),
    }
}

fn progress(locale: &Locale, json: bool, id: &str) {
    let _ = json;
    eprintln!("{}", locale.text(id));
}

fn print_json(value: &impl serde::Serialize) {
    println!(
        "{}",
        serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".into())
    );
}

fn color_enabled() -> bool {
    std::env::var_os("NO_COLOR").is_none()
}

fn print_stats(locale: &Locale, report: &dataman_engine::StatsReport) {
    let _ = color_enabled();
    println!(
        "{}",
        locale.text_args(
            "stats-totals",
            &[
                ("files", report.files.to_string()),
                ("bytes", report.bytes.to_string()),
                ("allocated", report.allocated.to_string()),
            ]
        )
    );
    let buckets = match report.by.as_deref() {
        Some("class") => &report.breakdowns.class,
        Some("origin") => &report.breakdowns.origin,
        Some("device") => &report.breakdowns.device,
        _ => &report.breakdowns.mime,
    };
    println!(
        "{}",
        locale.text_args(
            "stats-breakdown",
            &[("by", report.by.clone().unwrap_or_else(|| "mime".into()))]
        )
    );
    for bucket in buckets {
        println!(
            "{}",
            locale.text_args(
                "stats-breakdown-line",
                &[
                    ("name", bucket.name.clone()),
                    ("files", bucket.files.to_string()),
                    ("bytes", bucket.bytes.to_string()),
                ]
            )
        );
    }
    println!("{}", locale.text("stats-largest-files"));
    for item in &report.largest_files {
        println!(
            "{}",
            locale.text_args(
                "stats-largest-line",
                &[
                    ("path", item.path.clone()),
                    ("bytes", item.bytes.to_string())
                ]
            )
        );
    }
    println!("{}", locale.text("stats-largest-folders"));
    for item in &report.largest_folders {
        println!(
            "{}",
            locale.text_args(
                "stats-largest-line",
                &[
                    ("path", item.path.clone()),
                    ("bytes", item.bytes.to_string())
                ]
            )
        );
    }
    println!(
        "{}",
        locale.text_args(
            "stats-duplicates",
            &[("bytes", report.duplicate_savings_bytes.to_string())]
        )
    );
    println!(
        "{}",
        locale.text_args(
            "stats-near-duplicates",
            &[("bytes", report.near_duplicate_savings_bytes.to_string())]
        )
    );
    println!(
        "{}",
        locale.text_args(
            "stats-compression",
            &[("bytes", report.compression_savings_bytes.to_string())]
        )
    );
    println!(
        "{}",
        locale.text_args(
            "stats-coverage",
            &[
                ("analyzed", report.coverage.analyzed.to_string()),
                ("pending", report.coverage.pending.to_string()),
                ("skipped", report.coverage.skipped.to_string()),
                ("failed", report.coverage.failed.to_string()),
            ]
        )
    );
    println!(
        "{}",
        locale.text_count("stats-errors", report.coverage.issues)
    );
    for error in &report.errors {
        println!(
            "{}",
            locale.text_args(
                "stats-error-line",
                &[
                    ("path", error.path.clone()),
                    ("message", error.message.clone())
                ]
            )
        );
    }
}

fn print_history_show(locale: &Locale, report: &dataman_engine::HistoryShowReport) {
    println!(
        "{}",
        locale.text_args(
            "history-show-header",
            &[
                ("id", report.id.to_string()),
                ("command", report.command.clone())
            ]
        )
    );
    println!(
        "{}",
        locale.text_args("history-show-status", &[("status", report.status.clone())])
    );
    println!(
        "{}",
        locale.text_args(
            "history-show-when",
            &[("when", report.started_ms.to_string())]
        )
    );
    println!(
        "{}",
        locale.text_args(
            "history-show-settings",
            &[("settings", report.settings_json.clone())]
        )
    );
    println!(
        "{}",
        locale.text_args(
            "history-show-totals",
            &[
                ("seen", report.files_seen.to_string()),
                ("changed", report.files_changed.to_string()),
                ("skipped", report.files_skipped.to_string()),
                ("failed", report.files_failed.to_string()),
            ]
        )
    );
    if let Some(message) = &report.error_message {
        println!(
            "{}",
            locale.text_args("history-show-error", &[("message", message.clone())])
        );
    }
    if report.details_removed {
        println!("{}", locale.text("history-details-removed"));
    }
    println!(
        "{}",
        locale.text_args(
            "history-show-undone",
            &[
                ("undone", report.files_undone.to_string()),
                ("undoable", report.files_undoable.to_string()),
            ]
        )
    );
    for warning in &report.warnings {
        println!(
            "{}",
            locale.text_args("patch-clone-warning", &[("detail", warning.clone())])
        );
    }
    for file in &report.files {
        println!(
            "{}",
            locale.text_args(
                "history-file-line",
                &[
                    ("kind", file.kind.clone()),
                    (
                        "path",
                        file.new_path
                            .clone()
                            .or_else(|| file.old_path.clone())
                            .unwrap_or_default()
                    ),
                    ("state", file.state.clone()),
                ]
            )
        );
    }
}

fn print_dedupe_plan(locale: &Locale, report: &dataman_engine::DedupePlanReport) {
    println!(
        "{}",
        locale.text_args(
            "dedupe-plan",
            &[
                ("id", report.plan.id.clone()),
                ("digest", report.plan.digest.clone()),
            ]
        )
    );
    println!(
        "{}",
        locale.text_args(
            "dedupe-totals",
            &[
                ("sets", report.sets.len().to_string()),
                ("removals", report.removals.to_string()),
                ("bytes", report.bytes_freed.to_string()),
            ]
        )
    );
    for set in &report.sets {
        println!(
            "{}",
            locale.text_args(
                "dedupe-set",
                &[
                    ("title", set.title.clone()),
                    ("copies", set.copies.to_string()),
                    ("bytes", set.size.to_string()),
                    ("reason", locale.text(&set.reason)),
                ]
            )
        );
        for name in &set.names {
            let action = if name.keep {
                locale.text("dedupe-keep")
            } else {
                locale.text("dedupe-remove")
            };
            println!(
                "{}",
                locale.text_args(
                    "dedupe-name",
                    &[("action", action), ("path", name.path.clone())]
                )
            );
        }
        if let Some(saving) = set.patch_saving_bytes {
            println!(
                "{}",
                locale.text_args("dedupe-patch-saving", &[("bytes", saving.to_string())])
            );
        }
        for line in &set.preview {
            println!(
                "{}",
                locale.text_args("dedupe-preview", &[("line", line.clone())])
            );
        }
    }
    if !report.empty_files.is_empty() {
        println!(
            "{}",
            locale.text_args(
                "dedupe-empty",
                &[("count", report.empty_files.len().to_string())]
            )
        );
    }
    println!("{}", locale.text("dedupe-approve-hint"));
}

fn print_organize_plan(locale: &Locale, report: &dataman_engine::OrganizePlanReport) {
    println!(
        "{}",
        locale.text_args(
            "organize-plan",
            &[
                ("id", report.plan.id.clone()),
                ("digest", report.plan.digest.clone()),
            ]
        )
    );
    println!(
        "{}",
        locale.text_args(
            "organize-totals",
            &[
                ("moves", report.moves.len().to_string()),
                ("left", report.left.len().to_string()),
            ]
        )
    );
    for item in &report.moves {
        println!(
            "{}",
            locale.text_args(
                "organize-move",
                &[
                    ("from", item.from.clone()),
                    ("to", item.to.clone()),
                    (
                        "renamed",
                        if item.renamed {
                            locale.text("yes")
                        } else {
                            locale.text("no")
                        }
                    ),
                ]
            )
        );
    }
    for unit in &report.units {
        println!(
            "{}",
            locale.text_args("organize-unit", &[("path", unit.clone())])
        );
    }
    for path in &report.left {
        println!(
            "{}",
            locale.text_args("organize-left", &[("path", path.clone())])
        );
    }
    for warning in &report.warnings {
        println!(
            "{}",
            locale.text_args("organize-warning", &[("message", warning.clone())])
        );
    }
    for link in &report.broken_symlinks {
        println!(
            "{}",
            locale.text_args("organize-symlink", &[("path", link.clone())])
        );
    }
    if report.needs_cross_volume {
        println!("{}", locale.text("organize-cross-volume"));
    }
    println!("{}", locale.text("organize-approve-hint"));
}

fn print_patch_plan(locale: &Locale, report: &dataman_engine::PatchPlanReport) {
    println!(
        "{}",
        locale.text_args(
            "patch-plan",
            &[
                ("id", report.plan.id.clone()),
                ("digest", report.plan.digest.clone()),
            ]
        )
    );
    println!(
        "{}",
        locale.text_args(
            "patch-saving",
            &[
                ("original", report.original.clone()),
                ("keeper", report.keeper.clone()),
                ("patch", report.patch.clone()),
                ("saving", report.saving_bytes.to_string()),
                ("patch_bytes", report.patch_bytes.to_string()),
            ]
        )
    );
    if let Some(warning) = &report.warning {
        println!("{}", locale.text("patch-clone-warning-plain"));
        let _ = warning;
    }
    println!("{}", locale.text("dedupe-approve-hint"));
}

fn print_patch_list(locale: &Locale, report: &dataman_engine::PatchListReport) {
    if report.patches.is_empty() {
        println!("{}", locale.text("patch-list-empty"));
        return;
    }
    for item in &report.patches {
        println!(
            "{}",
            locale.text_args(
                "patch-list-line",
                &[
                    ("patch", item.patch.clone()),
                    ("keeper", item.keeper.clone()),
                ]
            )
        );
        if item.warning.is_some() {
            println!("{}", locale.text("patch-clone-warning-plain"));
        }
    }
}

fn print_patch_verify(locale: &Locale, report: &dataman_engine::PatchVerifyReport) {
    for path in &report.ok {
        println!(
            "{}",
            locale.text_args("patch-verify-ok", &[("path", path.clone())])
        );
    }
    for path in &report.failed {
        println!(
            "{}",
            locale.text_args("patch-verify-failed", &[("path", path.clone())])
        );
    }
    for warning in &report.warnings {
        println!(
            "{}",
            locale.text_args("patch-clone-warning", &[("detail", warning.clone())])
        );
    }
}

fn print_undo_plan(locale: &Locale, report: &dataman_engine::UndoPlanReport) {
    println!(
        "{}",
        locale.text_args(
            "history-undo-plan",
            &[
                ("id", report.plan.id.clone()),
                ("digest", report.plan.digest.clone()),
            ]
        )
    );
    println!(
        "{}",
        locale.text_args(
            "history-undo-ready",
            &[
                ("ready", report.ready.to_string()),
                ("choice", report.needs_choice.to_string()),
                ("blocked", report.not_possible.to_string()),
            ]
        )
    );
    for item in &report.items {
        println!(
            "{}",
            locale.text_args(
                "history-undo-item",
                &[
                    ("path", item.path.clone()),
                    ("readiness", item.readiness.clone()),
                    (
                        "reason",
                        item.reason.clone().unwrap_or_else(|| "-".to_string())
                    ),
                ]
            )
        );
        if item.later {
            println!("{}", locale.text("history-undo-later"));
        }
    }
}

/// File system for commit and resume.
///
/// `DATAMAN_TEST_TRASH` sends trash into that folder so crash tests do not share
/// the Windows Recycle Bin. Normal runs use the operating-system trash.
fn process_fs() -> RealFs {
    match std::env::var_os("DATAMAN_TEST_TRASH") {
        Some(root) if !root.is_empty() => RealFs::with_trash_root(PathBuf::from(root)),
        _ => RealFs::new(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::Cli;
    use clap::CommandFactory;

    #[test]
    fn command_factory_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn version_flag_is_present() {
        let command = Cli::command();
        let version = command
            .get_version()
            .expect("dataman must expose a package version");
        assert_eq!(version, env!("CARGO_PKG_VERSION"));
    }
}
