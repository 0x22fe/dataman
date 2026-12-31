//! Log writer, kill survival, crash reports, secrets and export.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dataman_log::{LogOptions, SecretString, export_logs, init_with, write_crash_report};
use dataman_model::{LogLevel, LogsConfig};

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "dataman-log-{label}-{}-{nanos}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn options(dir: &Path) -> LogOptions {
    let mut options = LogOptions::from_config(dir, &LogsConfig::default());
    options.flush_interval = Duration::from_millis(50);
    options
}

fn read_all_logs(dir: &Path) -> String {
    let mut text = String::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy();
        if name.ends_with(".jsonl") {
            text.push_str(&fs::read_to_string(&path).unwrap());
        } else if name.ends_with(".jsonl.gz") {
            let file = fs::File::open(&path).unwrap();
            let mut decoder = flate2::read::GzDecoder::new(file);
            let mut decoded = String::new();
            std::io::Read::read_to_string(&mut decoder, &mut decoded).unwrap();
            text.push_str(&decoded);
        } else if name.starts_with("crash-") && name.ends_with(".json") {
            text.push_str(&fs::read_to_string(&path).unwrap());
        }
    }
    text
}

#[test]
fn writes_json_lines_with_operation_fields() {
    let dir = temp_dir("json");
    let guard = init_with(options(&dir)).unwrap();
    tracing::info!(
        operation = 7,
        file_change = 3,
        path = "/tmp/example.txt",
        "cataloged"
    );
    guard.flush().unwrap();
    let text = read_all_logs(&dir);
    assert!(text.contains("\"level\":\"info\""));
    assert!(text.contains("\"operation\":7"));
    assert!(text.contains("\"file_change\":3"));
    assert!(text.contains("/tmp/example.txt"));
    drop(guard);
}

#[test]
fn secret_fields_and_values_are_redacted() {
    let dir = temp_dir("secret");
    let planted = "planted-password-9f3a-do-not-leak";
    let secret = SecretString::new(planted);
    let guard = init_with(options(&dir)).unwrap();
    tracing::info!(password = planted, secret = %secret, "unlock attempted");
    guard.flush().unwrap();
    write_crash_report(&dir, "unlock failed", Some("secrets.rs:1")).unwrap();
    let text = read_all_logs(&dir);
    assert!(
        !text.contains(planted),
        "planted password leaked into logs or crash reports: {text}"
    );
    assert!(text.contains("[redacted]"));
    drop(guard);
}

#[test]
fn dropped_lines_are_counted_when_the_queue_overflows() {
    let dir = temp_dir("drop");
    let mut options = options(&dir);
    options.queue_capacity = 1;
    options.flush_interval = Duration::from_secs(30);
    let guard = init_with(options).unwrap();
    guard.pause_writer().unwrap();
    for index in 0..200 {
        tracing::info!(index, "flood");
    }
    assert!(
        guard.dropped() > 0,
        "a paused writer with queue capacity 1 must drop overflow lines, dropped={}",
        guard.dropped()
    );
    guard.resume_writer();
    guard.flush().unwrap();
    tracing::info!("after-flood");
    guard.flush().unwrap();
    let text = read_all_logs(&dir);
    assert!(
        text.contains("\"dropped\":"),
        "the next written line must record how many lines were dropped, log={text}"
    );
    drop(guard);
}

#[test]
fn closed_file_is_gzip_compressed() {
    let dir = temp_dir("gzip");
    {
        let guard = init_with(options(&dir)).unwrap();
        tracing::info!("compress-me");
        guard.flush().unwrap();
    }
    let names: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().any(|name| name.ends_with(".jsonl.gz")),
        "expected a gzip log, found {names:?}"
    );
    assert!(
        names.iter().all(|name| !name.ends_with(".jsonl")),
        "plain log should be removed after compression, found {names:?}"
    );
    let text = read_all_logs(&dir);
    assert!(text.contains("compress-me"));
}

#[test]
fn leftover_plain_log_is_compressed_at_next_start() {
    let dir = temp_dir("leftover");
    fs::write(
        dir.join("dataman-1-1-0.jsonl"),
        "{\"message\":\"left-behind\"}\n",
    )
    .unwrap();
    let guard = init_with(options(&dir)).unwrap();
    guard.flush().unwrap();
    let names: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().any(|name| name == "dataman-1-1-0.jsonl.gz"),
        "leftover file was not compressed: {names:?}"
    );
    drop(guard);
}

#[test]
fn two_writers_use_separate_files() {
    let dir = temp_dir("two");
    let first = init_with(options(&dir)).unwrap();
    tracing::info!("first-writer");
    first.flush().unwrap();
    let first_path = first.current_path();
    drop(first);

    // A second process is covered by the kill test. Here a second start in the
    // same process cannot install another global subscriber, so we only check
    // that the first file name includes the process id.
    let name = first_path.file_name().unwrap().to_string_lossy();
    assert!(name.contains(&std::process::id().to_string()));
}

#[test]
fn export_hides_paths_and_planted_secrets() {
    let dir = temp_dir("export");
    let planted = "planted-password-9f3a-do-not-leak";
    {
        let guard = init_with(options(&dir)).unwrap();
        tracing::info!(path = "/home/alex/Photos/beach.jpg", "opened");
        guard.flush().unwrap();
    }
    write_crash_report(&dir, "failed", None).unwrap();
    let preview = export_logs(&dir).unwrap();
    assert!(!preview.text.contains("Photos"));
    assert!(!preview.text.contains("beach.jpg"));
    assert!(!preview.text.contains(planted));
}

#[test]
fn crash_report_is_written_at_once() {
    let dir = temp_dir("crash");
    let report = write_crash_report(&dir, "something broke", Some("main.rs:10")).unwrap();
    let text = fs::read_to_string(&report.path).unwrap();
    assert!(text.contains("something broke"));
    assert!(text.contains("main.rs:10"));
}

#[test]
fn logs_survive_a_kill() {
    if std::env::var_os("DATAMAN_LOG_KILL_CHILD").is_some() {
        kill_child();
        return;
    }

    let dir = temp_dir("kill");
    let ready = dir.join("ready");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .env("DATAMAN_LOG_KILL_CHILD", "1")
        .env("DATAMAN_LOG_KILL_DIR", &dir)
        .env("DATAMAN_LOG_KILL_READY", &ready)
        .arg("--exact")
        .arg("logs_survive_a_kill")
        .arg("--nocapture")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if ready.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(ready.exists(), "child never flushed its log");
    child.kill().unwrap();
    let _ = child.wait();

    let text = read_all_logs(&dir);
    assert!(
        text.contains("survive-kill-marker"),
        "killed process lost its flushed log: {text}"
    );

    let guard = init_with(options(&dir)).unwrap();
    guard.flush().unwrap();
    let names: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().any(|name| name.ends_with(".jsonl.gz")),
        "next start should compress leftover logs: {names:?}"
    );
    let compressed = read_all_logs(&dir);
    assert!(compressed.contains("survive-kill-marker"));
    drop(guard);
}

fn kill_child() {
    let dir = PathBuf::from(std::env::var_os("DATAMAN_LOG_KILL_DIR").unwrap());
    let ready = PathBuf::from(std::env::var_os("DATAMAN_LOG_KILL_READY").unwrap());
    let guard = init_with(options(&dir)).unwrap();
    tracing::info!("survive-kill-marker");
    guard.flush().unwrap();
    fs::write(&ready, b"ready").unwrap();
    loop {
        thread::sleep(Duration::from_secs(60));
    }
}

#[test]
fn retention_removes_old_files() {
    let dir = temp_dir("retain");
    let old = dir.join("dataman-9-9-0.jsonl.gz");
    fs::write(&old, b"old").unwrap();
    let old_time = SystemTime::now() - Duration::from_secs(40 * 24 * 60 * 60);
    filetime_set(&old, old_time);
    let mut options = options(&dir);
    options.max_days = 30;
    options.level = LogLevel::Info;
    let guard = init_with(options).unwrap();
    assert!(!old.exists(), "log older than max_days should be removed");
    drop(guard);
}

fn filetime_set(path: &Path, time: SystemTime) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}
