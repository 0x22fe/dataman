//! Confirm that the commit hook inspects the staged snapshot and blocks a broken commit.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::hook;
use crate::process;
use crate::setup;
use crate::snapshot;

/// Run the hook self-test in a temporary clone of this repository.
pub fn run() -> Result<(), String> {
    let root = snapshot::repo_root()?;
    setup::run()?;

    let clone = temp_clone_dir()?;
    if clone.exists() {
        fs::remove_dir_all(&clone).map_err(|error| error.to_string())?;
    }
    clone_repo(&root, &clone)?;
    configure_git(&clone)?;
    setup_in(&clone)?;
    // The clone starts with an empty `target/hook-target`. The TUI crates make a
    // cold Windows compile of that directory run past the five-minute hook
    // limit, so fill the same snapshot and target directory the hook uses
    // before the timed runs. The hook still lints, builds and tests.
    warm_hook_target(&clone)?;

    // A clean staged tree must pass.
    hook_in(&clone)?;

    // Unstaged breakage must not fail a commit of a good index.
    let readme = clone.join("README.md");
    let original_readme = fs::read_to_string(&readme).map_err(|error| error.to_string())?;
    fs::write(
        clone.join("crates/dataman/src/main.rs"),
        "this is not valid rust\n",
    )
    .map_err(|error| error.to_string())?;
    fs::write(&readme, format!("{original_readme}\n")).map_err(|error| error.to_string())?;
    git(&clone, &["add", "README.md"])?;
    eprintln!("hook self-test: unstaged breakage is ignored");
    commit_must_succeed(&clone, "hook self-test: unstaged breakage is ignored")?;
    git(&clone, &["reset", "--hard", "HEAD~1"])?;
    fs::write(&readme, original_readme).map_err(|error| error.to_string())?;

    // Staged breakage must block the commit.
    fs::write(
        clone.join("crates/dataman/src/main.rs"),
        "this is not valid rust\n",
    )
    .map_err(|error| error.to_string())?;
    git(&clone, &["add", "crates/dataman/src/main.rs"])?;
    eprintln!("hook self-test: staged breakage must fail");
    commit_must_fail(&clone, "hook self-test: staged breakage must fail")?;

    let _ = fs::remove_dir_all(&clone);
    println!("Hook self-test passed: a broken staged commit is blocked.");
    Ok(())
}

fn temp_clone_dir() -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_millis();
    Ok(std::env::temp_dir().join(format!("dataman-hook-self-test-{stamp}")))
}

fn clone_repo(root: &Path, clone: &Path) -> Result<(), String> {
    let root_str = root
        .to_str()
        .ok_or_else(|| "repository path is not valid UTF-8".to_string())?;
    let clone_str = clone
        .to_str()
        .ok_or_else(|| "clone path is not valid UTF-8".to_string())?;
    process::run_inherited(
        root,
        "git",
        &["clone", "--local", root_str, clone_str],
        Instant::now() + Duration::from_secs(60),
        &[],
    )
    .map_err(|error| format!("failed to clone the repository for the hook self-test: {error}"))
}

fn configure_git(clone: &Path) -> Result<(), String> {
    git(
        clone,
        &["config", "user.email", "hook-test@example.invalid"],
    )?;
    git(clone, &["config", "user.name", "Hook Test"])?;
    git(clone, &["config", "commit.gpgsign", "false"])?;
    Ok(())
}

fn setup_in(clone: &Path) -> Result<(), String> {
    cargo_xtask(clone, &["setup"])
}

fn hook_in(clone: &Path) -> Result<(), String> {
    cargo_xtask(clone, &["hook"])
}

/// Compile the staged snapshot into `target/hook-target` before the timed hook.
///
/// The hook always builds `target/hook-src` into `target/hook-target`. Warming
/// those same paths lets the later five-minute hook run stay incremental.
fn warm_hook_target(clone: &Path) -> Result<(), String> {
    let snapshot = snapshot::sync_index(clone)?;
    let target_dir = snapshot::hook_target_dir(clone);
    fs::create_dir_all(&target_dir).map_err(|error| error.to_string())?;
    let target_dir_str = target_dir
        .to_str()
        .ok_or_else(|| "hook target directory is not valid UTF-8".to_string())?
        .to_string();
    let env = [
        ("CARGO_TARGET_DIR", target_dir_str.as_str()),
        ("CARGO_NET_OFFLINE", "true"),
        ("CARGO_TERM_COLOR", "always"),
    ];
    let deadline = Instant::now() + Duration::from_secs(20 * 60);
    eprintln!(
        "hook self-test: warming {} from {}",
        target_dir.display(),
        snapshot.display()
    );
    warm_step(
        &snapshot,
        "lints",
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
    warm_step(
        &snapshot,
        "build",
        &["build", "--workspace", "--all-targets", "--offline"],
        deadline,
        &env,
    )?;
    // `cargo test --doc` rejects `--no-run`, so compile and run the doc tests
    // here. The timed hook still runs them again.
    warm_step(&snapshot, "doc tests", WARM_DOC_TESTS, deadline, &env)?;
    Ok(())
}

/// Doc-test command used to warm `target/hook-target`.
///
/// Cargo refuses `--no-run` together with `--doc`, so this command runs the
/// tests. The timed hook still runs them again inside the five-minute limit.
const WARM_DOC_TESTS: &[&str] = &["test", "--workspace", "--doc", "--offline"];

fn warm_step(
    dir: &Path,
    label: &str,
    args: &[&str],
    deadline: Instant,
    env: &[(&str, &str)],
) -> Result<(), String> {
    eprintln!("hook self-test: {label}");
    process::run_inherited(dir, "cargo", args, deadline, env)
        .map_err(|error| format!("hook self-test warm {label} failed: {error}"))
}

fn cargo_xtask(clone: &Path, args: &[&str]) -> Result<(), String> {
    let mut command_args = vec!["xtask"];
    command_args.extend_from_slice(args);
    process::run_inherited(
        clone,
        "cargo",
        &command_args,
        Instant::now() + hook::HOOK_TIMEOUT + Duration::from_secs(120),
        &[],
    )
    .map_err(|error| error.to_string())
}

fn git(clone: &Path, args: &[&str]) -> Result<(), String> {
    process::run_inherited(
        clone,
        "git",
        args,
        Instant::now() + Duration::from_secs(30),
        &[],
    )
    .map_err(|error| error.to_string())
}

fn commit_must_succeed(clone: &Path, message: &str) -> Result<(), String> {
    match process::run_captured(
        clone,
        "git",
        &["commit", "-m", message],
        Instant::now() + hook::HOOK_TIMEOUT + Duration::from_secs(60),
        &[],
    ) {
        Ok(_) => Ok(()),
        Err(error) => Err(format!("expected the hook to allow the commit: {error}")),
    }
}

fn commit_must_fail(clone: &Path, message: &str) -> Result<(), String> {
    match process::run_captured(
        clone,
        "git",
        &["commit", "-m", message],
        Instant::now() + hook::HOOK_TIMEOUT + Duration::from_secs(60),
        &[],
    ) {
        Ok(output) => Err(format!(
            "expected the hook to block the broken commit, but it succeeded:\n{output}"
        )),
        Err(_) => {
            println!("Broken staged commit was blocked, as required.");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::WARM_DOC_TESTS;
    use crate::hook::HOOK_TIMEOUT;
    use std::time::Duration;

    #[test]
    fn warm_doc_tests_omit_no_run() {
        assert!(WARM_DOC_TESTS.contains(&"--doc"));
        assert!(!WARM_DOC_TESTS.contains(&"--no-run"));
    }

    #[test]
    fn timed_hook_stays_at_five_minutes() {
        assert_eq!(HOOK_TIMEOUT, Duration::from_secs(300));
    }
}
