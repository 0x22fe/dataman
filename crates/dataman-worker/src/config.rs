//! Worker-layer settings.

use std::time::Duration;

/// Show "Waiting for …" after this long with no read progress.
pub const WAIT_NOTICE_AFTER: Duration = Duration::from_secs(2);

/// Ask whether to keep waiting, skip the file, or skip the device.
pub const STUCK_PROMPT_AFTER: Duration = Duration::from_secs(30);

/// After this many replaced workers, the device is marked unavailable.
pub const STUCK_WORKERS_BEFORE_UNAVAILABLE: u32 = 4;

/// Default bound on each device queue.
pub const DEFAULT_QUEUE_LIMIT: usize = 1024;

/// Settings for [`crate::WorkerPool`].
#[derive(Debug, Clone)]
pub struct WorkerConfig {
    /// Shared analysis memory limit.
    pub memory_limit_bytes: u64,
    /// Seconds before a stuck read is recorded as timed out.
    pub stuck_read: Duration,
    /// When to report that a device is waiting.
    pub wait_notice: Duration,
    /// When to ask the user what to do about a stuck read.
    pub stuck_prompt: Duration,
    /// Bound on each device queue.
    pub queue_limit: usize,
    /// How many stuck workers a device may accumulate before it is unavailable.
    pub max_stuck_workers: u32,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            memory_limit_bytes: dataman_analyze::MemoryBudget::default().limit(),
            stuck_read: Duration::from_secs(300),
            wait_notice: WAIT_NOTICE_AFTER,
            stuck_prompt: STUCK_PROMPT_AFTER,
            queue_limit: DEFAULT_QUEUE_LIMIT,
            max_stuck_workers: STUCK_WORKERS_BEFORE_UNAVAILABLE,
        }
    }
}

impl WorkerConfig {
    /// Build settings from catalog config, keeping the plan's 2 s and 30 s notices.
    #[must_use]
    pub fn from_catalog(memory_limit_bytes: u64, stuck_read_seconds: u64) -> Self {
        Self {
            memory_limit_bytes,
            stuck_read: Duration::from_secs(stuck_read_seconds.max(1)),
            ..Self::default()
        }
    }
}
