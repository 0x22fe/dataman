//! Fault injection for tests: fail, hang, or report a crash at any step.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::device::DeviceInfo;
use crate::error::PlatformError;
use crate::fs::FileSystem;
use crate::meta::{DirEntry, FileMeta, TrashReceipt};
use crate::reader::FileReader;

/// Call that a fault can target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsOp {
    /// Metadata without following a symlink.
    Metadata,
    /// Directory listing.
    ReadDir,
    /// File read.
    Read,
    /// Open a file for sequential reads.
    OpenRead,
    /// One sequential read of an open file.
    ReadChunk,
    /// Create a new file.
    WriteNew,
    /// Create a directory.
    CreateDir,
    /// Rename without overwrite.
    Rename,
    /// Hard link.
    HardLink,
    /// Read a symlink target.
    ReadLink,
    /// Remove a file.
    RemoveFile,
    /// Remove an empty directory.
    RemoveDir,
    /// Flush a file.
    SyncFile,
    /// Flush a directory.
    SyncDir,
    /// Move to trash.
    Trash,
    /// Restore from trash.
    RestoreTrash,
    /// Find a file in the trash.
    FindTrash,
    /// List devices.
    ListDevices,
    /// Device for one path.
    DeviceForPath,
    /// Copy without overwrite.
    Copy,
    /// Set modified time.
    SetMtime,
    /// Set mode bits.
    SetMode,
    /// Clone a file.
    Clone,
}

/// Injected behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultKind {
    /// Return an I/O error.
    Fail,
    /// Block until [`FaultFs::release_hangs`] is called.
    Hang,
    /// Return [`PlatformError::Injected`] with kind `crash`.
    Crash,
}

/// One queued fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fault {
    /// Call to intercept. `None` matches every call.
    pub op: Option<FsOp>,
    /// What to do.
    pub kind: FaultKind,
}

struct FaultState {
    queue: Mutex<VecDeque<Fault>>,
    hang: Mutex<bool>,
    hang_cv: Condvar,
    hanging_count: AtomicUsize,
}

/// File system that wraps another and injects faults.
pub struct FaultFs<F> {
    inner: F,
    state: Arc<FaultState>,
}

impl<F> FaultFs<F> {
    /// Wrap `inner` with an empty fault queue.
    #[must_use]
    pub fn new(inner: F) -> Self {
        Self {
            inner,
            state: Arc::new(FaultState {
                queue: Mutex::new(VecDeque::new()),
                hang: Mutex::new(false),
                hang_cv: Condvar::new(),
                hanging_count: AtomicUsize::new(0),
            }),
        }
    }

    /// Queue a fault. Faults fire in order, one per matching call.
    pub fn push(&self, fault: Fault) {
        if let Ok(mut queue) = self.state.queue.lock() {
            queue.push_back(fault);
        }
    }

    /// Release every hanging call.
    pub fn release_hangs(&self) {
        self.state.release_hangs();
    }

    /// True when a call is currently blocked on a hang fault.
    #[must_use]
    pub fn is_hanging(&self) -> bool {
        self.hanging_count() > 0
    }

    /// How many calls are currently blocked on a hang fault.
    #[must_use]
    pub fn hanging_count(&self) -> usize {
        self.state.hanging_count.load(Ordering::SeqCst)
    }

    fn apply(&self, op: FsOp, path: &Path) -> Result<(), PlatformError> {
        self.state.apply(op, path)
    }
}

impl FaultState {
    fn take_fault(&self, op: FsOp) -> Option<FaultKind> {
        let mut queue = self.queue.lock().ok()?;
        let index = queue
            .iter()
            .position(|fault| fault.op.is_none() || fault.op == Some(op))?;
        queue.remove(index).map(|fault| fault.kind)
    }

    fn apply(&self, op: FsOp, path: &Path) -> Result<(), PlatformError> {
        match self.take_fault(op) {
            None => Ok(()),
            Some(FaultKind::Fail) => Err(PlatformError::Injected {
                path: path.to_path_buf(),
                kind: "fail",
            }),
            Some(FaultKind::Crash) => Err(PlatformError::Injected {
                path: path.to_path_buf(),
                kind: "crash",
            }),
            Some(FaultKind::Hang) => {
                self.hanging_count.fetch_add(1, Ordering::SeqCst);
                let result = (|| {
                    let mut hanging = self.hang.lock().map_err(|_| PlatformError::Injected {
                        path: path.to_path_buf(),
                        kind: "hang",
                    })?;
                    *hanging = true;
                    while *hanging {
                        hanging =
                            self.hang_cv
                                .wait(hanging)
                                .map_err(|_| PlatformError::Injected {
                                    path: path.to_path_buf(),
                                    kind: "hang",
                                })?;
                    }
                    Ok(())
                })();
                self.hanging_count.fetch_sub(1, Ordering::SeqCst);
                result
            }
        }
    }

    fn release_hangs(&self) {
        if let Ok(mut hanging) = self.hang.lock() {
            *hanging = false;
            self.hang_cv.notify_all();
        }
    }
}

struct FaultReader {
    inner: Box<dyn FileReader>,
    state: Arc<FaultState>,
}

impl FileReader for FaultReader {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, PlatformError> {
        let path = self.inner.path().to_path_buf();
        self.state.apply(FsOp::ReadChunk, &path)?;
        self.inner.read(buf)
    }

    fn path(&self) -> &Path {
        self.inner.path()
    }
}

impl<F: FileSystem> FileSystem for FaultFs<F> {
    fn metadata(&self, path: &Path) -> Result<FileMeta, PlatformError> {
        self.apply(FsOp::Metadata, path)?;
        self.inner.metadata(path)
    }

    fn read_dir(&self, path: &Path) -> Result<Vec<DirEntry>, PlatformError> {
        self.apply(FsOp::ReadDir, path)?;
        self.inner.read_dir(path)
    }

    fn read(&self, path: &Path, max_bytes: Option<u64>) -> Result<Vec<u8>, PlatformError> {
        self.apply(FsOp::Read, path)?;
        self.inner.read(path, max_bytes)
    }

    fn open_read(&self, path: &Path) -> Result<Box<dyn FileReader>, PlatformError> {
        self.apply(FsOp::OpenRead, path)?;
        let inner = self.inner.open_read(path)?;
        Ok(Box::new(FaultReader {
            inner,
            state: Arc::clone(&self.state),
        }))
    }

    fn write_new(&self, path: &Path, bytes: &[u8]) -> Result<(), PlatformError> {
        self.apply(FsOp::WriteNew, path)?;
        self.inner.write_new(path, bytes)
    }

    fn create_dir(&self, path: &Path) -> Result<(), PlatformError> {
        self.apply(FsOp::CreateDir, path)?;
        self.inner.create_dir(path)
    }

    fn rename_noreplace(&self, from: &Path, to: &Path) -> Result<(), PlatformError> {
        self.apply(FsOp::Rename, from)?;
        self.inner.rename_noreplace(from, to)
    }

    fn hard_link(&self, original: &Path, link: &Path) -> Result<(), PlatformError> {
        self.apply(FsOp::HardLink, original)?;
        self.inner.hard_link(original, link)
    }

    fn read_link(&self, path: &Path) -> Result<PathBuf, PlatformError> {
        self.apply(FsOp::ReadLink, path)?;
        self.inner.read_link(path)
    }

    fn remove_file(&self, path: &Path) -> Result<(), PlatformError> {
        self.apply(FsOp::RemoveFile, path)?;
        self.inner.remove_file(path)
    }

    fn remove_dir(&self, path: &Path) -> Result<(), PlatformError> {
        self.apply(FsOp::RemoveDir, path)?;
        self.inner.remove_dir(path)
    }

    fn sync_file(&self, path: &Path) -> Result<(), PlatformError> {
        self.apply(FsOp::SyncFile, path)?;
        self.inner.sync_file(path)
    }

    fn sync_dir(&self, path: &Path) -> Result<(), PlatformError> {
        self.apply(FsOp::SyncDir, path)?;
        self.inner.sync_dir(path)
    }

    fn trash(&self, path: &Path) -> Result<TrashReceipt, PlatformError> {
        self.apply(FsOp::Trash, path)?;
        self.inner.trash(path)
    }

    fn restore_from_trash(&self, receipt: &TrashReceipt) -> Result<(), PlatformError> {
        self.apply(FsOp::RestoreTrash, &receipt.original)?;
        self.inner.restore_from_trash(receipt)
    }

    fn find_in_trash(
        &self,
        original: &Path,
        file_id: Option<&crate::identity::FileId>,
    ) -> Result<Option<TrashReceipt>, PlatformError> {
        self.apply(FsOp::FindTrash, original)?;
        self.inner.find_in_trash(original, file_id)
    }

    fn list_devices(&self) -> Result<Vec<DeviceInfo>, PlatformError> {
        self.apply(FsOp::ListDevices, Path::new(""))?;
        self.inner.list_devices()
    }

    fn device_for_path(&self, path: &Path) -> Result<DeviceInfo, PlatformError> {
        self.apply(FsOp::DeviceForPath, path)?;
        self.inner.device_for_path(path)
    }

    fn copy_noreplace(&self, from: &Path, to: &Path) -> Result<(), PlatformError> {
        self.apply(FsOp::Copy, from)?;
        self.inner.copy_noreplace(from, to)
    }

    fn set_mtime(&self, path: &Path, mtime_ns: i128) -> Result<(), PlatformError> {
        self.apply(FsOp::SetMtime, path)?;
        self.inner.set_mtime(path, mtime_ns)
    }

    fn set_mode(&self, path: &Path, mode: u32) -> Result<(), PlatformError> {
        self.apply(FsOp::SetMode, path)?;
        self.inner.set_mode(path, mode)
    }

    fn clone_file(&self, from: &Path, to: &Path) -> Result<(), PlatformError> {
        self.apply(FsOp::Clone, from)?;
        self.inner.clone_file(from, to)
    }
}

/// Wait up to `timeout` for `flag` to become true. Used by hang tests.
#[must_use]
pub fn wait_until(timeout: Duration, mut flag: impl FnMut() -> bool) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < timeout {
        if flag() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    flag()
}
