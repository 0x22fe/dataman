//! Export the Git index into a reusable folder under `target/`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::process;

/// Folder name under `target/` that holds the staged snapshot.
pub const SNAPSHOT_DIR: &str = "hook-src";
/// Folder name under `target/` used as `CARGO_TARGET_DIR` for hook builds.
pub const HOOK_TARGET_DIR: &str = "hook-target";

/// Locate the repository root from the current directory.
pub fn repo_root() -> Result<PathBuf, String> {
    let output = process::run_captured(
        Path::new("."),
        "git",
        &["rev-parse", "--show-toplevel"],
        Instant::now() + Duration::from_secs(30),
        &[],
    )
    .map_err(|error| error.to_string())?;
    let root = output.trim();
    if root.is_empty() {
        return Err("git rev-parse --show-toplevel returned an empty path".to_string());
    }
    Ok(PathBuf::from(root))
}

/// Synchronize `target/hook-src` with the current Git index.
///
/// Only files that differ are rewritten, so later builds stay incremental.
pub fn sync_index(root: &Path) -> Result<PathBuf, String> {
    let snapshot = root.join("target").join(SNAPSHOT_DIR);
    fs::create_dir_all(&snapshot).map_err(|error| error.to_string())?;

    let prefix = snapshot_prefix(&snapshot)?;
    process::run_inherited(
        root,
        "git",
        &["checkout-index", "-a", "-f", "--prefix", &prefix],
        Instant::now() + Duration::from_secs(60),
        &[],
    )
    .map_err(|error| format!("failed to export the Git index: {error}"))?;

    let indexed = indexed_files(root)?;
    remove_extraneous(&snapshot, &snapshot, &indexed)?;
    Ok(snapshot)
}

fn snapshot_prefix(snapshot: &Path) -> Result<String, String> {
    let mut prefix = snapshot
        .to_str()
        .ok_or_else(|| "snapshot path is not valid UTF-8".to_string())?
        .replace('\\', "/");
    if !prefix.ends_with('/') {
        prefix.push('/');
    }
    Ok(prefix)
}

fn indexed_files(root: &Path) -> Result<HashSet<PathBuf>, String> {
    let output = process::run_captured(
        root,
        "git",
        &["ls-files", "-z"],
        Instant::now() + Duration::from_secs(30),
        &[],
    )
    .map_err(|error| error.to_string())?;
    let mut files = HashSet::new();
    for entry in output.split('\0') {
        if !entry.is_empty() {
            files.insert(PathBuf::from(entry));
        }
    }
    Ok(files)
}

fn remove_extraneous(
    snapshot_root: &Path,
    current: &Path,
    indexed: &HashSet<PathBuf>,
) -> Result<(), String> {
    let entries = fs::read_dir(current).map_err(|error| error.to_string())?;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        let relative = path
            .strip_prefix(snapshot_root)
            .map_err(|error| error.to_string())?;
        let file_type = entry.file_type().map_err(|error| error.to_string())?;
        if file_type.is_dir() {
            remove_extraneous(snapshot_root, &path, indexed)?;
            if fs::read_dir(&path)
                .map_err(|error| error.to_string())?
                .next()
                .is_none()
            {
                fs::remove_dir(&path).map_err(|error| error.to_string())?;
            }
        } else if !indexed.contains(relative) {
            fs::remove_file(&path).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

/// Absolute path of the isolated Cargo target directory used by the hook.
pub fn hook_target_dir(root: &Path) -> PathBuf {
    root.join("target").join(HOOK_TARGET_DIR)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::snapshot_prefix;
    use std::path::Path;

    #[test]
    fn prefix_uses_forward_slashes_and_trailing_slash() {
        let prefix = snapshot_prefix(Path::new("target/hook-src")).expect("utf-8 path");
        assert!(prefix.ends_with('/'));
        assert!(!prefix.contains('\\'));
    }
}
