//! Command-line interface for the `dataman` binary.

use clap::Parser;

/// Top-level arguments for `dataman`.
///
/// `--help`, `--version` and shell completions are not recorded as operations.
#[derive(Debug, Parser)]
#[command(
    name = "dataman",
    version,
    about = "Catalog, deduplicate and organize large sets of files.",
    long_about = "dataman catalogs files, finds duplicates and reorganizes folders.\n\
                  It will run as a TUI by default, as a CLI, or as a local MCP server.\n\
                  This build is the project foundation: only --version and --help are available."
)]
pub struct Cli {}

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
        println!(
            "dataman {} is the project foundation. The TUI, CLI commands and MCP server land in later pull requests.",
            env!("CARGO_PKG_VERSION")
        );
        println!("Run `dataman --help` for usage.");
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
