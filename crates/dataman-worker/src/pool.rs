//! Per-device worker pool.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use dataman_analyze::{
    AnalyzeError, CancelToken, MemoryBudget, ReadCounter, analyze_file_with_retry,
};
use dataman_platform::{DeviceInfo, FileSystem};

use crate::config::WorkerConfig;
use crate::progress::{DeviceProgress, Progress, StuckChoice, StuckPrompt, WaitingDevice};
use crate::schedule::{ReaderPlan, reader_plan};

/// Failure to queue work. The front end never waits: a full queue is "busy".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SubmitError {
    /// The device queue is full.
    #[error("busy")]
    Busy,
    /// The device is not registered.
    #[error("unknown device {0}")]
    UnknownDevice(String),
    /// The device was marked unavailable after stuck reads.
    #[error("device {0} is unavailable")]
    Unavailable(String),
    /// The pool has been cancelled or shut down.
    #[error("cancelled")]
    Cancelled,
}

/// Outcome of one analysis job.
#[derive(Debug)]
pub struct JobResult {
    /// Device that ran the job.
    pub device: String,
    /// Path that was analyzed.
    pub path: PathBuf,
    /// Analysis, when it succeeded.
    pub analysis: Option<dataman_analyze::Analysis>,
    /// Error text, when it failed.
    pub error: Option<String>,
    /// True when the file was recorded as timed out.
    pub timed_out: bool,
}

struct Job {
    path: PathBuf,
}

struct WorkerSlot {
    started: Mutex<Option<(Instant, PathBuf)>>,
    generation: AtomicU64,
}

struct DeviceState {
    info: DeviceInfo,
    fs: Arc<dyn FileSystem>,
    plan: ReaderPlan,
    jobs_tx: SyncSender<Job>,
    jobs_rx: Arc<Mutex<Receiver<Job>>>,
    pending: Arc<Mutex<Vec<Job>>>,
    slots: Mutex<Vec<Arc<WorkerSlot>>>,
    files_done: AtomicU64,
    stuck_workers: AtomicU32,
    unavailable: AtomicBool,
    skip_file: AtomicBool,
    keep_waiting: AtomicBool,
    readers: AtomicU32,
    last_speed: Mutex<Option<f64>>,
}

struct Inner {
    config: WorkerConfig,
    budget: MemoryBudget,
    cancel: CancelToken,
    devices: Mutex<HashMap<String, Arc<DeviceState>>>,
    results_tx: Mutex<Option<mpsc::Sender<JobResult>>>,
    results_rx: Mutex<Receiver<JobResult>>,
    progress: Mutex<Progress>,
    bytes_read: AtomicU64,
    files_done: AtomicU64,
    watchdog_stop: AtomicBool,
    counter: ReadCounter,
}

/// Thread pool with one queue per device.
pub struct WorkerPool {
    inner: Arc<Inner>,
    watchdog: Mutex<Option<JoinHandle<()>>>,
}

impl WorkerPool {
    /// Start a pool. Call [`WorkerPool::add_device`] before submitting work.
    #[must_use]
    pub fn new(config: WorkerConfig) -> Self {
        let (results_tx, results_rx) = mpsc::channel();
        let inner = Arc::new(Inner {
            budget: MemoryBudget::new(config.memory_limit_bytes),
            config,
            cancel: CancelToken::new(),
            devices: Mutex::new(HashMap::new()),
            results_tx: Mutex::new(Some(results_tx)),
            results_rx: Mutex::new(results_rx),
            progress: Mutex::new(Progress::default()),
            bytes_read: AtomicU64::new(0),
            files_done: AtomicU64::new(0),
            watchdog_stop: AtomicBool::new(false),
            counter: ReadCounter::new(),
        });
        let watch = Arc::clone(&inner);
        let handle = thread::Builder::new()
            .name("dataman-watchdog".to_string())
            .spawn(move || watchdog_loop(watch))
            .ok();
        Self {
            inner,
            watchdog: Mutex::new(handle),
        }
    }

    /// Opens recorded by analysis. Used by the read-count test.
    #[must_use]
    pub fn read_counter(&self) -> ReadCounter {
        self.inner.counter.clone()
    }

    /// Register a device and start its workers.
    pub fn add_device(&self, info: DeviceInfo, fs: Arc<dyn FileSystem>) {
        let plan = reader_plan(&info);
        let (jobs_tx, jobs_rx) = mpsc::sync_channel(self.inner.config.queue_limit);
        let state = Arc::new(DeviceState {
            info: info.clone(),
            fs,
            plan,
            jobs_tx,
            jobs_rx: Arc::new(Mutex::new(jobs_rx)),
            pending: Arc::new(Mutex::new(Vec::new())),
            slots: Mutex::new(Vec::new()),
            files_done: AtomicU64::new(0),
            stuck_workers: AtomicU32::new(0),
            unavailable: AtomicBool::new(false),
            skip_file: AtomicBool::new(false),
            keep_waiting: AtomicBool::new(false),
            readers: AtomicU32::new(0),
            last_speed: Mutex::new(None),
        });
        let start = plan.start_readers();
        if let Ok(mut devices) = self.inner.devices.lock() {
            devices.insert(info.stable_key.clone(), Arc::clone(&state));
        }
        for _ in 0..start {
            spawn_worker(&self.inner, &state);
        }
    }

    /// Queue `path` on `device`. Never blocks. A full queue returns [`SubmitError::Busy`].
    ///
    /// # Errors
    ///
    /// Returns [`SubmitError`] when the queue is full, the device is unknown or
    /// unavailable, or the pool is cancelled.
    pub fn try_submit(&self, device: &str, path: PathBuf) -> Result<(), SubmitError> {
        if self.inner.cancel.is_cancelled() {
            return Err(SubmitError::Cancelled);
        }
        let state = self.device(device)?;
        if state.unavailable.load(Ordering::SeqCst) {
            return Err(SubmitError::Unavailable(device.to_string()));
        }
        match state.jobs_tx.try_send(Job { path }) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err(SubmitError::Busy),
            Err(TrySendError::Disconnected(_)) => Err(SubmitError::Cancelled),
        }
    }

    /// Acknowledge cancel at once. In-flight reads stop within 1 MB.
    ///
    /// The cancel flag is atomic. A busy progress lock is left for the next
    /// progress read, so the UI thread never waits here.
    pub fn cancel(&self) {
        self.inner.cancel.cancel();
        if let Ok(mut progress) = self.inner.progress.try_lock() {
            progress.cancelled = true;
        }
    }

    /// Latest progress snapshot.
    #[must_use]
    pub fn progress(&self) -> Progress {
        self.inner
            .progress
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    /// Apply a choice from the 30-second stuck prompt.
    pub fn decide_stuck(&self, device: &str, choice: StuckChoice) {
        let Ok(state) = self.device(device) else {
            return;
        };
        match choice {
            StuckChoice::KeepWaiting => {
                state.keep_waiting.store(true, Ordering::SeqCst);
            }
            StuckChoice::SkipFile => {
                state.skip_file.store(true, Ordering::SeqCst);
            }
            StuckChoice::SkipDevice => {
                state.unavailable.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Take finished jobs without blocking.
    #[must_use]
    pub fn drain_results(&self) -> Vec<JobResult> {
        let mut out = Vec::new();
        if let Ok(rx) = self.inner.results_rx.lock() {
            while let Ok(result) = rx.try_recv() {
                out.push(result);
            }
        }
        out
    }

    /// Stop the pool. Hung reads are left behind; this never waits for them.
    pub fn shutdown(&self) {
        self.cancel();
        self.inner.watchdog_stop.store(true, Ordering::SeqCst);
        if let Ok(mut tx) = self.inner.results_tx.lock() {
            *tx = None;
        }
        if let Ok(devices) = self.inner.devices.lock() {
            for device in devices.values() {
                device.unavailable.store(true, Ordering::SeqCst);
            }
        }
        if let Ok(mut watchdog) = self.watchdog.lock()
            && let Some(handle) = watchdog.take()
        {
            let _ = handle.join();
        }
        // Do not join worker threads: a stuck OS read cannot be cancelled.
    }

    fn device(&self, key: &str) -> Result<Arc<DeviceState>, SubmitError> {
        self.inner
            .devices
            .lock()
            .ok()
            .and_then(|devices| devices.get(key).cloned())
            .ok_or_else(|| SubmitError::UnknownDevice(key.to_string()))
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn spawn_worker(inner: &Arc<Inner>, state: &Arc<DeviceState>) {
    let slot = Arc::new(WorkerSlot {
        started: Mutex::new(None),
        generation: AtomicU64::new(1),
    });
    if let Ok(mut slots) = state.slots.lock() {
        slots.push(Arc::clone(&slot));
    }
    state.readers.fetch_add(1, Ordering::SeqCst);
    let inner = Arc::clone(inner);
    let state = Arc::clone(state);
    let _ = thread::Builder::new()
        .name(format!("dataman-{}", state.info.stable_key))
        .spawn(move || worker_loop(inner, state, slot));
}

fn worker_loop(inner: Arc<Inner>, state: Arc<DeviceState>, slot: Arc<WorkerSlot>) {
    let generation = slot.generation.load(Ordering::SeqCst);
    while !inner.cancel.is_cancelled() && !state.unavailable.load(Ordering::SeqCst) {
        if slot.generation.load(Ordering::SeqCst) != generation {
            break;
        }
        let Some(job) = next_job(&state) else {
            thread::sleep(Duration::from_millis(10));
            continue;
        };
        if let Ok(mut started) = slot.started.lock() {
            *started = Some((Instant::now(), job.path.clone()));
        }
        publish_current(&inner, &job.path, true);
        let started_at = Instant::now();
        let outcome = analyze_file_with_retry(
            state.fs.as_ref(),
            &job.path,
            &inner.budget,
            &inner.cancel,
            Some(&inner.counter),
        );
        if slot.generation.load(Ordering::SeqCst) != generation {
            break;
        }
        if let Ok(mut started) = slot.started.lock() {
            *started = None;
        }
        publish_current(&inner, &job.path, false);
        let timed_out = state.skip_file.swap(false, Ordering::SeqCst);
        let result = if timed_out {
            JobResult {
                device: state.info.stable_key.clone(),
                path: job.path,
                analysis: None,
                error: Some("timed out".to_string()),
                timed_out: true,
            }
        } else {
            match outcome {
                Ok(analysis) => {
                    inner.bytes_read.fetch_add(analysis.size, Ordering::SeqCst);
                    maybe_adapt(&inner, &state, analysis.size, started_at.elapsed());
                    JobResult {
                        device: state.info.stable_key.clone(),
                        path: job.path,
                        analysis: Some(analysis),
                        error: None,
                        timed_out: false,
                    }
                }
                Err(AnalyzeError::Cancelled { .. }) => JobResult {
                    device: state.info.stable_key.clone(),
                    path: job.path,
                    analysis: None,
                    error: Some("cancelled".to_string()),
                    timed_out: false,
                },
                Err(error) => JobResult {
                    device: state.info.stable_key.clone(),
                    path: job.path,
                    analysis: None,
                    error: Some(error.to_string()),
                    timed_out: false,
                },
            }
        };
        state.files_done.fetch_add(1, Ordering::SeqCst);
        inner.files_done.fetch_add(1, Ordering::SeqCst);
        if let Ok(tx) = inner.results_tx.lock()
            && let Some(tx) = tx.as_ref()
        {
            let _ = tx.send(result);
        }
        refresh_progress(&inner, &state);
    }
}

fn next_job(state: &DeviceState) -> Option<Job> {
    if state.plan.folder_order() {
        if let Ok(rx) = state.jobs_rx.lock() {
            while let Ok(job) = rx.try_recv() {
                if let Ok(mut pending) = state.pending.lock() {
                    pending.push(job);
                }
            }
        }
        if let Ok(mut pending) = state.pending.lock() {
            pending.sort_by(|left, right| left.path.cmp(&right.path));
            if !pending.is_empty() {
                return Some(pending.remove(0));
            }
        }
        return None;
    }
    state.jobs_rx.lock().ok()?.try_recv().ok()
}

fn maybe_adapt(inner: &Arc<Inner>, state: &Arc<DeviceState>, bytes: u64, elapsed: Duration) {
    let ReaderPlan::Unknown { max, .. } = state.plan else {
        return;
    };
    let secs = elapsed.as_secs_f64().max(0.001);
    let speed = bytes as f64 / secs;
    let mut last = match state.last_speed.lock() {
        Ok(guard) => guard,
        Err(_) => return,
    };
    let improved = last.is_none_or(|previous| speed > previous * 1.05);
    *last = Some(speed);
    drop(last);
    if improved {
        let current = state.readers.load(Ordering::SeqCst) as usize;
        if current < max {
            spawn_worker(inner, state);
        }
    }
}

fn publish_current(inner: &Inner, path: &Path, add: bool) {
    if let Ok(mut progress) = inner.progress.lock() {
        if add {
            progress.current.push(path.to_path_buf());
        } else {
            progress.current.retain(|current| current != path);
        }
        progress.bytes_read = inner.bytes_read.load(Ordering::SeqCst);
        progress.files_done = inner.files_done.load(Ordering::SeqCst);
    }
}

fn refresh_progress(inner: &Inner, state: &DeviceState) {
    if let Ok(mut progress) = inner.progress.lock() {
        progress.bytes_read = inner.bytes_read.load(Ordering::SeqCst);
        progress.files_done = inner.files_done.load(Ordering::SeqCst);
        if let Some(device) = progress
            .devices
            .iter_mut()
            .find(|device| device.key == state.info.stable_key)
        {
            device.files_done = state.files_done.load(Ordering::SeqCst);
            device.unavailable = state.unavailable.load(Ordering::SeqCst);
        } else {
            progress.devices.push(DeviceProgress {
                key: state.info.stable_key.clone(),
                label: state
                    .info
                    .label
                    .clone()
                    .unwrap_or_else(|| state.info.stable_key.clone()),
                files_done: state.files_done.load(Ordering::SeqCst),
                unavailable: state.unavailable.load(Ordering::SeqCst),
            });
        }
    }
}

fn watchdog_loop(inner: Arc<Inner>) {
    while !inner.watchdog_stop.load(Ordering::SeqCst) && !inner.cancel.is_cancelled() {
        thread::sleep(Duration::from_millis(50));
        tick_watchdog(&inner);
    }
}

fn tick_watchdog(inner: &Arc<Inner>) {
    let devices = inner
        .devices
        .lock()
        .map(|guard| guard.values().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let mut waiting = Vec::new();
    let mut prompt = None;
    for device in devices {
        if device.unavailable.load(Ordering::SeqCst) {
            continue;
        }
        let slots = device
            .slots
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        for slot in slots {
            let started = slot.started.lock().ok().and_then(|guard| guard.clone());
            let Some((since, path)) = started else {
                continue;
            };
            let waited = since.elapsed();
            let label = device
                .info
                .label
                .clone()
                .unwrap_or_else(|| device.info.stable_key.clone());
            if waited >= inner.config.wait_notice {
                waiting.push(WaitingDevice {
                    device: label,
                    waited,
                });
            }
            if waited >= inner.config.stuck_prompt && !device.keep_waiting.load(Ordering::SeqCst) {
                prompt = Some(StuckPrompt {
                    device: device.info.stable_key.clone(),
                    path: Some(path.clone()),
                    waited,
                });
            }
            let skip = device.skip_file.load(Ordering::SeqCst);
            if waited >= inner.config.stuck_read || skip {
                replace_stuck_worker(inner, &device, &slot, &path);
            }
        }
    }
    if let Ok(mut snapshot) = inner.progress.lock() {
        snapshot.waiting = waiting;
        snapshot.stuck_prompt = prompt;
    }
}

fn replace_stuck_worker(
    inner: &Arc<Inner>,
    device: &Arc<DeviceState>,
    slot: &WorkerSlot,
    path: &Path,
) {
    slot.generation.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut started) = slot.started.lock() {
        *started = None;
    }
    device.skip_file.store(false, Ordering::SeqCst);
    if let Ok(tx) = inner.results_tx.lock()
        && let Some(tx) = tx.as_ref()
    {
        let _ = tx.send(JobResult {
            device: device.info.stable_key.clone(),
            path: path.to_path_buf(),
            analysis: None,
            error: Some("timed out".to_string()),
            timed_out: true,
        });
    }
    device.files_done.fetch_add(1, Ordering::SeqCst);
    inner.files_done.fetch_add(1, Ordering::SeqCst);
    let stuck = device.stuck_workers.fetch_add(1, Ordering::SeqCst) + 1;
    if stuck >= inner.config.max_stuck_workers {
        device.unavailable.store(true, Ordering::SeqCst);
        return;
    }
    spawn_worker(inner, device);
}
