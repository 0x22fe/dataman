//! Run a blocking OS query with a time limit so a dead mount cannot freeze callers.

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::error::PlatformError;

/// Default timeout for a device query.
pub const DEVICE_QUERY_TIMEOUT: Duration = Duration::from_secs(2);

/// Run `work` on a helper thread and fail if it does not finish in `timeout`.
///
/// The helper is detached on timeout. The OS may leave that thread blocked in a
/// hung mount; callers must not wait for it.
///
/// # Errors
///
/// Returns [`PlatformError::TimedOut`] when `work` does not finish in time, or
/// the error from `work`.
pub fn with_timeout<T: Send + 'static>(
    path: impl Into<std::path::PathBuf>,
    timeout: Duration,
    work: impl FnOnce() -> Result<T, PlatformError> + Send + 'static,
) -> Result<T, PlatformError> {
    let path = path.into();
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("dataman-device-query".to_string())
        .spawn(move || {
            let _ = tx.send(work());
        })
        .map_err(|source| PlatformError::io(&path, source))?;
    match rx.recv_timeout(timeout) {
        Ok(result) => result,
        Err(_) => Err(PlatformError::TimedOut { path }),
    }
}
