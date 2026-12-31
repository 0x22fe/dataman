//! Test-only crash points. Inactive unless `DATAMAN_TEST_CRASH` is set.
//!
//! The kill-at-every-step tests set that variable to a step number. When the
//! process reaches that step it is killed, so Drop does not run.
//! `DATAMAN_TEST_CRASH_REPORT` asks a finished run to record how many steps it
//! reached.

use std::sync::atomic::{AtomicUsize, Ordering};

static STEP: AtomicUsize = AtomicUsize::new(0);

/// Abort before a journal write when the test crash step matches.
pub fn before_journal_write() {
    hit();
}

/// Abort after a journal write when the test crash step matches.
pub fn after_journal_write() {
    hit();
}

/// Abort before a file change when the test crash step matches.
pub fn before_file_change() {
    hit();
}

/// Abort after a file change when the test crash step matches.
pub fn after_file_change() {
    hit();
}

/// How many crash steps this process has reached.
#[must_use]
pub fn crash_steps_seen() -> usize {
    STEP.load(Ordering::SeqCst)
}

fn hit() {
    let crash = std::env::var("DATAMAN_TEST_CRASH").ok();
    let report = std::env::var_os("DATAMAN_TEST_CRASH_REPORT").is_some();
    if crash.is_none() && !report {
        return;
    }
    let seen = STEP.fetch_add(1, Ordering::SeqCst) + 1;
    if crash.and_then(|spec| spec.parse::<usize>().ok()) == Some(seen) {
        dataman_platform::abort_process();
    }
}
