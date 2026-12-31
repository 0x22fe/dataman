//! Test-only crash points. Inactive unless `DATAMAN_TEST_CRASH` is set.
//!
//! The kill-at-every-step tests set that variable to a step number. When the
//! process reaches that step it aborts, so Drop does not run.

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

fn hit() {
    let Ok(spec) = std::env::var("DATAMAN_TEST_CRASH") else {
        return;
    };
    let Ok(want) = spec.parse::<usize>() else {
        return;
    };
    let seen = STEP.fetch_add(1, Ordering::SeqCst) + 1;
    if seen == want {
        std::process::abort();
    }
}
