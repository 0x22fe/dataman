//! Shared catalog control: pause, cancel, progress and stuck-read choices.
//!
//! The UI thread never waits on this type. It reads the latest progress slot
//! and sends choices without blocking the workers.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dataman_analyze::CancelToken;
use dataman_worker::{Progress, StuckChoice, WorkerPool};

/// Stage of a catalog run shown on the progress screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CatalogStage {
    /// Listing names and metadata. Totals are not known yet.
    #[default]
    Listing,
    /// Reading file contents. Totals are known.
    Analyzing,
    /// The run finished, failed or was cancelled.
    Done,
}

/// Latest catalog progress. Workers and the catalog thread overwrite one slot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CatalogProgress {
    /// Current stage.
    pub stage: CatalogStage,
    /// Files seen so far.
    pub files_done: u64,
    /// Bytes seen so far.
    pub bytes_done: u64,
    /// Files expected after listing, if known.
    pub files_total: Option<u64>,
    /// Bytes expected after listing, if known.
    pub bytes_total: Option<u64>,
    /// Bytes per second, if a speed can be measured.
    pub bytes_per_second: Option<f64>,
    /// Seconds left, only after listing has finished.
    pub seconds_left: Option<u64>,
    /// File currently being listed or read.
    pub current_file: Option<String>,
    /// Devices waiting on a stuck read.
    pub waiting: Vec<(String, u64)>,
    /// Stuck-read prompt, if the user must choose.
    pub stuck: Option<StuckPromptView>,
    /// Recent errors.
    pub errors: Vec<String>,
    /// Files that failed.
    pub files_failed: u64,
    /// True while the run is paused.
    pub paused: bool,
    /// True after cancel.
    pub cancelled: bool,
}

/// Stuck-read prompt shown after 30 seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StuckPromptView {
    /// Device label.
    pub device: String,
    /// File currently stuck, if known.
    pub path: Option<String>,
    /// Seconds already waited.
    pub waited_seconds: u64,
}

/// Pause, cancel, progress and stuck-read choices for one catalog run.
#[derive(Clone)]
pub struct CatalogControl {
    inner: Arc<Inner>,
}

struct Inner {
    cancel: CancelToken,
    paused: AtomicBool,
    progress: Mutex<CatalogProgress>,
    pool: Mutex<Option<Arc<WorkerPool>>>,
    started: Instant,
    last_bytes: Mutex<(Instant, u64)>,
}

impl CatalogControl {
    /// Control that uses `cancel` as its cancel flag.
    #[must_use]
    pub fn new(cancel: CancelToken) -> Self {
        Self {
            inner: Arc::new(Inner {
                cancel,
                paused: AtomicBool::new(false),
                progress: Mutex::new(CatalogProgress::default()),
                pool: Mutex::new(None),
                started: Instant::now(),
                last_bytes: Mutex::new((Instant::now(), 0)),
            }),
        }
    }

    /// Cancel token shared with analysis.
    #[must_use]
    pub fn cancel_token(&self) -> CancelToken {
        self.inner.cancel.clone()
    }

    /// True after [`CatalogControl::cancel`].
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancel.is_cancelled()
    }

    /// Acknowledge cancel at once. Never waits for a catalog lock.
    pub fn cancel(&self) {
        self.inner.cancel.cancel();
        if let Ok(pool) = self.inner.pool.try_lock()
            && let Some(pool) = pool.as_ref()
        {
            pool.cancel();
        }
        self.update_now(|progress| {
            progress.cancelled = true;
        });
    }

    /// Pause after the current listing step or analysis batch.
    ///
    /// The paused flag is atomic, so the UI thread can call this without
    /// waiting for a progress update that is already in flight.
    pub fn pause(&self) {
        self.inner.paused.store(true, Ordering::SeqCst);
        self.update_now(|progress| {
            progress.paused = true;
        });
    }

    /// Resume a paused run. Never waits for a catalog lock.
    pub fn resume(&self) {
        self.inner.paused.store(false, Ordering::SeqCst);
        self.update_now(|progress| {
            progress.paused = false;
        });
    }

    /// True while paused.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.inner.paused.load(Ordering::SeqCst)
    }

    /// Wait while paused. Returns false when cancelled.
    #[must_use]
    pub fn wait_if_paused(&self) -> bool {
        while self.is_paused() {
            if self.is_cancelled() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        !self.is_cancelled()
    }

    /// Remember the worker pool so stuck-read choices can reach it.
    pub fn set_pool(&self, pool: Arc<WorkerPool>) {
        if let Ok(mut slot) = self.inner.pool.lock() {
            *slot = Some(pool);
        }
    }

    /// Drop the worker pool after analysis.
    pub fn clear_pool(&self) {
        if let Ok(mut slot) = self.inner.pool.lock() {
            *slot = None;
        }
    }

    /// Apply a stuck-read choice to `device`. Never waits for a catalog lock.
    pub fn decide_stuck(&self, device: &str, choice: StuckChoice) {
        if let Ok(pool) = self.inner.pool.try_lock()
            && let Some(pool) = pool.as_ref()
        {
            pool.decide_stuck(device, choice);
        }
        self.update_now(|progress| {
            progress.stuck = None;
        });
    }

    /// Latest progress snapshot.
    #[must_use]
    pub fn progress(&self) -> CatalogProgress {
        let mut progress = self
            .inner
            .progress
            .try_lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        progress.paused = self.is_paused();
        progress.cancelled = self.is_cancelled();
        progress
    }

    /// Record listing or analysis counters.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &self,
        stage: CatalogStage,
        files_done: u64,
        bytes_done: u64,
        files_failed: u64,
        current: Option<&PathBuf>,
        files_total: Option<u64>,
        bytes_total: Option<u64>,
    ) {
        let speed = self.speed(bytes_done);
        let seconds_left = match (stage, bytes_total, speed) {
            (CatalogStage::Analyzing, Some(total), Some(rate))
                if rate > 0.0 && total > bytes_done =>
            {
                Some(((total - bytes_done) as f64 / rate).ceil() as u64)
            }
            _ => None,
        };
        let worker = self.worker_progress();
        self.update(|progress| {
            progress.stage = stage;
            progress.files_done = files_done;
            progress.bytes_done = bytes_done;
            progress.files_failed = files_failed;
            progress.files_total = files_total;
            progress.bytes_total = bytes_total;
            progress.bytes_per_second = speed;
            progress.seconds_left = seconds_left;
            progress.current_file = current.map(|path| path.display().to_string());
            progress.paused = self.is_paused();
            progress.cancelled = self.is_cancelled();
            if let Some(worker) = worker {
                progress.waiting = worker
                    .waiting
                    .iter()
                    .map(|device| (device.device.clone(), device.waited.as_secs()))
                    .collect();
                progress.stuck = worker.stuck_prompt.map(|prompt| StuckPromptView {
                    device: prompt.device,
                    path: prompt.path.map(|path| path.display().to_string()),
                    waited_seconds: prompt.waited.as_secs(),
                });
                if progress.current_file.is_none() {
                    progress.current_file = worker
                        .current
                        .first()
                        .map(|path| path.display().to_string());
                }
            }
        });
    }

    /// Append an error shown on the progress screen.
    pub fn push_error(&self, message: String) {
        self.update(|progress| {
            progress.errors.push(message);
            if progress.errors.len() > 20 {
                progress.errors.remove(0);
            }
        });
    }

    /// Mark the run finished.
    pub fn finish(&self) {
        self.update(|progress| {
            progress.stage = CatalogStage::Done;
            progress.paused = false;
        });
        self.clear_pool();
    }

    fn update(&self, edit: impl FnOnce(&mut CatalogProgress)) {
        if let Ok(mut progress) = self.inner.progress.lock() {
            edit(&mut progress);
        }
    }

    /// Update progress from the UI thread. A busy lock is left for the next poll.
    fn update_now(&self, edit: impl FnOnce(&mut CatalogProgress)) {
        if let Ok(mut progress) = self.inner.progress.try_lock() {
            edit(&mut progress);
        }
    }

    fn worker_progress(&self) -> Option<Progress> {
        self.inner
            .pool
            .lock()
            .ok()
            .and_then(|pool| pool.as_ref().map(|pool| pool.progress()))
    }

    fn speed(&self, bytes_done: u64) -> Option<f64> {
        let elapsed = self.inner.started.elapsed().as_secs_f64();
        if elapsed <= 0.0 {
            return None;
        }
        if let Ok(mut last) = self.inner.last_bytes.lock() {
            *last = (Instant::now(), bytes_done);
        }
        Some(bytes_done as f64 / elapsed)
    }
}

#[cfg(test)]
mod tests {
    use super::CatalogControl;
    use dataman_analyze::CancelToken;
    use std::time::{Duration, Instant};

    #[test]
    fn pause_and_cancel_return_while_progress_is_locked() {
        let control = CatalogControl::new(CancelToken::new());
        let _guard = control.inner.progress.lock().expect("progress lock");
        let started = Instant::now();
        control.pause();
        control.cancel();
        assert!(control.is_paused());
        assert!(control.is_cancelled());
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "pause and cancel waited {:?}",
            started.elapsed()
        );
        let progress = control.progress();
        assert!(progress.paused);
        assert!(progress.cancelled);
    }
}
