//! Rotating JSON-lines writer with a bounded queue.

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dataman_model::{LogLevel, LogsConfig};
use flate2::Compression;
use flate2::write::GzEncoder;
use jiff::Timestamp;
use serde_json::{Map, Value, json};
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use tracing_subscriber::prelude::*;
use tracing_subscriber::registry::LookupSpan;

use crate::crash::install_panic_hook;
use crate::error::LogError;

/// Close a log file when it reaches this size.
pub const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// How often the current file is flushed to disk.
pub const FLUSH_INTERVAL: Duration = Duration::from_secs(1);
/// Default bounded queue size. Overflow drops lines.
pub const DEFAULT_QUEUE_CAPACITY: usize = 8192;

/// Options for [`init_with`]. Tests use smaller limits.
#[derive(Debug, Clone)]
pub struct LogOptions {
    /// Folder that holds log files.
    pub logs_dir: PathBuf,
    /// Minimum level written to the file.
    pub level: LogLevel,
    /// Days to keep logs.
    pub max_days: u64,
    /// Maximum total bytes of logs and crash reports.
    pub max_total_bytes: u64,
    /// Close a file at this size.
    pub max_file_bytes: u64,
    /// Bounded queue capacity.
    pub queue_capacity: usize,
    /// Flush interval.
    pub flush_interval: Duration,
}

impl LogOptions {
    /// Options from `config.json` for `logs_dir`.
    #[must_use]
    pub fn from_config(logs_dir: impl Into<PathBuf>, config: &LogsConfig) -> Self {
        Self {
            logs_dir: logs_dir.into(),
            level: config.level,
            max_days: config.max_days,
            max_total_bytes: config.max_total_bytes,
            max_file_bytes: MAX_FILE_BYTES,
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
            flush_interval: FLUSH_INTERVAL,
        }
    }
}

/// Process identity used in file names.
#[derive(Debug, Clone, Copy)]
pub struct ProcessStamp {
    /// Process id.
    pub pid: u32,
    /// Start time in milliseconds since the Unix epoch.
    pub start_ms: u64,
}

/// Current process id and a start timestamp.
#[must_use]
pub fn process_stamp() -> ProcessStamp {
    static START_MS: AtomicU64 = AtomicU64::new(0);
    let mut start_ms = START_MS.load(Ordering::Relaxed);
    if start_ms == 0 {
        start_ms = now_ms();
        let _ = START_MS.compare_exchange(0, start_ms, Ordering::Relaxed, Ordering::Relaxed);
        start_ms = START_MS.load(Ordering::Relaxed);
    }
    ProcessStamp {
        pid: std::process::id(),
        start_ms,
    }
}

/// Running log writer. Dropping it flushes, closes and compresses the current file.
pub struct LogGuard {
    inner: Arc<Shared>,
    writer: Option<JoinHandle<()>>,
    compressor: Option<JoinHandle<()>>,
}

struct Shared {
    tx: SyncSender<Command>,
    dropped: AtomicU64,
    compress_tx: Mutex<Option<SyncSender<CompressCommand>>>,
    current_path: Mutex<PathBuf>,
    lock_file: Mutex<Option<File>>,
    stop: AtomicBool,
    paused: Mutex<bool>,
    pause_cv: Condvar,
}

enum Command {
    Line(String),
    Flush(mpsc::Sender<()>),
    Shutdown(mpsc::Sender<()>),
    Pause(mpsc::Sender<()>),
}

enum CompressCommand {
    File(PathBuf),
    Stop,
}

/// Start logging with default options from `config`.
///
/// Installs a global tracing subscriber. Later crates call [`tracing::info`]
/// and the other macros; they do not open log files themselves.
///
/// # Errors
///
/// Returns [`LogError`] when the logs folder cannot be prepared or a
/// subscriber is already installed.
pub fn init(logs_dir: impl Into<PathBuf>, config: &LogsConfig) -> Result<LogGuard, LogError> {
    init_with(LogOptions::from_config(logs_dir, config))
}

/// Start logging with explicit options.
///
/// Installs a global tracing subscriber. Call this once per process.
///
/// # Errors
///
/// Same as [`init`].
pub fn init_with(options: LogOptions) -> Result<LogGuard, LogError> {
    prepare_logs_dir(&options.logs_dir)?;
    compress_leftovers(&options.logs_dir)?;
    apply_retention(&options)?;

    let stamp = process_stamp();
    let path = next_log_path(&options.logs_dir, stamp, 0);
    let lock_path = lock_path_for(&path);
    let lock_file = create_private_file(&lock_path)?;
    lock_file
        .try_lock()
        .map_err(|error| LogError::io(&lock_path, lock_error(error)))?;
    let file = create_private_file(&path)?;

    let (tx, rx) = mpsc::sync_channel(options.queue_capacity.max(1));
    let (compress_tx, compress_rx) = mpsc::sync_channel(32);
    let shared = Arc::new(Shared {
        tx,
        dropped: AtomicU64::new(0),
        compress_tx: Mutex::new(Some(compress_tx)),
        current_path: Mutex::new(path.clone()),
        lock_file: Mutex::new(Some(lock_file)),
        stop: AtomicBool::new(false),
        paused: Mutex::new(false),
        pause_cv: Condvar::new(),
    });

    let writer_shared = Arc::clone(&shared);
    let writer_options = options.clone();
    let writer = thread::Builder::new()
        .name("dataman-log".to_string())
        .spawn(move || writer_loop(writer_shared, writer_options, stamp, file, path, rx))
        .map_err(|source| LogError::io(&options.logs_dir, source))?;

    let compressor = thread::Builder::new()
        .name("dataman-log-gzip".to_string())
        .spawn(move || compress_loop(compress_rx))
        .map_err(|source| LogError::io(&options.logs_dir, source))?;

    install_panic_hook(&options.logs_dir);

    let layer = JsonLayer {
        shared: Arc::clone(&shared),
        level: options.level,
    };
    let subscriber = tracing_subscriber::registry().with(layer);
    tracing::subscriber::set_global_default(subscriber)
        .map_err(|_| LogError::AlreadyInitialized)?;

    tracing::info!(pid = stamp.pid, "log writer started");

    Ok(LogGuard {
        inner: shared,
        writer: Some(writer),
        compressor: Some(compressor),
    })
}

impl LogGuard {
    /// Path of the current plain-text log file.
    #[must_use]
    pub fn current_path(&self) -> PathBuf {
        self.inner
            .current_path
            .lock()
            .map(|path| path.clone())
            .unwrap_or_default()
    }

    /// Flush the current file to disk and wait until the writer has done so.
    ///
    /// # Errors
    ///
    /// Returns [`LogError`] when the writer thread has already stopped.
    pub fn flush(&self) -> Result<(), LogError> {
        let (tx, rx) = mpsc::channel();
        self.inner.tx.send(Command::Flush(tx)).map_err(|_| {
            LogError::io(
                self.current_path(),
                std::io::Error::other("log writer stopped"),
            )
        })?;
        rx.recv().map_err(|_| {
            LogError::io(
                self.current_path(),
                std::io::Error::other("log writer stopped"),
            )
        })?;
        Ok(())
    }

    /// Number of lines dropped because the queue was full.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.inner.dropped.load(Ordering::Relaxed)
    }

    /// Pause the writer thread so tests can fill the bounded queue.
    ///
    /// Call [`LogGuard::resume_writer`] before [`LogGuard::flush`]. Dropping
    /// the guard resumes the writer.
    ///
    /// # Errors
    ///
    /// Returns [`LogError`] when the writer thread has already stopped.
    pub fn pause_writer(&self) -> Result<(), LogError> {
        let (tx, rx) = mpsc::channel();
        self.inner.tx.send(Command::Pause(tx)).map_err(|_| {
            LogError::io(
                self.current_path(),
                std::io::Error::other("log writer stopped"),
            )
        })?;
        rx.recv().map_err(|_| {
            LogError::io(
                self.current_path(),
                std::io::Error::other("log writer stopped"),
            )
        })?;
        Ok(())
    }

    /// Resume the writer thread after [`LogGuard::pause_writer`].
    pub fn resume_writer(&self) {
        if let Ok(mut paused) = self.inner.paused.lock() {
            *paused = false;
            self.inner.pause_cv.notify_all();
        }
    }
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::Relaxed);
        self.resume_writer();
        let (tx, rx) = mpsc::channel();
        let _ = self.inner.tx.send(Command::Shutdown(tx));
        let _ = rx.recv_timeout(Duration::from_secs(5));
        if let Some(handle) = self.writer.take() {
            let _ = handle.join();
        }
        if let Ok(mut slot) = self.inner.compress_tx.lock()
            && let Some(tx) = slot.take()
        {
            let _ = tx.send(CompressCommand::Stop);
        }
        if let Some(handle) = self.compressor.take() {
            let _ = handle.join();
        }
        if let Ok(mut lock) = self.inner.lock_file.lock() {
            *lock = None;
        }
    }
}

struct JsonLayer {
    shared: Arc<Shared>,
    level: LogLevel,
}

impl<S> Layer<S> for JsonLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        if !level_enabled(self.level, event.metadata().level()) {
            return;
        }
        let mut visitor = JsonVisitor::default();
        event.record(&mut visitor);
        let dropped = self.shared.dropped.swap(0, Ordering::Relaxed);
        if dropped > 0 {
            visitor.fields.insert("dropped".to_string(), json!(dropped));
        }
        let line = visitor.into_line(event);
        match self.shared.tx.try_send(Command::Line(line)) {
            Ok(()) => {}
            Err(TrySendError::Full(Command::Line(_))) => {
                self.shared
                    .dropped
                    .fetch_add(dropped + 1, Ordering::Relaxed);
            }
            Err(_) => {
                self.shared
                    .dropped
                    .fetch_add(dropped + 1, Ordering::Relaxed);
            }
        }
    }
}

#[derive(Default)]
struct JsonVisitor {
    message: Option<String>,
    fields: Map<String, Value>,
}

impl JsonVisitor {
    fn into_line(self, event: &Event<'_>) -> String {
        let mut object = Map::new();
        object.insert("time".to_string(), json!(Timestamp::now().to_string()));
        object.insert(
            "level".to_string(),
            json!(event.metadata().level().as_str().to_ascii_lowercase()),
        );
        object.insert("target".to_string(), json!(event.metadata().target()));
        if let Some(message) = self.message {
            object.insert("message".to_string(), json!(message));
        }
        if !self.fields.contains_key("operation") {
            object.insert("operation".to_string(), Value::Null);
        }
        if !self.fields.contains_key("file_change") {
            object.insert("file_change".to_string(), Value::Null);
        }
        for (key, value) in self.fields {
            object.insert(key, value);
        }
        Value::Object(object).to_string()
    }
}

impl Visit for JsonVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.record_value(field.name(), json!(format!("{value:?}")));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.record_value(field.name(), json!(value));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.record_value(field.name(), json!(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.record_value(field.name(), json!(value));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.record_value(field.name(), json!(value));
    }
}

impl JsonVisitor {
    fn record_value(&mut self, name: &str, value: Value) {
        if name == "message" {
            self.message = value.as_str().map(ToOwned::to_owned);
            return;
        }
        let stored = if is_secret_field(name) {
            json!("[redacted]")
        } else {
            value
        };
        self.fields.insert(name.to_string(), stored);
    }
}

fn is_secret_field(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("password")
        || lower.contains("secret")
        || lower.contains("token")
        || lower.contains("api_key")
}

fn writer_loop(
    shared: Arc<Shared>,
    options: LogOptions,
    stamp: ProcessStamp,
    file: File,
    mut path: PathBuf,
    rx: Receiver<Command>,
) {
    let mut writer = BufWriter::new(file);
    let mut written = 0_u64;
    let mut sequence = 0_u32;
    let mut last_flush = Instant::now();

    loop {
        let timeout = options
            .flush_interval
            .saturating_sub(last_flush.elapsed())
            .max(Duration::from_millis(10));
        match rx.recv_timeout(timeout) {
            Ok(Command::Line(line)) => {
                if write_line(&mut writer, &line).is_ok() {
                    written += line.len() as u64 + 1;
                }
                if written >= options.max_file_bytes {
                    let _ = writer.flush();
                    let _ = writer.get_ref().sync_all();
                    sequence += 1;
                    if let Ok(next) = rotate(&shared, &options, stamp, sequence, &path) {
                        enqueue_compress(&shared, path.clone());
                        path = next.0;
                        writer = BufWriter::new(next.1);
                        written = 0;
                    }
                }
            }
            Ok(Command::Flush(done)) => {
                let _ = writer.flush();
                let _ = writer.get_ref().sync_all();
                last_flush = Instant::now();
                let _ = done.send(());
            }
            Ok(Command::Pause(done)) => {
                if let Ok(mut paused) = shared.paused.lock() {
                    *paused = true;
                    let _ = done.send(());
                    while *paused {
                        match shared.pause_cv.wait(paused) {
                            Ok(guard) => paused = guard,
                            Err(_) => break,
                        }
                    }
                } else {
                    let _ = done.send(());
                }
            }
            Ok(Command::Shutdown(done)) => {
                let _ = writer.flush();
                let _ = writer.get_ref().sync_all();
                drop(writer);
                compress_file(&path);
                let gz = gzip_path(&path);
                let _ = fs::remove_file(&path);
                let _ = fs::remove_file(lock_path_for(&path));
                let _ = apply_retention(&options);
                let _ = gz;
                let _ = done.send(());
                break;
            }
            Err(RecvTimeoutError::Timeout) => {
                let _ = writer.flush();
                let _ = writer.get_ref().sync_all();
                last_flush = Instant::now();
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = writer.flush();
                let _ = writer.get_ref().sync_all();
                break;
            }
        }
        if last_flush.elapsed() >= options.flush_interval {
            let _ = writer.flush();
            let _ = writer.get_ref().sync_all();
            last_flush = Instant::now();
        }
    }
}

fn write_line(writer: &mut BufWriter<File>, line: &str) -> std::io::Result<()> {
    writer.write_all(line.as_bytes())?;
    writer.write_all(b"\n")
}

fn rotate(
    shared: &Shared,
    options: &LogOptions,
    stamp: ProcessStamp,
    sequence: u32,
    old_path: &Path,
) -> Result<(PathBuf, File), LogError> {
    let _ = fs::remove_file(lock_path_for(old_path));
    let path = next_log_path(&options.logs_dir, stamp, sequence);
    let lock_path = lock_path_for(&path);
    let lock_file = create_private_file(&lock_path)?;
    lock_file
        .try_lock()
        .map_err(|error| LogError::io(&lock_path, lock_error(error)))?;
    if let Ok(mut slot) = shared.lock_file.lock() {
        *slot = Some(lock_file);
    }
    let file = create_private_file(&path)?;
    if let Ok(mut current) = shared.current_path.lock() {
        *current = path.clone();
    }
    Ok((path, file))
}

fn enqueue_compress(shared: &Shared, path: PathBuf) {
    if let Ok(slot) = shared.compress_tx.lock()
        && let Some(tx) = slot.as_ref()
    {
        let _ = tx.send(CompressCommand::File(path));
    }
}

fn compress_loop(rx: Receiver<CompressCommand>) {
    while let Ok(command) = rx.recv() {
        match command {
            CompressCommand::File(path) => {
                compress_file(&path);
                let _ = fs::remove_file(&path);
                let _ = fs::remove_file(lock_path_for(&path));
            }
            CompressCommand::Stop => break,
        }
    }
}

/// Gzip `path` to `path.gz` when the source still exists.
pub fn compress_file(path: &Path) {
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    let gz_path = gzip_path(path);
    let Ok(file) = create_private_file(&gz_path) else {
        return;
    };
    let mut encoder = GzEncoder::new(file, Compression::default());
    if encoder.write_all(&bytes).is_err() {
        let _ = fs::remove_file(&gz_path);
        return;
    }
    if encoder.finish().is_err() {
        let _ = fs::remove_file(&gz_path);
    }
}

fn gzip_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".gz");
    PathBuf::from(name)
}

fn compress_leftovers(logs_dir: &Path) -> Result<(), LogError> {
    let entries = fs::read_dir(logs_dir).map_err(|source| LogError::io(logs_dir, source))?;
    for entry in entries {
        let entry = entry.map_err(|source| LogError::io(logs_dir, source))?;
        let path = entry.path();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !name.ends_with(".jsonl") {
            continue;
        }
        let lock_path = lock_path_for(&path);
        if lock_path.exists() {
            match OpenOptions::new().read(true).write(true).open(&lock_path) {
                Ok(file) => {
                    if file.try_lock().is_err() {
                        continue;
                    }
                    drop(file);
                }
                Err(_) => continue,
            }
        }
        compress_file(&path);
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(&lock_path);
    }
    Ok(())
}

fn apply_retention(options: &LogOptions) -> Result<(), LogError> {
    let mut files = Vec::new();
    let entries = fs::read_dir(&options.logs_dir)
        .map_err(|source| LogError::io(&options.logs_dir, source))?;
    for entry in entries {
        let entry = entry.map_err(|source| LogError::io(&options.logs_dir, source))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.ends_with(".lock") {
            continue;
        }
        let metadata = entry
            .metadata()
            .map_err(|source| LogError::io(&path, source))?;
        files.push((path, metadata.len(), metadata.modified().ok()));
    }

    let max_age = Duration::from_secs(options.max_days.saturating_mul(24 * 60 * 60));
    let now = SystemTime::now();
    files.retain(|(path, _, modified)| {
        if let Some(modified) = modified
            && now.duration_since(*modified).unwrap_or_default() > max_age
        {
            let _ = fs::remove_file(path);
            return false;
        }
        true
    });

    files.sort_by_key(|(_, _, modified)| *modified);
    let mut total: u64 = files.iter().map(|(_, len, _)| *len).sum();
    for (path, len, _) in files {
        if total <= options.max_total_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
    Ok(())
}

fn prepare_logs_dir(logs_dir: &Path) -> Result<(), LogError> {
    fs::create_dir_all(logs_dir).map_err(|source| LogError::io(logs_dir, source))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(logs_dir, fs::Permissions::from_mode(0o700))
            .map_err(|source| LogError::io(logs_dir, source))?;
    }
    Ok(())
}

/// Create a file readable only by the current user.
pub fn create_private_file(path: &Path) -> Result<File, LogError> {
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .read(true)
        .truncate(true)
        .open(path)
        .map_err(|source| LogError::io(path, source))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|source| LogError::io(path, source))?;
    }
    Ok(file)
}

fn next_log_path(logs_dir: &Path, stamp: ProcessStamp, sequence: u32) -> PathBuf {
    logs_dir.join(format!(
        "dataman-{}-{}-{sequence}.jsonl",
        stamp.pid, stamp.start_ms
    ))
}

fn lock_path_for(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".lock");
    PathBuf::from(name)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn level_enabled(configured: LogLevel, level: &tracing::Level) -> bool {
    let rank = |level: LogLevel| match level {
        LogLevel::Error => 1,
        LogLevel::Warn => 2,
        LogLevel::Info => 3,
        LogLevel::Debug => 4,
        LogLevel::Trace => 5,
    };
    let event = match *level {
        tracing::Level::ERROR => LogLevel::Error,
        tracing::Level::WARN => LogLevel::Warn,
        tracing::Level::INFO => LogLevel::Info,
        tracing::Level::DEBUG => LogLevel::Debug,
        tracing::Level::TRACE => LogLevel::Trace,
    };
    rank(event) <= rank(configured)
}

fn lock_error(error: std::fs::TryLockError) -> std::io::Error {
    match error {
        std::fs::TryLockError::Error(error) => error,
        std::fs::TryLockError::WouldBlock => {
            std::io::Error::new(std::io::ErrorKind::WouldBlock, "log file is locked")
        }
    }
}
