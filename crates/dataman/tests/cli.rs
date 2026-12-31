//! Integration tests for the `dataman` binary.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Path to the `dataman` binary built for this test crate.
fn dataman() -> Command {
    Command::new(env!("CARGO_BIN_EXE_dataman"))
}

fn isolated_data_home() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("dataman-cli-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn with_data_home(command: &mut Command, home: &PathBuf) {
    command.env("XDG_DATA_HOME", home);
    command.env("HOME", home);
    command.env("LOCALAPPDATA", home);
}

/// Data folder the child process will open for this isolated home.
///
/// Linux uses `$XDG_DATA_HOME/dataman`. macOS uses
/// `$HOME/Library/Application Support/dataman`. Windows uses
/// `%LOCALAPPDATA%\dataman`.
fn expected_data_dir(home: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home.join("Library")
            .join("Application Support")
            .join("dataman")
    }
    #[cfg(not(target_os = "macos"))]
    {
        home.join("dataman")
    }
}

#[test]
fn version_flag_prints_name_and_package_version() {
    let output = dataman()
        .arg("--version")
        .output()
        .expect("failed to run dataman --version");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("dataman"),
        "expected the binary name in --version output, got {stdout:?}"
    );
    assert!(
        stdout.contains(env!("CARGO_PKG_VERSION")),
        "expected the package version in --version output, got {stdout:?}"
    );
}

#[test]
fn help_flag_succeeds_in_english() {
    let output = dataman()
        .args(["--lang", "fr", "--help"])
        .output()
        .expect("failed to run dataman --help");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Usage:"));
    assert!(stdout.contains("--version"));
}

#[test]
fn unknown_flag_is_usage_error() {
    let output = dataman()
        .arg("--definitely-not-a-flag")
        .output()
        .expect("failed to run dataman with an unknown flag");
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn startup_creates_catalog_and_journal() {
    let home = isolated_data_home();
    let mut command = dataman();
    with_data_home(&mut command, &home);
    let output = command.output().expect("failed to run dataman");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let data = expected_data_dir(&home);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.is_empty(),
        "startup wrote to stderr, so the databases may not have opened: {stderr}"
    );
    assert!(
        data.join("catalog.db").is_file(),
        "catalog.db was not created at {}: {stderr}",
        data.display()
    );
    assert!(
        data.join("journal.db").is_file(),
        "journal.db was not created at {}: {stderr}",
        data.display()
    );
}

#[test]
fn french_flag_translates_the_foundation_message() {
    let home = isolated_data_home();
    let mut command = dataman();
    with_data_home(&mut command, &home);
    let output = command
        .args(["--lang", "fr"])
        .output()
        .expect("failed to run dataman --lang fr");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Exécutez"),
        "expected French help hint, got {stdout:?}"
    );
}

#[test]
fn spanish_flag_translates_the_foundation_message() {
    let home = isolated_data_home();
    let mut command = dataman();
    with_data_home(&mut command, &home);
    let output = command
        .args(["--lang", "es"])
        .output()
        .expect("failed to run dataman --lang es");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Ejecute"),
        "expected Spanish help hint, got {stdout:?}"
    );
}
