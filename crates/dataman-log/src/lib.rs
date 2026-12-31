//! Structured compressed logs, redaction, and crash reports.
//!
//! Each running dataman writes its own JSON-lines file under `logs/`. The
//! current file stays plain text and is flushed every second, so a kill loses
//! at most the last second. Closed files are gzip-compressed. Leftover files
//! from a crash are compressed at the next start. Local logs include file
//! paths; [`export_logs`] replaces those names before a log leaves the machine.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod crash;
mod error;
mod export;
mod writer;

pub use crash::{CrashReport, install_panic_hook, write_crash_report};
pub use dataman_model::SecretString;
pub use error::LogError;
pub use export::{ExportPreview, export_logs, redact_text};
pub use writer::{
    DEFAULT_QUEUE_CAPACITY, FLUSH_INTERVAL, LogGuard, LogOptions, MAX_FILE_BYTES, init, init_with,
};
