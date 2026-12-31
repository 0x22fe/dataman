//! Command-line interface for the `dataman` binary.

use std::path::PathBuf;
use std::sync::Arc;

use clap::{Parser, Subcommand, ValueEnum};
use dataman_engine::{CancelToken, CatalogRequest, EngineError, list_devices, run_catalog};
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
                  This build catalogs files and lists devices. The TUI and MCP server land later."
)]
pub struct Cli {
    /// Interface language: en, fr or es. Regional tags such as fr-CA use French.
    #[arg(long, global = true)]
    pub lang: Option<String>,
    /// Write JSON to stdout. JSON stays in English.
    #[arg(long, global = true)]
    pub json: bool,
    /// Command to run. With no command this build prints a foundation message.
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
    /// With no subcommand the finished tool opens the TUI. Until that exists,
    /// this build reports that the interactive interface is not available yet.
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
                println!(
                    "{}",
                    locale.text_args(
                        "foundation-ready",
                        &[("version", env!("CARGO_PKG_VERSION").to_string())]
                    )
                );
                println!("{}", locale.text("foundation-help"));
                Ok(CliOutcome { code: 0 })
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
        other => locale.text_args("error-generic", &[("message", other.to_string())]),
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
