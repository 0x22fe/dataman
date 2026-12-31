//! Command-line interface for the `dataman` binary.

use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::Arc;

use clap::{Parser, Subcommand, ValueEnum};
use dataman_engine::{
    CancelToken, CatalogRequest, EngineError, FindRequest, HistoryListRequest, HistoryShowRequest,
    StatsBy, StatsRequest, list_devices, list_history, parse_larger, parse_since, reject_prune,
    reject_undo, run_catalog, run_find, run_stats, show_history,
};
use dataman_locale::{LanguageChoice, Locale, resolve_language};
use dataman_model::{DeviceClass, LogsConfig, OperationSource, RecurseArchives};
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
                  shows stats, finds files and lists history. The MCP server lands later."
)]
pub struct Cli {
    /// Interface language: en, fr or es. Regional tags such as fr-CA use French.
    #[arg(long, global = true)]
    pub lang: Option<String>,
    /// Write JSON to stdout. JSON stays in English.
    #[arg(long, global = true)]
    pub json: bool,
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
    /// Undo an operation. Not available yet.
    Undo {
        /// Operation number.
        id: i64,
        /// Groups to undo.
        #[arg(long = "group")]
        group: Vec<i64>,
        /// Files to undo.
        #[arg(long = "file")]
        file: Vec<PathBuf>,
    },
    /// Remove old history details. Not available yet.
    Prune {
        /// Remove details older than this many days.
        #[arg(long)]
        older_than: Option<u32>,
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
                    Some(HistoryCommand::Undo { .. }) => {
                        match reject_undo(store, OperationSource::Cli, env!("CARGO_PKG_VERSION")) {
                            Ok(()) => Ok(CliOutcome { code: 1 }),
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
        }
    }
}

fn locale_error(locale: &Locale, error: &EngineError) -> String {
    match error {
        EngineError::LiveUnavailable => locale.text("error-live-unavailable"),
        EngineError::NothingToResume => locale.text("error-nothing-to-resume"),
        EngineError::CatalogBusy => locale.text("error-catalog-busy"),
        EngineError::Interrupted => locale.text("catalog-interrupted"),
        EngineError::CatalogDamaged => locale.text("error-catalog-damaged"),
        EngineError::UndoUnavailable => locale.text("error-undo-unavailable"),
        EngineError::PruneUnavailable => locale.text("error-prune-unavailable"),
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
