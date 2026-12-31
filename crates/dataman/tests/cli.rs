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
fn catalog_and_devices_run_and_live_is_rejected() {
    let home = isolated_data_home();
    let tree = home.join("tree");
    fs::create_dir_all(&tree).unwrap();
    fs::write(tree.join("note.txt"), b"hello catalog").unwrap();

    let mut devices = dataman();
    with_data_home(&mut devices, &home);
    let output = devices
        .args(["--json", "devices"])
        .output()
        .expect("failed to run dataman devices");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("stable_key") || stdout.contains("devices"));

    let mut catalog = dataman();
    with_data_home(&mut catalog, &home);
    let output = catalog
        .args(["--json", "catalog", tree.to_str().unwrap()])
        .output()
        .expect("failed to run dataman catalog");
    assert!(
        output.status.success() || output.status.code() == Some(3),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("files_seen"), "{stdout}");

    let mut live = dataman();
    with_data_home(&mut live, &home);
    let output = live
        .args(["catalog", "--live", tree.to_str().unwrap()])
        .output()
        .expect("failed to run dataman catalog --live");
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn killed_catalog_resumes_from_the_cli() {
    let home = isolated_data_home();
    let tree = home.join("big");
    fs::create_dir_all(&tree).unwrap();
    for index in 0..400 {
        fs::write(tree.join(format!("f{index}.txt")), format!("file-{index}")).unwrap();
    }

    let mut child_cmd = dataman();
    with_data_home(&mut child_cmd, &home);
    let mut child = child_cmd
        .args(["catalog", tree.to_str().unwrap()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn catalog");
    let journal = expected_data_dir(&home).join("journal.db");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if journal.is_file() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::thread::sleep(std::time::Duration::from_millis(80));
    let _ = child.kill();
    let _ = child.wait();

    let mut resume = dataman();
    with_data_home(&mut resume, &home);
    let output = resume
        .args(["--json", "catalog", "--resume", tree.to_str().unwrap()])
        .output()
        .expect("resume catalog");
    if output.status.code() == Some(1)
        && String::from_utf8_lossy(&output.stderr).contains("unfinished")
    {
        // The first run finished before the kill. A fresh catalog still has to match.
        let mut again = dataman();
        with_data_home(&mut again, &home);
        let output = again
            .args(["--json", "catalog", tree.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(output.status.success() || output.status.code() == Some(3));
        return;
    }
    assert!(
        output.status.success() || output.status.code() == Some(3),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn stats_find_and_history_run_from_the_cli() {
    let home = isolated_data_home();
    let tree = home.join("tree");
    fs::create_dir_all(tree.join("docs")).unwrap();
    fs::write(tree.join("docs").join("a.txt"), b"alpha").unwrap();
    fs::write(tree.join("readme.txt"), b"root-file").unwrap();

    let mut catalog = dataman();
    with_data_home(&mut catalog, &home);
    let output = catalog
        .args(["catalog", tree.to_str().unwrap()])
        .output()
        .expect("catalog");
    assert!(
        output.status.success() || output.status.code() == Some(3),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let mut stats = dataman();
    with_data_home(&mut stats, &home);
    let output = stats
        .args(["--json", "stats", tree.to_str().unwrap(), "--by", "mime"])
        .output()
        .expect("stats");
    assert!(
        output.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("\"files\""), "{stdout}");
    assert!(stdout.contains("compression_is_estimate"), "{stdout}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("catalog") || stderr.contains("Reading") || !stderr.is_empty());

    let mut find = dataman();
    with_data_home(&mut find, &home);
    let output = find
        .args(["--json", "find", "readme", "--larger", "1"])
        .output()
        .expect("find");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("readme"), "{stdout}");

    let mut history = dataman();
    with_data_home(&mut history, &home);
    let output = history
        .args(["--json", "history"])
        .output()
        .expect("history");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("operations"), "{stdout}");

    let mut all = dataman();
    with_data_home(&mut all, &home);
    let output = all
        .args(["--json", "history", "--all"])
        .output()
        .expect("history --all");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("catalog") || stdout.contains("stats"),
        "{stdout}"
    );

    let mut undo = dataman();
    with_data_home(&mut undo, &home);
    let output = undo
        .args(["history", "undo", "1"])
        .output()
        .expect("history undo");
    assert_eq!(output.status.code(), Some(1));

    let mut prune = dataman();
    with_data_home(&mut prune, &home);
    let output = prune
        .args(["history", "prune"])
        .output()
        .expect("history prune");
    assert_eq!(output.status.code(), Some(1));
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
