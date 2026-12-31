//! `dataman` binary: parse arguments and dispatch to a front end.
//!
//! `--version` and `--help` stay in English. `--lang` chooses the language of
//! readable output. This build runs `catalog`, `devices`, `stats`, `find` and
//! read-only `history`. With no command it opens the TUI. Later pull requests
//! add the other CLI commands and the MCP server.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::process::ExitCode;

use clap::Parser;
use dataman::cli::Cli;

/// Parse arguments and run the selected front end.
fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.run() {
        Ok(outcome) => ExitCode::from(outcome.code),
        Err(error) => {
            eprintln!("dataman: {error}");
            ExitCode::from(1)
        }
    }
}
