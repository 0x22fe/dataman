//! Worker layer: one queue per device, cancellation, and stuck-read handling.
//!
//! A hung read on one device never blocks workers on another device. Cancel is
//! acknowledged at once. Progress is a single slot that workers overwrite.
//! Quitting never waits for a stuck read.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod config;
mod pool;
mod progress;
mod schedule;

pub use config::{
    DEFAULT_QUEUE_LIMIT, STUCK_PROMPT_AFTER, STUCK_WORKERS_BEFORE_UNAVAILABLE, WAIT_NOTICE_AFTER,
    WorkerConfig,
};
pub use pool::{JobResult, SubmitError, WorkerPool};
pub use progress::{DeviceProgress, Progress, StuckChoice, StuckPrompt, WaitingDevice};
pub use schedule::{ReaderPlan, reader_plan};

pub use dataman_analyze;
pub use dataman_model;
pub use dataman_platform;
