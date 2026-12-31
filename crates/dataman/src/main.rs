//! `dataman` binary: parse arguments and dispatch to a front end.
//!
//! `--version` and `--help` stay in English. `--lang` chooses the language of
//! readable output. Later pull requests add the TUI, CLI commands and MCP
//! server described in `ARCHITECTURE.md`.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::process::ExitCode;

use clap::Parser;
use dataman::cli::Cli;

/// Parse arguments and run the selected front end.
fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("dataman: {error}");
            ExitCode::from(1)
        }
    }
}
