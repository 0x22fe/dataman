//! Crash reports written as soon as a panic happens.

use std::fs;
use std::io::Write;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use jiff::Timestamp;
use serde_json::{Map, json};

use crate::error::LogError;
use crate::writer::{create_private_file, process_stamp};

/// Folder used by the panic hook. Set when logging starts.
static CRASH_DIR: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

/// One crash report written under `logs/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashReport {
    /// Path of the report file.
    pub path: PathBuf,
}

/// Remember the logs folder and install a panic hook that writes a report.
///
/// The previous hook still runs after the report is written, so the process
/// keeps its usual panic output.
pub fn install_panic_hook(logs_dir: impl Into<PathBuf>) {
    let slot = CRASH_DIR.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = slot.lock() {
        *guard = Some(logs_dir.into());
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(dir) = crash_dir() {
            let _ = write_panic_report(&dir, info);
        }
        previous(info);
    }));
}

/// Write a crash report immediately.
///
/// `message` is stored as given. Callers must not pass a secret.
///
/// # Errors
///
/// Returns [`LogError`] when the report file cannot be created or written.
pub fn write_crash_report(
    logs_dir: &Path,
    message: &str,
    location: Option<&str>,
) -> Result<CrashReport, LogError> {
    fs::create_dir_all(logs_dir).map_err(|source| LogError::io(logs_dir, source))?;
    let stamp = process_stamp();
    let path = logs_dir.join(format!("crash-{}-{}.json", stamp.pid, stamp.start_ms));
    let mut body = Map::new();
    body.insert("time".to_string(), json!(Timestamp::now().to_string()));
    body.insert("pid".to_string(), json!(stamp.pid));
    body.insert("message".to_string(), json!(message));
    if let Some(location) = location {
        body.insert("location".to_string(), json!(location));
    }
    let text = serde_json::Value::Object(body).to_string();
    let mut file = create_private_file(&path)?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .and_then(|()| file.sync_all())
        .map_err(|source| LogError::io(&path, source))?;
    Ok(CrashReport { path })
}

fn crash_dir() -> Option<PathBuf> {
    CRASH_DIR
        .get()
        .and_then(|slot| slot.lock().ok())
        .and_then(|guard| guard.clone())
}

fn write_panic_report(logs_dir: &Path, info: &PanicHookInfo<'_>) -> Result<CrashReport, LogError> {
    let message = panic_message(info);
    let location = info.location().map(std::string::ToString::to_string);
    write_crash_report(logs_dir, &message, location.as_deref())
}

fn panic_message(info: &PanicHookInfo<'_>) -> String {
    if let Some(text) = info.payload().downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = info.payload().downcast_ref::<String>() {
        text.clone()
    } else {
        "panic".to_string()
    }
}
