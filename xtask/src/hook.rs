//! Commit hook: format, lint, build and test the staged snapshot.

use std::time::{Duration, Instant};

use crate::process;
use crate::setup::NEXTEST_VERSION;
use crate::snapshot::{self, hook_target_dir};

/// Wall-clock limit for the whole hook, including the snapshot export.
pub const HOOK_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Run the commit hook against exactly what is staged.
pub fn run() -> Result<(), String> {
    let deadline = Instant::now() + HOOK_TIMEOUT;
    let root = snapshot::repo_root()?;
    let snapshot = snapshot::sync_index(&root)?;
    let target_dir = hook_target_dir(&root);
    std::fs::create_dir_all(&target_dir).map_err(|error| error.to_string())?;
    let target_dir_str = target_dir
        .to_str()
        .ok_or_else(|| "hook target directory is not valid UTF-8".to_string())?
        .to_string();

    ensure_nextest(&snapshot, deadline)?;

    let env = [
        ("CARGO_TARGET_DIR", target_dir_str.as_str()),
        ("CARGO_NET_OFFLINE", "true"),
        ("CARGO_TERM_COLOR", "always"),
    ];

    eprintln!(
        "pre-commit: checking the staged snapshot in {}",
        snapshot.display()
    );
    run_step(
        &snapshot,
        "format",
        "cargo",
        &["fmt", "--all", "--", "--check"],
        deadline,
        &env,
    )?;
    run_step(
        &snapshot,
        "lints",
        "cargo",
        &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--offline",
            "--",
            "-D",
            "warnings",
        ],
        deadline,
        &env,
    )?;
    run_step(
        &snapshot,
        "build",
        "cargo",
        &["build", "--workspace", "--all-targets", "--offline"],
        deadline,
        &env,
    )?;
    run_step(
        &snapshot,
        "tests",
        "cargo",
        &["nextest", "run", "--workspace", "--offline"],
        deadline,
        &env,
    )?;
    run_step(
        &snapshot,
        "doc tests",
        "cargo",
        &["test", "--workspace", "--doc", "--offline"],
        deadline,
        &env,
    )?;
    eprintln!("pre-commit: staged snapshot passed");
    Ok(())
}

fn run_step(
    dir: &std::path::Path,
    label: &str,
    program: &str,
    args: &[&str],
    deadline: Instant,
    env: &[(&str, &str)],
) -> Result<(), String> {
    eprintln!("pre-commit: {label}");
    process::run_inherited(dir, program, args, deadline, env)
        .map_err(|error| format!("{label} failed: {error}"))
}

fn ensure_nextest(dir: &std::path::Path, deadline: Instant) -> Result<(), String> {
    match process::run_captured(dir, "cargo", &["nextest", "--version"], deadline, &[]) {
        Ok(output) if output.contains(NEXTEST_VERSION) => Ok(()),
        Ok(output) => Err(format!(
            "cargo-nextest {NEXTEST_VERSION} is required, found {}. Run `cargo xtask setup`.",
            output.trim()
        )),
        Err(_) => Err(
            "cargo-nextest is not installed. Run `cargo xtask setup` once in this clone."
                .to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::env;

    #[test]
    fn hook_timeout_is_five_minutes() {
        assert_eq!(super::HOOK_TIMEOUT, std::time::Duration::from_secs(300));
    }

    #[test]
    fn cargo_is_available_in_this_environment() {
        assert!(env::var_os("CARGO").is_some());
    }
}
