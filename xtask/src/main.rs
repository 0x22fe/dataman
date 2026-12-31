//! Developer tasks for the dataman workspace.
//!
//! Invoke through the Cargo alias: `cargo xtask <command>`.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod checks;
mod hook;
mod process;
mod setup;
mod snapshot;
mod verify_hook;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Developer tasks for dataman.
#[derive(Debug, Parser)]
#[command(name = "xtask", about = "Developer tasks for the dataman workspace")]
struct Args {
    /// Task to run.
    #[command(subcommand)]
    command: Command,
}

/// Supported `cargo xtask` commands.
#[derive(Debug, Subcommand)]
enum Command {
    /// Install the commit hook and the pinned test runner.
    Setup,
    /// Run the commit hook against the staged snapshot.
    Hook,
    /// Run repository checks that CI requires on every pull request.
    Check {
        /// Git revision to compare against for the architecture-doc check.
        #[arg(long)]
        base: Option<String>,
    },
    /// Confirm that the commit hook blocks a broken staged commit.
    VerifyHook,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let result = match args.command {
        Command::Setup => setup::run(),
        Command::Hook => hook::run(),
        Command::Check { base } => checks::run(base.as_deref()),
        Command::VerifyHook => verify_hook::run(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error}");
            ExitCode::from(1)
        }
    }
}
