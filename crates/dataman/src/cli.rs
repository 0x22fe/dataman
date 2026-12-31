//! Command-line interface for the `dataman` binary.

use clap::Parser;
use dataman_locale::{LanguageChoice, Locale, resolve_language};
use dataman_model::LogsConfig;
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
                  This build writes logs and ships English, French and Spanish text.\n\
                  The TUI, CLI commands and MCP server land in later pull requests."
)]
pub struct Cli {
    /// Interface language: en, fr or es. Regional tags such as fr-CA use French.
    #[arg(long, global = true)]
    pub lang: Option<String>,
}

impl Cli {
    /// Run the selected front end.
    ///
    /// With no subcommand the finished tool opens the TUI. Until that exists,
    /// this build reports that the interactive interface is not available yet.
    ///
    /// # Errors
    ///
    /// Returns an error message when a later front end fails to start.
    pub fn run(&self) -> Result<(), String> {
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

        if let Some(dir) = data_dir.as_ref() {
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
                }
                Err(error) => {
                    eprintln!(
                        "{}",
                        locale.text_args(
                            "error-journal-unreadable",
                            &[("message", error.to_string())]
                        )
                    );
                }
            }
        }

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

        println!(
            "{}",
            locale.text_args(
                "foundation-ready",
                &[("version", env!("CARGO_PKG_VERSION").to_string())]
            )
        );
        println!("{}", locale.text("foundation-help"));
        Ok(())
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
