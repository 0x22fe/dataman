//! Sequential file reader used by the single-pass analyzer.

use std::path::{Path, PathBuf};

use crate::error::PlatformError;

/// Open regular file that can be read in blocks.
///
/// Implementations never follow a symlink. Cloud placeholders are refused
/// before a reader is returned.
pub trait FileReader: Send {
    /// Read up to `buf.len()` bytes. Returns `0` at end of file.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the read fails.
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, PlatformError>;

    /// Path that was opened.
    fn path(&self) -> &Path;
}

/// Reader backed by an operating-system file handle.
pub struct OsFileReader {
    path: PathBuf,
    file: std::fs::File,
}

impl OsFileReader {
    /// Wrap an already opened file.
    #[must_use]
    pub fn new(path: PathBuf, file: std::fs::File) -> Self {
        Self { path, file }
    }
}

impl FileReader for OsFileReader {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, PlatformError> {
        use std::io::Read;
        self.file
            .read(buf)
            .map_err(|source| PlatformError::io(&self.path, source))
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

/// Reader that forwards to another reader. Used by [`crate::FaultFs`].
pub struct WrappedReader<R> {
    inner: R,
}

impl<R> WrappedReader<R> {
    /// Wrap `inner`.
    #[must_use]
    pub fn new(inner: R) -> Self {
        Self { inner }
    }
}

impl<R: FileReader> FileReader for WrappedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, PlatformError> {
        self.inner.read(buf)
    }

    fn path(&self) -> &Path {
        self.inner.path()
    }
}
