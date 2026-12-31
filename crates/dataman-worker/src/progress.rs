//! Latest progress snapshot. Workers overwrite one slot.

use std::path::PathBuf;
use std::time::Duration;

/// User choice after a read has been stuck for 30 seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StuckChoice {
    /// Keep waiting for the current read.
    KeepWaiting,
    /// Record the file as timed out and replace its worker.
    SkipFile,
    /// Stop using this device.
    SkipDevice,
}

/// Prompt shown after a read has been stuck for 30 seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StuckPrompt {
    /// Device label or key.
    pub device: String,
    /// File currently stuck, if known.
    pub path: Option<PathBuf>,
    /// How long the read has been stuck.
    pub waited: Duration,
}

/// A device whose current read has made no progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingDevice {
    /// Device label or key.
    pub device: String,
    /// How long the current read has been waiting.
    pub waited: Duration,
}

/// Progress of one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceProgress {
    /// Stable device key.
    pub key: String,
    /// Display name.
    pub label: String,
    /// Files finished on this device.
    pub files_done: u64,
    /// True when the device is marked unavailable.
    pub unavailable: bool,
}

/// Latest progress. A slow front end reads this slot; it never blocks workers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    /// Files finished.
    pub files_done: u64,
    /// Bytes read.
    pub bytes_read: u64,
    /// Files currently being read.
    pub current: Vec<PathBuf>,
    /// Devices waiting on a stuck read.
    pub waiting: Vec<WaitingDevice>,
    /// Prompt to show, if any.
    pub stuck_prompt: Option<StuckPrompt>,
    /// Per-device totals.
    pub devices: Vec<DeviceProgress>,
    /// True after [`crate::WorkerPool::cancel`].
    pub cancelled: bool,
}
