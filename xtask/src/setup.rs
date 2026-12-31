//! Install the commit hook and the pinned test runner.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::process;
use crate::snapshot;

/// Pinned cargo-nextest version installed by `cargo xtask setup`.
pub const NEXTEST_VERSION: &str = "0.9.155";

/// Install Git hooks and cargo-nextest for this clone.
pub fn run() -> Result<(), String> {
    let root = snapshot::repo_root()?;
    install_hooks(&root)?;
    install_nextest(&root)?;
    fetch_dependencies(&root)?;
    println!("Setup complete. Git will run .githooks/pre-commit on every commit.");
    Ok(())
}

/// Download workspace crates so the offline commit hook can run later.
///
/// The hook itself stays offline. This fetch is the one network step a clean
/// checkout needs before the first commit.
fn fetch_dependencies(root: &Path) -> Result<(), String> {
    println!("Fetching workspace dependencies for the offline commit hook...");
    process::run_inherited(
        root,
        "cargo",
        &["fetch", "--locked"],
        Instant::now() + Duration::from_secs(5 * 60),
        &[],
    )
    .map_err(|error| format!("failed to fetch workspace dependencies: {error}"))
}

fn install_hooks(root: &Path) -> Result<(), String> {
    process::run_inherited(
        root,
        "git",
        &["config", "core.hooksPath", ".githooks"],
        Instant::now() + Duration::from_secs(15),
        &[],
    )
    .map_err(|error| format!("failed to set core.hooksPath: {error}"))?;

    let hook = root.join(".githooks").join("pre-commit");
    if !hook.is_file() {
        return Err(format!("missing hook file {}", hook.display()));
    }
    set_executable(&hook)?;
    Ok(())
}

fn set_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path)
            .map_err(|error| error.to_string())?
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions).map_err(|error| error.to_string())?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn install_nextest(root: &Path) -> Result<(), String> {
    if nextest_matches(root) {
        println!("cargo-nextest {NEXTEST_VERSION} is already installed.");
        return Ok(());
    }

    println!("Installing cargo-nextest {NEXTEST_VERSION}...");
    if download_nextest(root).is_ok() && nextest_matches(root) {
        println!("Installed cargo-nextest {NEXTEST_VERSION}.");
        return Ok(());
    }

    process::run_inherited(
        root,
        "cargo",
        &[
            "install",
            "cargo-nextest",
            "--locked",
            "--version",
            NEXTEST_VERSION,
            "--force",
        ],
        Instant::now() + Duration::from_secs(10 * 60),
        &[],
    )
    .map_err(|error| format!("failed to install cargo-nextest: {error}"))?;

    if nextest_matches(root) {
        Ok(())
    } else {
        Err("cargo-nextest installed but the version check failed".to_string())
    }
}

fn nextest_matches(root: &Path) -> bool {
    match process::run_captured(
        root,
        "cargo",
        &["nextest", "--version"],
        Instant::now() + Duration::from_secs(20),
        &[],
    ) {
        Ok(output) => output.contains(NEXTEST_VERSION),
        Err(_) => false,
    }
}

fn download_nextest(root: &Path) -> Result<(), String> {
    let url = nextest_download_url()?;
    let bin_dir = cargo_bin_dir()?;
    fs::create_dir_all(&bin_dir).map_err(|error| error.to_string())?;
    let archive = root.join("target").join(archive_name()?);
    fs::create_dir_all(root.join("target")).map_err(|error| error.to_string())?;

    process::run_inherited(
        root,
        "curl",
        &[
            "-L",
            "--fail",
            "--silent",
            "--show-error",
            "-o",
            archive
                .to_str()
                .ok_or_else(|| "archive path is not valid UTF-8".to_string())?,
            &url,
        ],
        Instant::now() + Duration::from_secs(120),
        &[],
    )
    .map_err(|error| format!("failed to download cargo-nextest: {error}"))?;

    extract_archive(&archive, &bin_dir)?;
    let _ = fs::remove_file(&archive);
    Ok(())
}

fn nextest_download_url() -> Result<String, String> {
    let os = if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        return Err("unsupported OS for cargo-nextest download".to_string());
    };
    Ok(format!("https://get.nexte.st/{NEXTEST_VERSION}/{os}"))
}

fn archive_name() -> Result<&'static str, String> {
    if cfg!(windows) {
        Ok("cargo-nextest.zip")
    } else {
        Ok("cargo-nextest.tar.gz")
    }
}

fn extract_archive(archive: &Path, bin_dir: &Path) -> Result<(), String> {
    let archive_str = archive
        .to_str()
        .ok_or_else(|| "archive path is not valid UTF-8".to_string())?;
    let bin_str = bin_dir
        .to_str()
        .ok_or_else(|| "bin path is not valid UTF-8".to_string())?;
    if cfg!(windows) {
        process::run_inherited(
            bin_dir,
            "tar",
            &["-xf", archive_str, "-C", bin_str],
            Instant::now() + Duration::from_secs(60),
            &[],
        )
        .map_err(|error| format!("failed to extract cargo-nextest: {error}"))?;
    } else {
        process::run_inherited(
            bin_dir,
            "tar",
            &["-xzf", archive_str, "-C", bin_str],
            Instant::now() + Duration::from_secs(60),
            &[],
        )
        .map_err(|error| format!("failed to extract cargo-nextest: {error}"))?;
    }
    Ok(())
}

fn cargo_bin_dir() -> Result<PathBuf, String> {
    if let Some(home) = process::env_path("CARGO_HOME") {
        return Ok(home.join("bin"));
    }
    let home = env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .ok_or_else(|| "neither HOME nor USERPROFILE is set".to_string())?;
    Ok(PathBuf::from(home).join(".cargo").join("bin"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::{NEXTEST_VERSION, nextest_download_url};

    #[test]
    fn download_url_pins_the_nextest_version() {
        let url = nextest_download_url().expect("supported OS");
        assert!(url.contains(NEXTEST_VERSION));
        assert!(url.starts_with("https://get.nexte.st/"));
    }
}
