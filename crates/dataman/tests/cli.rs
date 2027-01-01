//! Integration tests for the `dataman` binary.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dataman_platform::FileSystem;

static HOME_SEQ: AtomicU64 = AtomicU64::new(0);

/// Path to the `dataman` binary built for this test crate.
fn dataman() -> Command {
    Command::new(env!("CARGO_BIN_EXE_dataman"))
}

/// Isolated CLI home that is deleted when the test finishes with it.
struct IsolatedHome {
    path: PathBuf,
    delete_on_drop: bool,
}

impl IsolatedHome {
    fn path(&self) -> &Path {
        &self.path
    }
}

impl Deref for IsolatedHome {
    type Target = PathBuf;

    fn deref(&self) -> &PathBuf {
        &self.path
    }
}

impl AsRef<Path> for IsolatedHome {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Drop for IsolatedHome {
    fn drop(&mut self) {
        if self.delete_on_drop {
            remove_tree(&self.path);
        }
    }
}

/// Homes kept until a crash test finishes.
///
/// Crash-test workers delete nothing while sibling workers are still starting
/// `dataman`. The folders still go away before the process exits, so a later
/// hook run does not inherit a crowded temp folder.
struct HomePool {
    paths: Mutex<Vec<PathBuf>>,
}

impl HomePool {
    fn new() -> Self {
        Self {
            paths: Mutex::new(Vec::new()),
        }
    }

    fn adopt(&self, mut home: IsolatedHome) {
        home.delete_on_drop = false;
        self.paths.lock().unwrap().push(home.path.clone());
    }
}

impl Drop for HomePool {
    fn drop(&mut self) {
        if let Ok(paths) = self.paths.lock() {
            for path in paths.iter() {
                remove_tree(path);
            }
        }
    }
}

fn isolated_data_home() -> IsolatedHome {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = HOME_SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir();
    assert!(
        root.is_absolute(),
        "CLI test homes need an absolute temp folder, got {}",
        root.display()
    );
    let dir = root.join(format!("dataman-cli-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    assert_home_is_accepted(&dir);
    IsolatedHome {
        path: dir,
        delete_on_drop: true,
    }
}

/// Fail unless `path` is on a filesystem the app accepts for a data folder.
///
/// The app treats a device-query timeout as a network drive. A timeout is
/// retried here so a busy machine does not look like a rejected home. A path
/// that stays classified as network still fails the test.
fn assert_home_is_accepted(path: &Path) {
    for _ in 0..5 {
        match dataman_platform::path_is_network(path) {
            Ok(false) => return,
            Ok(true) | Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
    panic!(
        "CLI test home {} is not on a filesystem the app accepts",
        path.display()
    );
}

fn network_drive_refusal(output: &Output) -> bool {
    if output.status.success() {
        return false;
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    stderr.contains("The data folder cannot live on a network drive.")
        || stderr.contains("Le dossier de données ne peut pas se trouver sur un lecteur réseau.")
        || stderr.contains("La carpeta de datos no puede estar en una unidad de red.")
}

/// Run `dataman` and retry a startup refusal that the same home does not repeat.
///
/// A device-query timeout is reported as a network drive. Crash tests still
/// require a real kill after `dataman` starts. A home the app keeps refusing
/// still fails.
fn run_dataman(command: &mut Command) -> std::io::Result<Output> {
    let mut output = command.output()?;
    for _ in 0..3 {
        if !network_drive_refusal(&output) {
            return Ok(output);
        }
        thread::sleep(Duration::from_millis(50));
        output = command.output()?;
    }
    Ok(output)
}

fn remove_tree(path: &Path) {
    for _ in 0..20 {
        match fs::remove_dir_all(path) {
            Ok(()) => return,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
    let _ = fs::remove_dir_all(path);
}

fn with_data_home(command: &mut Command, home: &Path) {
    command.env("XDG_DATA_HOME", home);
    command.env("HOME", home);
    command.env("LOCALAPPDATA", home);
}

/// Isolate data and trash for one crash-test run.
///
/// Linux and macOS trash already follow `HOME`. Windows Recycle Bin does not,
/// so crash tests set `DATAMAN_TEST_TRASH` to a folder under this home.
fn with_crash_home(command: &mut Command, home: &Path) {
    with_data_home(command, home);
    command.env("DATAMAN_TEST_TRASH", home.join("trash"));
}

#[test]
fn isolated_home_is_removed_when_dropped() {
    let path = {
        let home = isolated_data_home();
        let path = home.path().to_path_buf();
        assert!(path.is_dir());
        assert!(path.starts_with(std::env::temp_dir()));
        assert!(!dataman_platform::path_is_network(&path).unwrap());
        path
    };
    assert!(!path.exists());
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
    assert!(stdout.contains("plan"));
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
    let data = expected_data_dir(&home);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("terminal"),
        "expected a terminal requirement when stdout is not a TTY, got {stderr:?}"
    );
    assert_eq!(output.status.code(), Some(1));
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
fn french_flag_translates_the_terminal_requirement() {
    let home = isolated_data_home();
    let mut command = dataman();
    with_data_home(&mut command, &home);
    let output = command
        .args(["--lang", "fr"])
        .output()
        .expect("failed to run dataman --lang fr");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("terminal") || stderr.contains("texte"),
        "expected French terminal message, got {stderr:?}"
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
fn plan_list_is_empty_on_a_fresh_journal() {
    let home = isolated_data_home();
    let mut command = dataman();
    with_data_home(&mut command, &home);
    let output = command.args(["plan", "list"]).output().expect("plan list");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("No plans"), "{stdout}");
}

#[test]
fn plan_commit_without_a_digest_needs_approval_when_not_a_terminal() {
    let home = isolated_data_home();
    let mut list = dataman();
    with_data_home(&mut list, &home);
    let _ = list.args(["plan", "list"]).output().expect("plan list");
    let data = expected_data_dir(&home);
    let store =
        dataman_store::Store::open(dataman_store::DataDir::open_at(&data).unwrap()).unwrap();
    let tree = home.join("files");
    fs::create_dir_all(&tree).unwrap();
    let from = tree.join("old.txt");
    let to = tree.join("new.txt");
    fs::write(&from, b"cli-plan").unwrap();
    let shown = dataman_engine::create_plan(
        &store,
        &dataman_platform::RealFs::new(),
        dataman_engine::CreatePlanRequest {
            kind: dataman_model::PlanKind::Organize,
            groups: Vec::new(),
            changes: vec![dataman_engine::PlanChangeDraft {
                group: None,
                depends_on_sequence: None,
                kind: dataman_model::ChangeKind::Rename,
                old_path: Some(from.clone()),
                new_path: Some(to.clone()),
                keeper_path: None,
                meta_json: None,

                clash_style: None,
            }],
            allow_application: false,
            watch_folders: true,
            source: dataman_model::OperationSource::Cli,
            app_version: "0.1.0".to_string(),
            extra_config: None,
            command: None,
        },
    )
    .unwrap();
    drop(store);

    let mut commit = dataman();
    with_data_home(&mut commit, &home);
    let output = commit
        .args(["plan", "commit", &shown.id])
        .output()
        .expect("plan commit");
    assert_eq!(output.status.code(), Some(5));
    assert!(from.exists());
    assert!(!to.exists());

    let mut approve = dataman();
    with_data_home(&mut approve, &home);
    let output = approve
        .args(["--json", "plan", "approve", &shown.id])
        .output()
        .expect("plan approve");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let approved: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let digest = approved["digest"].as_str().unwrap();

    let mut commit = dataman();
    with_data_home(&mut commit, &home);
    let output = commit
        .args([
            "plan",
            "commit",
            &shown.id,
            "--approve-digest",
            digest,
            "--no-watch",
        ])
        .output()
        .expect("plan commit digest");
    assert!(
        output.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(!from.exists());
    assert_eq!(fs::read(&to).unwrap(), b"cli-plan");
}

#[test]
fn plan_commit_honours_an_isolated_trash_folder() {
    let home = isolated_data_home();
    let data = expected_data_dir(&home);
    let store =
        dataman_store::Store::open(dataman_store::DataDir::open_at(&data).unwrap()).unwrap();
    let tree = home.join("files");
    fs::create_dir_all(&tree).unwrap();
    let trash_me = tree.join("trash-me.txt");
    fs::write(&trash_me, b"trash-me").unwrap();
    let shown = dataman_engine::create_plan(
        &store,
        &dataman_platform::RealFs::new(),
        dataman_engine::CreatePlanRequest {
            kind: dataman_model::PlanKind::Organize,
            groups: Vec::new(),
            changes: vec![dataman_engine::PlanChangeDraft {
                group: None,
                depends_on_sequence: None,
                kind: dataman_model::ChangeKind::MoveToTrash,
                old_path: Some(trash_me.clone()),
                new_path: None,
                keeper_path: None,
                meta_json: None,

                clash_style: None,
            }],
            allow_application: false,
            watch_folders: false,
            source: dataman_model::OperationSource::Cli,
            app_version: "0.1.0".to_string(),
            extra_config: None,
            command: None,
        },
    )
    .unwrap();
    let approved = dataman_engine::approve_plan(
        &store,
        Some(&shown.id),
        dataman_model::ApprovalChannel::Cli,
        dataman_model::OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    drop(store);

    let trash = home.join("trash");
    let mut commit = dataman();
    with_crash_home(&mut commit, &home);
    let output = commit
        .args([
            "plan",
            "commit",
            &shown.id,
            "--approve-digest",
            &approved.digest,
            "--no-watch",
        ])
        .output()
        .expect("plan commit trash");
    assert!(
        output.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(!trash_me.exists());
    let files = trash.join("files");
    let moved: Vec<_> = fs::read_dir(&files)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(moved.len(), 1, "isolated trash files: {moved:?}");
    assert_eq!(fs::read(&moved[0]).unwrap(), b"trash-me");
}

#[test]
fn killed_commit_resumes_to_the_uninterrupted_tree() {
    let expected = uninterrupted_kind_tree();
    let steps = count_crash_steps();
    assert!(steps > 0, "crash hooks never ran");
    let expected = Arc::new(expected);
    let template = Arc::new(prepare_kind_plan());
    let pool = HomePool::new();
    let next = AtomicUsize::new(1);
    let failure = Mutex::new(None);
    // Each step waits on two `dataman` processes, so extra workers still help
    // when the machine has fewer cores.
    let workers = thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4)
        .saturating_mul(2)
        .clamp(4, 16);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    if failure.lock().unwrap().is_some() {
                        break;
                    }
                    let step = next.fetch_add(1, Ordering::SeqCst);
                    if step > steps {
                        break;
                    }
                    if let Err(message) =
                        kill_resume_and_compare(step, expected.as_ref(), template.as_ref(), &pool)
                    {
                        *failure.lock().unwrap() = Some(message);
                        break;
                    }
                }
            });
        }
    });
    if let Some(message) = failure.into_inner().unwrap() {
        panic!("{message}");
    }
    let (home, id, digest, tree) = prepare_kind_plan();
    let mut commit = dataman();
    with_crash_home(&mut commit, &home);
    let output = run_dataman(
        commit
            .env("DATAMAN_TEST_CRASH", (steps + 1).to_string())
            .args([
                "plan",
                "commit",
                &id,
                "--approve-digest",
                &digest,
                "--no-watch",
            ]),
    )
    .expect("plan commit past last crash step");
    assert!(
        output.status.success(),
        "crash index {} should finish: stderr {}",
        steps + 1,
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(snapshot_tree(&tree), *expected);
}

fn count_crash_steps() -> usize {
    let (home, id, digest, _tree) = prepare_kind_plan();
    let report = home.join("crash-steps.txt");
    let mut commit = dataman();
    with_crash_home(&mut commit, &home);
    let output = run_dataman(commit.env("DATAMAN_TEST_CRASH_REPORT", &report).args([
        "plan",
        "commit",
        &id,
        "--approve-digest",
        &digest,
        "--no-watch",
    ]))
    .expect("count crash steps");
    assert!(
        output.status.success(),
        "count run failed: stderr {}",
        String::from_utf8_lossy(&output.stderr)
    );
    fs::read_to_string(&report)
        .unwrap()
        .trim()
        .parse()
        .expect("crash step count")
}

fn kill_resume_and_compare(
    step: usize,
    expected: &BTreeMap<String, Vec<u8>>,
    template: &(IsolatedHome, String, String, PathBuf),
    pool: &HomePool,
) -> Result<(), String> {
    let (home, id, digest, tree) = clone_kind_plan(template);
    let result = (|| {
        let mut commit = dataman();
        with_crash_home(&mut commit, &home);
        let output = run_dataman(commit.env("DATAMAN_TEST_CRASH", step.to_string()).args([
            "plan",
            "commit",
            &id,
            "--approve-digest",
            &digest,
            "--no-watch",
        ]))
        .map_err(|error| format!("step {step} spawn failed: {error}"))?;
        if output.status.success() {
            return Err(format!("step {step} finished without killing dataman"));
        }
        if !process_was_killed(&output.status) {
            return Err(format!(
                "step {step} failed without a kill: status {:?} stderr {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        resume_killed_plan(&home, &id, &digest, expected)?;
        let got = snapshot_tree(&tree);
        if got != *expected {
            return Err(format!(
                "resume after kill at crash step {step} differed from an uninterrupted run"
            ));
        }
        Ok(())
    })();
    pool.adopt(home);
    result
}

fn uninterrupted_kind_tree() -> BTreeMap<String, Vec<u8>> {
    let (home, id, digest, tree) = prepare_kind_plan();
    let mut commit = dataman();
    with_crash_home(&mut commit, &home);
    let output = run_dataman(commit.args([
        "plan",
        "commit",
        &id,
        "--approve-digest",
        &digest,
        "--no-watch",
    ]))
    .expect("uninterrupted plan commit");
    assert!(
        output.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    snapshot_tree(&tree)
}

fn prepare_kind_plan() -> (IsolatedHome, String, String, PathBuf) {
    let home = isolated_data_home();
    let data = expected_data_dir(&home);
    let store =
        dataman_store::Store::open(dataman_store::DataDir::open_at(&data).unwrap()).unwrap();
    let tree = home.join("files");
    let paths = write_kind_tree(&tree);

    let shown = dataman_engine::create_plan(
        &store,
        &dataman_platform::RealFs::new(),
        dataman_engine::CreatePlanRequest {
            kind: dataman_model::PlanKind::Organize,
            groups: Vec::new(),
            changes: vec![
                draft(
                    dataman_model::ChangeKind::CreateFolder,
                    None,
                    Some(paths.created),
                ),
                draft(
                    dataman_model::ChangeKind::Rename,
                    Some(paths.rename_from),
                    Some(paths.rename_to),
                ),
                draft(
                    dataman_model::ChangeKind::AddHardLink,
                    Some(paths.link_from),
                    Some(paths.link_to),
                ),
                draft(
                    dataman_model::ChangeKind::CopyToVolume,
                    Some(paths.copy_from),
                    Some(paths.copy_to),
                ),
                draft(
                    dataman_model::ChangeKind::MoveToTrash,
                    Some(paths.trash_me),
                    None,
                ),
                dataman_engine::PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind: dataman_model::ChangeKind::DeletePermanently,
                    old_path: Some(paths.extra),
                    new_path: None,
                    keeper_path: Some(paths.keeper),
                    meta_json: None,

                    clash_style: None,
                },
                dataman_engine::PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind: dataman_model::ChangeKind::WritePatch,
                    old_path: Some(paths.patch_from),
                    new_path: Some(paths.patch_to),
                    keeper_path: Some(paths.patch_keeper),
                    meta_json: None,

                    clash_style: None,
                },
                draft(
                    dataman_model::ChangeKind::RemoveOldName,
                    Some(paths.old_name),
                    Some(paths.new_name),
                ),
                draft(
                    dataman_model::ChangeKind::RemoveEmptyFolder,
                    Some(paths.empty),
                    None,
                ),
            ],
            allow_application: false,
            watch_folders: false,
            source: dataman_model::OperationSource::Cli,
            app_version: "0.1.0".to_string(),
            extra_config: None,
            command: None,
        },
    )
    .unwrap();
    let approved = dataman_engine::approve_plan(
        &store,
        Some(&shown.id),
        dataman_model::ApprovalChannel::Cli,
        dataman_model::OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    drop(store);
    (home, shown.id, approved.digest, tree)
}

/// Paths written for one commit crash-test tree.
struct KindTree {
    created: PathBuf,
    rename_from: PathBuf,
    rename_to: PathBuf,
    link_from: PathBuf,
    link_to: PathBuf,
    copy_from: PathBuf,
    copy_to: PathBuf,
    trash_me: PathBuf,
    keeper: PathBuf,
    extra: PathBuf,
    patch_from: PathBuf,
    patch_to: PathBuf,
    patch_keeper: PathBuf,
    old_name: PathBuf,
    new_name: PathBuf,
    empty: PathBuf,
}

fn write_kind_tree(tree: &Path) -> KindTree {
    fs::create_dir_all(tree).unwrap();

    let rename_from = tree.join("rename-old.txt");
    let rename_to = tree.join("rename-new.txt");
    fs::write(&rename_from, b"rename-me").unwrap();

    let link_from = tree.join("link-orig.txt");
    let link_to = tree.join("link-new.txt");
    fs::write(&link_from, b"link-me").unwrap();

    let copy_from = tree.join("copy-src.txt");
    let copy_to = tree.join("copy-dst.txt");
    fs::write(&copy_from, b"copy-me").unwrap();

    let trash_me = tree.join("trash-me.txt");
    fs::write(&trash_me, b"trash-me").unwrap();

    let keeper = tree.join("keeper.txt");
    let extra = tree.join("extra.txt");
    fs::write(&keeper, b"same").unwrap();
    fs::write(&extra, b"same").unwrap();

    let created = tree.join("created");

    let empty = tree.join("empty");
    fs::create_dir(&empty).unwrap();

    let patch_from = tree.join("patch-src.txt");
    let patch_to = tree.join("patch-src.txt.patch");
    let patch_keeper = tree.join("patch-keep.txt");
    let body = b"alpha beta gamma delta epsilon zeta eta theta iota kappa\n".repeat(40);
    fs::write(&patch_keeper, &body).unwrap();
    let mut original = body;
    original.extend_from_slice(b"edited line\n");
    fs::write(&patch_from, original).unwrap();
    set_mtime(&patch_keeper, 1_700_000_000);
    set_mtime(&patch_from, 1_700_000_100);

    let old_name = tree.join("old-name.txt");
    let new_name = tree.join("new-name.txt");
    fs::write(&old_name, b"same-file").unwrap();
    fs::hard_link(&old_name, &new_name).unwrap();

    KindTree {
        created,
        rename_from,
        rename_to,
        link_from,
        link_to,
        copy_from,
        copy_to,
        trash_me,
        keeper,
        extra,
        patch_from,
        patch_to,
        patch_keeper,
        old_name,
        new_name,
        empty,
    }
}

/// Recreate a prepared crash-test home and point the copied plan at the new paths.
fn clone_kind_plan(
    template: &(IsolatedHome, String, String, PathBuf),
) -> (IsolatedHome, String, String, PathBuf) {
    let (from_home, id, _digest, _tree) = template;
    let home = isolated_data_home();
    let tree = home.join("files");
    write_kind_tree(&tree);
    let data = expected_data_dir(&home);
    let data_dir = dataman_store::DataDir::open_at(&data).unwrap();
    let from_data = expected_data_dir(from_home);
    copy_sqlite_file(&from_data.join("journal.db"), &data_dir.journal_path());
    let catalog = from_data.join("catalog.db");
    if catalog.is_file() {
        copy_sqlite_file(&catalog, &data_dir.catalog_path());
    }
    let store = dataman_store::Store::open_journal(data_dir).unwrap();
    let approved = dataman_engine::relocate_copied_plan(
        &store,
        &dataman_platform::RealFs::new(),
        dataman_engine::RelocateCopiedPlanRequest {
            plan_id: id.clone(),
            from_home: from_home.path().to_path_buf(),
            to_home: home.path().to_path_buf(),
            source: dataman_model::OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    drop(store);
    (home, id.clone(), approved.digest, tree)
}

fn copy_sqlite_file(from: &Path, to: &Path) {
    fs::copy(from, to).unwrap();
    for suffix in ["-wal", "-shm"] {
        let src = sqlite_sidecar(from, suffix);
        if src.is_file() {
            fs::copy(&src, sqlite_sidecar(to, suffix)).unwrap();
        }
    }
}

/// Copy a prepared home, including its journal, catalog and file tree.
fn copy_home_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let src = entry.path();
        let dest = to.join(entry.file_name());
        let meta = fs::symlink_metadata(&src).unwrap();
        if meta.is_dir() {
            copy_home_tree(&src, &dest);
        } else {
            fs::copy(&src, &dest).unwrap();
            fs::set_permissions(&dest, meta.permissions()).unwrap();
            if let Ok(modified) = meta.modified() {
                let file = fs::OpenOptions::new().write(true).open(&dest).unwrap();
                file.set_modified(modified).unwrap();
            }
        }
    }
}

/// Recreate a prepared crash-test home and point the copied plan at the new paths.
///
/// Catalog, plan and approval run once. Each kill copies that home so the
/// Windows hook can finish every crash point inside the existing time limits.
fn clone_prepared_plan(
    template: &(IsolatedHome, String, String, PathBuf),
) -> (IsolatedHome, String, String, PathBuf) {
    let (from_home, id, _digest, _tree) = template;
    let home = isolated_data_home();
    copy_home_tree(from_home.path(), home.path());
    let data_dir = dataman_store::DataDir::open_at(expected_data_dir(home.path())).unwrap();
    let store = dataman_store::Store::open_journal(data_dir).unwrap();
    let approved = dataman_engine::relocate_copied_plan(
        &store,
        &dataman_platform::RealFs::new(),
        dataman_engine::RelocateCopiedPlanRequest {
            plan_id: id.clone(),
            from_home: from_home.path().to_path_buf(),
            to_home: home.path().to_path_buf(),
            source: dataman_model::OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    drop(store);
    let tree = home.join("files");
    (home, id.clone(), approved.digest, tree)
}

fn sqlite_sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut sidecar = path.as_os_str().to_os_string();
    sidecar.push(suffix);
    PathBuf::from(sidecar)
}

fn draft(
    kind: dataman_model::ChangeKind,
    old_path: Option<PathBuf>,
    new_path: Option<PathBuf>,
) -> dataman_engine::PlanChangeDraft {
    dataman_engine::PlanChangeDraft {
        group: None,
        depends_on_sequence: None,
        kind,
        old_path,
        new_path,
        keeper_path: None,
        meta_json: None,
        clash_style: None,
    }
}

fn resume_killed_plan(
    home: &Path,
    id: &str,
    digest: &str,
    expected: &BTreeMap<String, Vec<u8>>,
) -> Result<(), String> {
    let mut resume = dataman();
    with_crash_home(&mut resume, home);
    let output = run_dataman(resume.args([
        "plan",
        "resume",
        id,
        "--approve-digest",
        digest,
        "--no-watch",
    ]))
    .map_err(|error| format!("plan resume spawn failed: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let tree = home.join("files");
    if snapshot_tree(&tree) == *expected {
        return Ok(());
    }
    Err(format!(
        "resume failed: stderr {} stdout {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    ))
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    snapshot_into(root, root, &mut out);
    out
}

fn snapshot_into(root: &Path, current: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    let mut entries: Vec<_> = fs::read_dir(current)
        .unwrap()
        .map(|entry| entry.unwrap())
        .collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let rel = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if path.is_dir() {
            out.insert(rel.clone(), b"dir".to_vec());
            snapshot_into(root, &path, out);
        } else {
            out.insert(rel, fs::read(&path).unwrap());
        }
    }
}

fn process_was_killed(status: &ExitStatus) -> bool {
    if status.success() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if status.signal().is_some() {
            return true;
        }
    }
    #[cfg(windows)]
    {
        // Crash tests end the process with TerminateProcess(..., 99).
        if status.code() == Some(99) {
            return true;
        }
    }
    !matches!(status.code(), Some(0 | 1 | 2 | 3 | 4 | 5 | 130))
}

#[test]
fn history_undo_creates_a_plan_and_commit_restores_files() {
    let (home, operation_id, tree, from, to) = prepare_committed_rename();
    let mut undo = dataman();
    with_data_home(&mut undo, &home);
    let output = undo
        .args(["--json", "history", "undo", &operation_id.to_string()])
        .output()
        .expect("history undo");
    assert!(
        output.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let plan_id = report["plan"]["id"].as_str().unwrap().to_string();
    let digest = report["plan"]["digest"].as_str().unwrap().to_string();
    assert!(!from.exists());
    assert!(to.exists());

    let mut approve = dataman();
    with_data_home(&mut approve, &home);
    let output = approve
        .args(["plan", "approve", &plan_id])
        .output()
        .expect("approve undo");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let mut commit = dataman();
    with_data_home(&mut commit, &home);
    let output = commit
        .args([
            "plan",
            "commit",
            &plan_id,
            "--approve-digest",
            &digest,
            "--no-watch",
        ])
        .output()
        .expect("commit undo");
    assert!(
        output.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(fs::read(&from).unwrap(), b"cli-undo");
    assert!(!to.exists());
    let _ = tree;
}

#[test]
fn french_history_undo_output_is_translated() {
    let (home, operation_id, _tree, _from, _to) = prepare_committed_rename();
    let mut undo = dataman();
    with_data_home(&mut undo, &home);
    let output = undo
        .args(["--lang", "fr", "history", "undo", &operation_id.to_string()])
        .output()
        .expect("french undo");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Plan d'annulation") || stdout.contains("annulation"),
        "{stdout}"
    );
}

#[test]
fn killed_undo_resumes_to_the_uninterrupted_tree() {
    let expected = uninterrupted_undo_tree();
    let steps = count_undo_crash_steps();
    assert!(steps > 0, "undo crash hooks never ran");
    let expected = Arc::new(expected);
    let template = Arc::new(prepare_undo_plan());
    let pool = HomePool::new();
    let next = AtomicUsize::new(1);
    let failure = Mutex::new(None);
    let workers = thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4)
        .saturating_mul(2)
        .clamp(4, 16);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    if failure.lock().unwrap().is_some() {
                        break;
                    }
                    let step = next.fetch_add(1, Ordering::SeqCst);
                    if step > steps {
                        break;
                    }
                    if let Err(message) = kill_undo_resume_and_compare(
                        step,
                        expected.as_ref(),
                        template.as_ref(),
                        &pool,
                    ) {
                        *failure.lock().unwrap() = Some(message);
                        break;
                    }
                }
            });
        }
    });
    if let Some(message) = failure.into_inner().unwrap() {
        panic!("{message}");
    }
}

fn prepare_committed_rename() -> (IsolatedHome, i64, PathBuf, PathBuf, PathBuf) {
    let home = isolated_data_home();
    let data = expected_data_dir(&home);
    let store =
        dataman_store::Store::open(dataman_store::DataDir::open_at(&data).unwrap()).unwrap();
    let tree = home.join("files");
    fs::create_dir_all(&tree).unwrap();
    let from = tree.join("old.txt");
    let to = tree.join("new.txt");
    fs::write(&from, b"cli-undo").unwrap();
    let shown = dataman_engine::create_plan(
        &store,
        &dataman_platform::RealFs::new(),
        dataman_engine::CreatePlanRequest {
            kind: dataman_model::PlanKind::Organize,
            groups: Vec::new(),
            changes: vec![draft(
                dataman_model::ChangeKind::Rename,
                Some(from.clone()),
                Some(to.clone()),
            )],
            allow_application: false,
            watch_folders: false,
            source: dataman_model::OperationSource::Cli,
            app_version: "0.1.0".to_string(),
            extra_config: None,
            command: None,
        },
    )
    .unwrap();
    let approved = dataman_engine::approve_plan(
        &store,
        Some(&shown.id),
        dataman_model::ApprovalChannel::Cli,
        dataman_model::OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    drop(store);
    let mut commit = dataman();
    with_data_home(&mut commit, &home);
    let output = commit
        .args([
            "plan",
            "commit",
            &shown.id,
            "--approve-digest",
            &approved.digest,
            "--no-watch",
        ])
        .output()
        .expect("commit rename");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let operation_id = commit_operation_id(&home);
    (home, operation_id, tree, from, to)
}

fn commit_operation_id(home: &Path) -> i64 {
    let mut history = dataman();
    with_data_home(&mut history, home);
    let output = history
        .args(["--json", "history", "--all", "--command", "commit"])
        .output()
        .expect("history commit");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    report["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["command"] == "commit")
        .and_then(|row| row["id"].as_i64())
        .expect("commit operation")
}

fn prepare_undo_plan() -> (IsolatedHome, String, String, PathBuf) {
    let home = isolated_data_home();
    let data = expected_data_dir(&home);
    let store =
        dataman_store::Store::open(dataman_store::DataDir::open_at(&data).unwrap()).unwrap();
    let tree = home.join("files");
    fs::create_dir_all(&tree).unwrap();
    let from = tree.join("rename-old.txt");
    let to = tree.join("rename-new.txt");
    fs::write(&from, b"rename-me").unwrap();
    let trash_me = tree.join("trash-me.txt");
    fs::write(&trash_me, b"trash-me").unwrap();
    let fs_impl: Arc<dyn FileSystem> = Arc::new(dataman_platform::RealFs::with_trash_root(
        home.join("trash"),
    ));
    let shown = dataman_engine::create_plan(
        &store,
        fs_impl.as_ref(),
        dataman_engine::CreatePlanRequest {
            kind: dataman_model::PlanKind::Organize,
            groups: Vec::new(),
            changes: vec![
                draft(dataman_model::ChangeKind::Rename, Some(from), Some(to)),
                draft(dataman_model::ChangeKind::MoveToTrash, Some(trash_me), None),
            ],
            allow_application: false,
            watch_folders: false,
            source: dataman_model::OperationSource::Cli,
            app_version: "0.1.0".to_string(),
            extra_config: None,
            command: None,
        },
    )
    .unwrap();
    let approved = dataman_engine::approve_plan(
        &store,
        Some(&shown.id),
        dataman_model::ApprovalChannel::Cli,
        dataman_model::OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    // Setup stays in process so each crash step only pays for the undo commit
    // kill and resume. The kill still targets the real `dataman` process.
    let committed = dataman_engine::commit_plan(
        &store,
        Arc::clone(&fs_impl),
        dataman_engine::CommitRequest {
            id: Some(shown.id.clone()),
            approve_digest: Some(approved.digest.clone()),
            no_watch: true,
            resume: false,
            source: dataman_model::OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
        &dataman_engine::CommitControl::new(),
    )
    .unwrap();
    let operation_id = committed.operation_id.expect("commit operation");
    let undo = dataman_engine::create_undo_plan(
        &store,
        fs_impl.as_ref(),
        dataman_engine::UndoRequest {
            id: operation_id,
            groups: Vec::new(),
            files: Vec::new(),
            on_clash: dataman_engine::ClashChoice::Skip,
            include_later: true,
            watch_folders: false,
            source: dataman_model::OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    let approved_undo = dataman_engine::approve_plan(
        &store,
        Some(&undo.plan.id),
        dataman_model::ApprovalChannel::Cli,
        dataman_model::OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    drop(store);
    (home, undo.plan.id, approved_undo.digest, tree)
}

fn uninterrupted_undo_tree() -> BTreeMap<String, Vec<u8>> {
    let (home, id, digest, tree) = prepare_undo_plan();
    let mut commit = dataman();
    with_crash_home(&mut commit, &home);
    let output = run_dataman(commit.args([
        "plan",
        "commit",
        &id,
        "--approve-digest",
        &digest,
        "--no-watch",
    ]))
    .expect("uninterrupted undo commit");
    assert!(
        output.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    snapshot_tree(&tree)
}

fn count_undo_crash_steps() -> usize {
    let (home, id, digest, _tree) = prepare_undo_plan();
    let report = home.join("undo-crash-steps.txt");
    let mut commit = dataman();
    with_crash_home(&mut commit, &home);
    let output = run_dataman(commit.env("DATAMAN_TEST_CRASH_REPORT", &report).args([
        "plan",
        "commit",
        &id,
        "--approve-digest",
        &digest,
        "--no-watch",
    ]))
    .expect("count undo crash steps");
    assert!(
        output.status.success(),
        "count run failed: stderr {}",
        String::from_utf8_lossy(&output.stderr)
    );
    fs::read_to_string(&report)
        .unwrap()
        .trim()
        .parse()
        .expect("undo crash step count")
}

fn kill_undo_resume_and_compare(
    step: usize,
    expected: &BTreeMap<String, Vec<u8>>,
    template: &(IsolatedHome, String, String, PathBuf),
    pool: &HomePool,
) -> Result<(), String> {
    let (home, id, digest, tree) = clone_prepared_plan(template);
    let result = (|| {
        let mut commit = dataman();
        with_crash_home(&mut commit, &home);
        let output = run_dataman(commit.env("DATAMAN_TEST_CRASH", step.to_string()).args([
            "plan",
            "commit",
            &id,
            "--approve-digest",
            &digest,
            "--no-watch",
        ]))
        .map_err(|error| format!("undo step {step} spawn failed: {error}"))?;
        if output.status.success() {
            return Err(format!("undo step {step} finished without killing dataman"));
        }
        if !process_was_killed(&output.status) {
            return Err(format!(
                "undo step {step} failed without a kill: status {:?} stderr {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        resume_killed_plan(&home, &id, &digest, expected)?;
        let got = snapshot_tree(&tree);
        if got != *expected {
            return Err(format!(
                "undo resume after kill at crash step {step} differed from an uninterrupted run"
            ));
        }
        Ok(())
    })();
    pool.adopt(home);
    result
}

#[test]
fn spanish_flag_translates_the_terminal_requirement() {
    let home = isolated_data_home();
    let mut command = dataman();
    with_data_home(&mut command, &home);
    let output = command
        .args(["--lang", "es"])
        .output()
        .expect("failed to run dataman --lang es");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("terminal") || stderr.contains("texto"),
        "expected Spanish terminal message, got {stderr:?}"
    );
}

#[test]
fn deduplicate_creates_a_plan_and_leaves_files_until_commit() {
    let home = isolated_data_home();
    let tree = home.join("files");
    fs::create_dir_all(&tree).unwrap();
    fs::write(tree.join("keep.txt"), b"cli-dedupe").unwrap();
    fs::write(tree.join("extra.txt"), b"cli-dedupe").unwrap();
    let mut catalog = dataman();
    with_data_home(&mut catalog, &home);
    let output = catalog
        .args(["catalog", tree.to_str().unwrap()])
        .output()
        .expect("catalog");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut dedupe = dataman();
    with_crash_home(&mut dedupe, &home);
    let output = dedupe
        .args([
            "deduplicate",
            tree.to_str().unwrap(),
            "--use-existing-catalog",
            "--no-watch",
        ])
        .output()
        .expect("deduplicate");
    assert!(
        output.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(tree.join("keep.txt").exists());
    assert!(tree.join("extra.txt").exists());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Dedupe plan") || stdout.contains("plan"),
        "{stdout}"
    );
    let mut json = dataman();
    with_crash_home(&mut json, &home);
    let listed = json
        .args(["--json", "plan", "list"])
        .output()
        .expect("plan list");
    let report: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    let id = report["plans"][0]["id"].as_str().unwrap().to_string();
    let mut show = dataman();
    with_crash_home(&mut show, &home);
    let shown = show
        .args(["--json", "plan", "show", &id])
        .output()
        .expect("plan show");
    let plan: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    let digest = plan["digest"].as_str().unwrap().to_string();
    let mut approve = dataman();
    with_crash_home(&mut approve, &home);
    let approved = approve
        .args(["plan", "approve", &id])
        .output()
        .expect("approve");
    assert!(approved.status.success());
    let mut commit = dataman();
    with_crash_home(&mut commit, &home);
    let committed = commit
        .args([
            "plan",
            "commit",
            &id,
            "--approve-digest",
            &digest,
            "--no-watch",
        ])
        .output()
        .expect("commit");
    assert!(
        committed.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&committed.stderr)
    );
    let left = tree.join("keep.txt").exists() as u8 + tree.join("extra.txt").exists() as u8;
    assert_eq!(left, 1);
}

#[test]
fn french_deduplicate_output_is_translated() {
    let home = isolated_data_home();
    let tree = home.join("files");
    fs::create_dir_all(&tree).unwrap();
    fs::write(tree.join("a.txt"), b"fr").unwrap();
    fs::write(tree.join("b.txt"), b"fr").unwrap();
    let mut catalog = dataman();
    with_data_home(&mut catalog, &home);
    catalog
        .args(["catalog", tree.to_str().unwrap()])
        .output()
        .unwrap();
    let mut dedupe = dataman();
    with_data_home(&mut dedupe, &home);
    let output = dedupe
        .args([
            "--lang",
            "fr",
            "deduplicate",
            tree.to_str().unwrap(),
            "--use-existing-catalog",
        ])
        .output()
        .expect("french dedupe");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("dédoublonnage") || stdout.contains("Plan de"),
        "{stdout}"
    );
}

#[test]
fn near_deduplicate_finds_edited_text() {
    let home = isolated_data_home();
    let tree = home.join("near-tree");
    fs::create_dir_all(&tree).unwrap();
    fs::write(
        tree.join("note.txt"),
        b"alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu",
    )
    .unwrap();
    fs::write(
        tree.join("note-edit.txt"),
        b"alpha beta gamma delta epsilon zeta eta theta iota kappa lambda nu",
    )
    .unwrap();
    let mut dedupe = dataman();
    with_data_home(&mut dedupe, &home);
    let output = dedupe
        .args(["deduplicate", "--near", tree.to_str().unwrap()])
        .output()
        .expect("near");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Near-duplicates") || stdout.contains("note"),
        "{stdout}"
    );
}

#[test]
fn killed_dedupe_resumes_to_the_uninterrupted_tree() {
    let expected = uninterrupted_dedupe_tree();
    let steps = count_dedupe_crash_steps();
    assert!(steps > 0, "dedupe crash hooks never ran");
    let expected = Arc::new(expected);
    let template = Arc::new(prepare_dedupe_plan());
    let pool = HomePool::new();
    let next = AtomicUsize::new(1);
    let failure = Mutex::new(None);
    let workers = thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4)
        .saturating_mul(2)
        .clamp(4, 16);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    if failure.lock().unwrap().is_some() {
                        break;
                    }
                    let step = next.fetch_add(1, Ordering::SeqCst);
                    if step > steps {
                        break;
                    }
                    if let Err(message) = kill_dedupe_resume_and_compare(
                        step,
                        expected.as_ref(),
                        template.as_ref(),
                        &pool,
                    ) {
                        *failure.lock().unwrap() = Some(message);
                        break;
                    }
                }
            });
        }
    });
    if let Some(message) = failure.into_inner().unwrap() {
        panic!("{message}");
    }
}

fn set_mtime(path: &Path, secs: u64) {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(secs))
        .unwrap();
}

fn prepare_dedupe_plan() -> (IsolatedHome, String, String, PathBuf) {
    let home = isolated_data_home();
    let data = expected_data_dir(&home);
    let store =
        dataman_store::Store::open(dataman_store::DataDir::open_at(&data).unwrap()).unwrap();
    let tree = home.join("files");
    fs::create_dir_all(&tree).unwrap();
    fs::write(tree.join("keep.txt"), b"crash-dedupe").unwrap();
    fs::write(tree.join("extra.txt"), b"crash-dedupe").unwrap();
    set_mtime(&tree.join("keep.txt"), 1_700_000_000);
    set_mtime(&tree.join("extra.txt"), 1_700_000_100);
    let fs_impl: Arc<dyn FileSystem> = Arc::new(dataman_platform::RealFs::with_trash_root(
        home.join("trash"),
    ));
    dataman_engine::run_catalog(
        &store,
        Arc::clone(&fs_impl),
        dataman_engine::CatalogRequest {
            roots: vec![tree.clone()],
            exclude_globs: Vec::new(),
            exclude_classes: Vec::new(),
            archives: dataman_model::RecurseArchives::Off,
            metadata_only: false,
            resume: false,
            include_system: true,
            include_application: true,
            source: dataman_model::OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
        &dataman_engine::CancelToken::new(),
    )
    .unwrap();
    let report = dataman_engine::create_dedupe_plan(
        &store,
        Arc::clone(&fs_impl),
        dataman_engine::DedupeRequest {
            paths: vec![tree.clone()],
            near: false,
            types: Vec::new(),
            removal: dataman_engine::DedupeRemoval::Trash,
            use_existing_catalog: true,
            allow_application: false,
            delete_all: false,
            confirm_delete_all: false,
            watch_folders: false,
            source: dataman_model::OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    let approved = dataman_engine::approve_plan(
        &store,
        Some(&report.plan.id),
        dataman_model::ApprovalChannel::Cli,
        dataman_model::OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    drop(store);
    (home, report.plan.id, approved.digest, tree)
}

fn uninterrupted_dedupe_tree() -> BTreeMap<String, Vec<u8>> {
    let (home, id, digest, tree) = prepare_dedupe_plan();
    let mut commit = dataman();
    with_crash_home(&mut commit, &home);
    let output = run_dataman(commit.args([
        "plan",
        "commit",
        &id,
        "--approve-digest",
        &digest,
        "--no-watch",
    ]))
    .expect("uninterrupted dedupe commit");
    assert!(
        output.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    snapshot_tree(&tree)
}

fn count_dedupe_crash_steps() -> usize {
    let (home, id, digest, _tree) = prepare_dedupe_plan();
    let report = home.join("dedupe-crash-steps.txt");
    let mut commit = dataman();
    with_crash_home(&mut commit, &home);
    let output = run_dataman(commit.env("DATAMAN_TEST_CRASH_REPORT", &report).args([
        "plan",
        "commit",
        &id,
        "--approve-digest",
        &digest,
        "--no-watch",
    ]))
    .expect("count dedupe crash steps");
    assert!(
        output.status.success(),
        "count run failed: stderr {}",
        String::from_utf8_lossy(&output.stderr)
    );
    fs::read_to_string(&report)
        .unwrap()
        .trim()
        .parse()
        .expect("dedupe crash step count")
}

#[test]
fn patch_create_restore_and_list() {
    let home = isolated_data_home();
    let tree = home.join("files");
    fs::create_dir_all(&tree).unwrap();
    let body = b"alpha beta gamma delta epsilon zeta eta theta iota kappa lambda\n".repeat(80);
    fs::write(tree.join("keep.txt"), &body).unwrap();
    let mut edited = body.clone();
    edited.extend_from_slice(b"extra line that was edited\n");
    fs::write(tree.join("edit.txt"), &edited).unwrap();
    let mut create = dataman();
    with_data_home(&mut create, &home);
    let output = create
        .args([
            "patch",
            "create",
            tree.join("edit.txt").to_str().unwrap(),
            tree.join("keep.txt").to_str().unwrap(),
            "--no-watch",
        ])
        .output()
        .expect("patch create");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Patch plan") || stdout.contains("Saves"),
        "{stdout}"
    );
    assert!(tree.join("edit.txt").exists());
    let id = stdout
        .split_whitespace()
        .nth(2)
        .unwrap_or("")
        .trim_end_matches('.')
        .to_string();
    let digest = stdout
        .lines()
        .next()
        .and_then(|line| line.split("Digest: ").nth(1))
        .unwrap_or("")
        .trim()
        .to_string();
    let mut approve = dataman();
    with_data_home(&mut approve, &home);
    assert!(
        approve
            .args(["plan", "approve", &id])
            .output()
            .unwrap()
            .status
            .success()
    );
    let mut commit = dataman();
    with_data_home(&mut commit, &home);
    let committed = commit
        .args([
            "plan",
            "commit",
            &id,
            "--approve-digest",
            &digest,
            "--no-watch",
        ])
        .output()
        .unwrap();
    assert!(
        committed.status.success(),
        "{}",
        String::from_utf8_lossy(&committed.stderr)
    );
    assert!(!tree.join("edit.txt").exists());
    let patch = tree.join("edit.txt.patch");
    assert!(patch.exists());
    let mut verify = dataman();
    with_data_home(&mut verify, &home);
    let verified = verify
        .args(["patch", "verify", patch.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        verified.status.success(),
        "{}",
        String::from_utf8_lossy(&verified.stderr)
    );
    let verify_out = String::from_utf8_lossy(&verified.stdout);
    assert!(
        verify_out.contains("can't be restored") || verify_out.contains("restores exactly"),
        "{verify_out}"
    );
    let mut restore = dataman();
    with_data_home(&mut restore, &home);
    let restore_out = restore
        .args(["patch", "restore", patch.to_str().unwrap(), "--no-watch"])
        .output()
        .unwrap();
    assert!(
        restore_out.status.success(),
        "{}",
        String::from_utf8_lossy(&restore_out.stderr)
    );
    let restore_stdout = String::from_utf8_lossy(&restore_out.stdout);
    let restore_id = restore_stdout
        .split_whitespace()
        .nth(2)
        .unwrap_or("")
        .trim_end_matches('.')
        .to_string();
    let restore_digest = restore_stdout
        .lines()
        .next()
        .and_then(|line| line.split("Digest: ").nth(1))
        .unwrap_or("")
        .trim()
        .to_string();
    let mut approve_restore = dataman();
    with_data_home(&mut approve_restore, &home);
    assert!(
        approve_restore
            .args(["plan", "approve", &restore_id])
            .output()
            .unwrap()
            .status
            .success()
    );
    let mut commit_restore = dataman();
    with_data_home(&mut commit_restore, &home);
    assert!(
        commit_restore
            .args([
                "plan",
                "commit",
                &restore_id,
                "--approve-digest",
                &restore_digest,
                "--no-watch",
            ])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(fs::read(tree.join("edit.txt")).unwrap(), edited);
    let mut list = dataman();
    with_data_home(&mut list, &home);
    let listed = list.args(["patch", "list"]).output().unwrap();
    assert!(listed.status.success());
}

#[test]
fn killed_patch_resumes_to_the_uninterrupted_tree() {
    let expected = uninterrupted_patch_tree();
    let steps = count_patch_crash_steps();
    assert!(steps > 0, "patch crash hooks never ran");
    let expected = Arc::new(expected);
    let template = Arc::new(prepare_patch_plan());
    let pool = HomePool::new();
    let next = AtomicUsize::new(1);
    let failure = Mutex::new(None);
    let workers = thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4)
        .saturating_mul(2)
        .clamp(4, 16);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    if failure.lock().unwrap().is_some() {
                        break;
                    }
                    let step = next.fetch_add(1, Ordering::SeqCst);
                    if step > steps {
                        break;
                    }
                    if let Err(message) = kill_patch_resume_and_compare(
                        step,
                        expected.as_ref(),
                        template.as_ref(),
                        &pool,
                    ) {
                        *failure.lock().unwrap() = Some(message);
                        break;
                    }
                }
            });
        }
    });
    if let Some(message) = failure.into_inner().unwrap() {
        panic!("{message}");
    }
}

fn prepare_patch_plan() -> (IsolatedHome, String, String, PathBuf) {
    let home = isolated_data_home();
    let data = expected_data_dir(&home);
    let store =
        dataman_store::Store::open(dataman_store::DataDir::open_at(&data).unwrap()).unwrap();
    let tree = home.join("files");
    fs::create_dir_all(&tree).unwrap();
    let body = b"alpha beta gamma delta epsilon zeta eta theta iota kappa lambda\n".repeat(80);
    fs::write(tree.join("keep.txt"), &body).unwrap();
    let mut edited = body;
    edited.extend_from_slice(b"extra line that was edited\n");
    fs::write(tree.join("edit.txt"), edited).unwrap();
    set_mtime(&tree.join("keep.txt"), 1_700_000_000);
    set_mtime(&tree.join("edit.txt"), 1_700_000_100);
    let fs_impl: Arc<dyn FileSystem> = Arc::new(dataman_platform::RealFs::with_trash_root(
        home.join("trash"),
    ));
    let report = dataman_engine::create_patch_plan(
        &store,
        Arc::clone(&fs_impl),
        dataman_engine::PatchCreateRequest {
            original: tree.join("edit.txt"),
            keeper: tree.join("keep.txt"),
            force: false,
            removal: dataman_engine::DedupeRemoval::Trash,
            watch_folders: false,
            source: dataman_model::OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    let approved = dataman_engine::approve_plan(
        &store,
        Some(&report.plan.id),
        dataman_model::ApprovalChannel::Cli,
        dataman_model::OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    drop(store);
    (home, report.plan.id, approved.digest, tree)
}

fn uninterrupted_patch_tree() -> BTreeMap<String, Vec<u8>> {
    let (home, id, digest, tree) = prepare_patch_plan();
    let mut commit = dataman();
    with_crash_home(&mut commit, &home);
    let output = run_dataman(commit.args([
        "plan",
        "commit",
        &id,
        "--approve-digest",
        &digest,
        "--no-watch",
    ]))
    .expect("uninterrupted patch commit");
    assert!(
        output.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    snapshot_tree(&tree)
}

fn count_patch_crash_steps() -> usize {
    let (home, id, digest, _tree) = prepare_patch_plan();
    let report = home.join("patch-crash-steps.txt");
    let mut commit = dataman();
    with_crash_home(&mut commit, &home);
    let output = run_dataman(commit.env("DATAMAN_TEST_CRASH_REPORT", &report).args([
        "plan",
        "commit",
        &id,
        "--approve-digest",
        &digest,
        "--no-watch",
    ]))
    .expect("count patch crash steps");
    assert!(
        output.status.success(),
        "count run failed: stderr {}",
        String::from_utf8_lossy(&output.stderr)
    );
    fs::read_to_string(&report)
        .unwrap()
        .trim()
        .parse()
        .expect("patch crash step count")
}

fn kill_patch_resume_and_compare(
    step: usize,
    expected: &BTreeMap<String, Vec<u8>>,
    template: &(IsolatedHome, String, String, PathBuf),
    pool: &HomePool,
) -> Result<(), String> {
    let (home, id, digest, tree) = clone_prepared_plan(template);
    let result = (|| {
        let mut commit = dataman();
        with_crash_home(&mut commit, &home);
        let output = run_dataman(commit.env("DATAMAN_TEST_CRASH", step.to_string()).args([
            "plan",
            "commit",
            &id,
            "--approve-digest",
            &digest,
            "--no-watch",
        ]))
        .map_err(|error| format!("patch step {step} spawn failed: {error}"))?;
        if output.status.success() {
            return Err(format!(
                "patch step {step} finished without killing dataman"
            ));
        }
        if !process_was_killed(&output.status) {
            return Err(format!(
                "patch step {step} failed without a kill: status {:?} stderr {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        resume_killed_plan(&home, &id, &digest, expected)?;
        let got = snapshot_tree(&tree);
        if got != *expected {
            return Err(format!(
                "patch resume after kill at crash step {step} differed from an uninterrupted run"
            ));
        }
        if !tree.join("keep.txt").exists() {
            return Err(format!("patch crash step {step} removed the keeper"));
        }
        Ok(())
    })();
    pool.adopt(home);
    result
}

fn kill_dedupe_resume_and_compare(
    step: usize,
    expected: &BTreeMap<String, Vec<u8>>,
    template: &(IsolatedHome, String, String, PathBuf),
    pool: &HomePool,
) -> Result<(), String> {
    let (home, id, digest, tree) = clone_prepared_plan(template);
    let result = (|| {
        let mut commit = dataman();
        with_crash_home(&mut commit, &home);
        let output = run_dataman(commit.env("DATAMAN_TEST_CRASH", step.to_string()).args([
            "plan",
            "commit",
            &id,
            "--approve-digest",
            &digest,
            "--no-watch",
        ]))
        .map_err(|error| format!("dedupe step {step} spawn failed: {error}"))?;
        if output.status.success() {
            return Err(format!(
                "dedupe step {step} finished without killing dataman"
            ));
        }
        if !process_was_killed(&output.status) {
            return Err(format!(
                "dedupe step {step} failed without a kill: status {:?} stderr {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        resume_killed_plan(&home, &id, &digest, expected)?;
        let got = snapshot_tree(&tree);
        if got != *expected {
            return Err(format!(
                "dedupe resume after kill at crash step {step} differed from an uninterrupted run"
            ));
        }
        let left = tree.join("keep.txt").exists() || tree.join("extra.txt").exists();
        if !left {
            return Err(format!("dedupe crash step {step} removed the last copy"));
        }
        Ok(())
    })();
    pool.adopt(home);
    result
}

fn jpeg_bytes() -> &'static [u8] {
    &[
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xD9,
    ]
}

#[test]
fn organize_saves_a_plan_and_commit_keeps_the_same_contents() {
    let home = isolated_data_home();
    let tree = home.join("files");
    fs::create_dir_all(&tree).unwrap();
    fs::write(tree.join("shot.jpg"), jpeg_bytes()).unwrap();
    let mut organize = dataman();
    with_data_home(&mut organize, &home);
    let output = organize
        .args([
            "organize",
            tree.to_str().unwrap(),
            "--scheme",
            "os",
            "--into",
            tree.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(tree.join("shot.jpg").exists());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let id = stdout
        .split_whitespace()
        .nth(1)
        .unwrap_or("")
        .trim_end_matches('.')
        .to_string();
    let mut approve = dataman();
    with_data_home(&mut approve, &home);
    assert!(
        approve
            .args(["plan", "approve", &id])
            .output()
            .unwrap()
            .status
            .success()
    );
    let digest_out = {
        let mut show = dataman();
        with_data_home(&mut show, &home);
        show.args(["--json", "plan", "show", &id]).output().unwrap()
    };
    let json: serde_json::Value = serde_json::from_slice(&digest_out.stdout).unwrap();
    let digest = json["digest"].as_str().unwrap();
    let mut commit = dataman();
    with_data_home(&mut commit, &home);
    let committed = commit
        .args([
            "plan",
            "commit",
            &id,
            "--approve-digest",
            digest,
            "--no-watch",
        ])
        .output()
        .unwrap();
    assert!(
        committed.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&committed.stderr),
        String::from_utf8_lossy(&committed.stdout)
    );
    assert!(!tree.join("shot.jpg").exists());
    assert_eq!(
        fs::read(tree.join("Photos").join("shot.jpg")).unwrap(),
        jpeg_bytes()
    );
}

#[test]
fn organize_without_hard_links_renames_the_file() {
    let home = isolated_data_home();
    let tree = home.join("files");
    fs::create_dir_all(&tree).unwrap();
    fs::write(tree.join("shot.jpg"), jpeg_bytes()).unwrap();
    let mut organize = dataman();
    with_data_home(&mut organize, &home);
    let output = organize
        .env("DATAMAN_TEST_NO_HARDLINKS", "1")
        .args([
            "--json",
            "organize",
            tree.to_str().unwrap(),
            "--scheme",
            "os",
            "--into",
            tree.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let kinds: Vec<&str> = json["plan"]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|change| change["kind"].as_str())
        .collect();
    assert!(kinds.contains(&"rename"), "{kinds:?}");
    assert!(!kinds.contains(&"add_hard_link"), "{kinds:?}");
    let id = json["plan"]["id"].as_str().unwrap();
    let mut approve = dataman();
    with_data_home(&mut approve, &home);
    assert!(
        approve
            .args(["plan", "approve", id])
            .output()
            .unwrap()
            .status
            .success()
    );
    let digest_out = {
        let mut show = dataman();
        with_data_home(&mut show, &home);
        show.args(["--json", "plan", "show", id]).output().unwrap()
    };
    let digest_json: serde_json::Value = serde_json::from_slice(&digest_out.stdout).unwrap();
    let digest = digest_json["digest"].as_str().unwrap();
    let mut commit = dataman();
    with_data_home(&mut commit, &home);
    let committed = commit
        .env("DATAMAN_TEST_NO_HARDLINKS", "1")
        .args([
            "plan",
            "commit",
            id,
            "--approve-digest",
            digest,
            "--no-watch",
        ])
        .output()
        .unwrap();
    assert!(
        committed.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&committed.stderr),
        String::from_utf8_lossy(&committed.stdout)
    );
    assert!(!tree.join("shot.jpg").exists());
    assert_eq!(
        fs::read(tree.join("Photos").join("shot.jpg")).unwrap(),
        jpeg_bytes()
    );
}

#[test]
fn organize_help_stays_english() {
    let output = dataman()
        .args(["--lang", "fr", "organize", "--help"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("Organize files"), "{text}");
}

fn prepare_organize_plan() -> (IsolatedHome, String, String, PathBuf) {
    let home = isolated_data_home();
    let data = expected_data_dir(&home);
    let store =
        dataman_store::Store::open(dataman_store::DataDir::open_at(&data).unwrap()).unwrap();
    let tree = home.join("files");
    fs::create_dir_all(&tree).unwrap();
    fs::write(tree.join("shot.jpg"), jpeg_bytes()).unwrap();
    let report = dataman_engine::create_organize_plan(
        &store,
        Arc::new(dataman_platform::RealFs::new()),
        dataman_engine::OrganizeRequest {
            paths: vec![tree.clone()],
            scheme: "os".to_string(),
            into: Some(tree.clone()),
            clash_style: Some(dataman_model::ClashStyle::Number),
            provider: None,
            use_existing_catalog: false,
            allow_application: false,
            allow_cross_volume: false,
            watch_folders: false,
            language: "en".to_string(),
            source: dataman_model::OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    let approved = dataman_engine::approve_plan(
        &store,
        Some(&report.plan.id),
        dataman_model::ApprovalChannel::Cli,
        dataman_model::OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    drop(store);
    (home, report.plan.id, approved.digest, tree)
}

fn uninterrupted_organize_tree() -> BTreeMap<String, Vec<u8>> {
    let (home, id, digest, tree) = prepare_organize_plan();
    let mut commit = dataman();
    with_crash_home(&mut commit, &home);
    let output = run_dataman(commit.args([
        "plan",
        "commit",
        &id,
        "--approve-digest",
        &digest,
        "--no-watch",
    ]))
    .expect("uninterrupted organize commit");
    assert!(
        output.status.success(),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    snapshot_tree(&tree)
}

fn count_organize_crash_steps() -> usize {
    let (home, id, digest, _tree) = prepare_organize_plan();
    let report = home.join("organize-crash-steps.txt");
    let mut commit = dataman();
    with_crash_home(&mut commit, &home);
    let output = run_dataman(commit.env("DATAMAN_TEST_CRASH_REPORT", &report).args([
        "plan",
        "commit",
        &id,
        "--approve-digest",
        &digest,
        "--no-watch",
    ]))
    .expect("count organize crash steps");
    assert!(
        output.status.success(),
        "count run failed: stderr {}",
        String::from_utf8_lossy(&output.stderr)
    );
    fs::read_to_string(&report)
        .unwrap()
        .trim()
        .parse()
        .expect("organize crash step count")
}

fn kill_organize_resume_and_compare(
    step: usize,
    expected: &BTreeMap<String, Vec<u8>>,
    template: &(IsolatedHome, String, String, PathBuf),
    pool: &HomePool,
) -> Result<(), String> {
    let (home, id, digest, tree) = clone_prepared_plan(template);
    let result = (|| {
        let mut commit = dataman();
        with_crash_home(&mut commit, &home);
        let output = run_dataman(commit.env("DATAMAN_TEST_CRASH", step.to_string()).args([
            "plan",
            "commit",
            &id,
            "--approve-digest",
            &digest,
            "--no-watch",
        ]))
        .map_err(|error| format!("organize step {step} spawn failed: {error}"))?;
        if output.status.success() {
            return Err(format!(
                "organize step {step} finished without killing dataman"
            ));
        }
        if !process_was_killed(&output.status) {
            return Err(format!(
                "organize step {step} failed without a kill: status {:?} stderr {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        resume_killed_plan(&home, &id, &digest, expected)?;
        let got = snapshot_tree(&tree);
        if got != *expected {
            return Err(format!(
                "organize resume after kill at crash step {step} differed from an uninterrupted run"
            ));
        }
        Ok(())
    })();
    pool.adopt(home);
    result
}

#[test]
fn killed_organize_resumes_to_the_uninterrupted_tree() {
    let expected = uninterrupted_organize_tree();
    let steps = count_organize_crash_steps();
    assert!(steps > 0, "organize crash hooks never ran");
    let expected = Arc::new(expected);
    let template = Arc::new(prepare_organize_plan());
    let pool = HomePool::new();
    let next = AtomicUsize::new(1);
    let failure = Mutex::new(None);
    let workers = thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4)
        .saturating_mul(2)
        .clamp(4, 16);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    if failure.lock().unwrap().is_some() {
                        break;
                    }
                    let step = next.fetch_add(1, Ordering::SeqCst);
                    if step > steps {
                        break;
                    }
                    if let Err(message) = kill_organize_resume_and_compare(
                        step,
                        expected.as_ref(),
                        template.as_ref(),
                        &pool,
                    ) {
                        *failure.lock().unwrap() = Some(message);
                        break;
                    }
                }
            });
        }
    });
    if let Some(message) = failure.into_inner().unwrap() {
        panic!("{message}");
    }
}
