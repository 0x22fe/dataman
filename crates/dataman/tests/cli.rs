//! Integration tests for the `dataman` binary.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;

/// Path to the `dataman` binary built for this test crate.
fn dataman() -> Command {
    Command::new(env!("CARGO_BIN_EXE_dataman"))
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
fn help_flag_succeeds() {
    let output = dataman()
        .arg("--help")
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
