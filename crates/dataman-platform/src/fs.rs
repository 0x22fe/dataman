//! [`FileSystem`] trait. Tests swap in a version that fails, hangs or crashes.

use std::path::{Path, PathBuf};

use crate::device::DeviceInfo;
use crate::error::PlatformError;
use crate::identity::FileId;
use crate::meta::{DirEntry, FileMeta, TrashReceipt};
use crate::reader::FileReader;

/// All file access goes through this trait.
///
/// Implementations never follow a symlink when reading metadata or listing a
/// directory. Rename never overwrites an existing name.
pub trait FileSystem: Send + Sync {
    /// Metadata for `path` without following a symlink.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the path cannot be queried.
    fn metadata(&self, path: &Path) -> Result<FileMeta, PlatformError>;

    /// List `path` without following child symlinks.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the directory cannot be listed.
    fn read_dir(&self, path: &Path) -> Result<Vec<DirEntry>, PlatformError>;

    /// Read a regular file. Cloud placeholders are refused, never downloaded.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::CloudPlaceholder`] for an online-only file.
    fn read(&self, path: &Path, max_bytes: Option<u64>) -> Result<Vec<u8>, PlatformError>;

    /// Open a regular file for sequential 1 MB reads. Cloud placeholders are
    /// refused, never downloaded. Symlinks are refused.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::CloudPlaceholder`] for an online-only file.
    fn open_read(&self, path: &Path) -> Result<Box<dyn FileReader>, PlatformError>;

    /// Create a new file. Fails if `path` already exists.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::AlreadyExists`] when the name is taken.
    fn write_new(&self, path: &Path, bytes: &[u8]) -> Result<(), PlatformError>;

    /// Create one directory. Fails if `path` already exists.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the directory cannot be created.
    fn create_dir(&self, path: &Path) -> Result<(), PlatformError>;

    /// Rename `from` to `to` without replacing an existing name.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::AlreadyExists`] when `to` is taken.
    fn rename_noreplace(&self, from: &Path, to: &Path) -> Result<(), PlatformError>;

    /// Add a hard link. Never crosses volumes.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the link cannot be created.
    fn hard_link(&self, original: &Path, link: &Path) -> Result<(), PlatformError>;

    /// Read a symlink target without following further links.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when `path` is not a symlink.
    fn read_link(&self, path: &Path) -> Result<PathBuf, PlatformError>;

    /// Remove one file or symlink. Does not follow the symlink.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the name cannot be removed.
    fn remove_file(&self, path: &Path) -> Result<(), PlatformError>;

    /// Remove an empty directory.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the directory is not empty or cannot be removed.
    fn remove_dir(&self, path: &Path) -> Result<(), PlatformError>;

    /// Flush file data to disk.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the flush fails.
    fn sync_file(&self, path: &Path) -> Result<(), PlatformError>;

    /// Flush a directory so a rename or create is durable.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the flush fails.
    fn sync_dir(&self, path: &Path) -> Result<(), PlatformError>;

    /// Move `path` to the OS trash. Never deletes permanently as a fallback.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::TrashUnavailable`] when recycling is not possible.
    fn trash(&self, path: &Path) -> Result<TrashReceipt, PlatformError>;

    /// Restore a trashed file to its original path without overwriting.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when restore is not possible.
    fn restore_from_trash(&self, receipt: &TrashReceipt) -> Result<(), PlatformError>;

    /// Find a file in the trash by original path and optional identity.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the trash cannot be read.
    fn find_in_trash(
        &self,
        original: &Path,
        file_id: Option<&FileId>,
    ) -> Result<Option<TrashReceipt>, PlatformError>;

    /// List mounted devices. A hung network mount is skipped after a timeout.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the mount table cannot be read.
    fn list_devices(&self) -> Result<Vec<DeviceInfo>, PlatformError>;

    /// Device that holds `path`.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the path cannot be resolved to a mount.
    fn device_for_path(&self, path: &Path) -> Result<DeviceInfo, PlatformError>;

    /// Copy a regular file to `to`. Fails if `to` already exists. Never follows
    /// a symlink at `from`.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::AlreadyExists`] when `to` is taken.
    fn copy_noreplace(&self, from: &Path, to: &Path) -> Result<(), PlatformError> {
        let meta = self.metadata(from)?;
        if meta.kind != crate::meta::FileKind::File {
            return Err(PlatformError::io(
                from,
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "only a regular file can be copied",
                ),
            ));
        }
        if meta.cloud_placeholder {
            return Err(PlatformError::CloudPlaceholder {
                path: from.to_path_buf(),
            });
        }
        match self.metadata(to) {
            Ok(_) => {
                return Err(PlatformError::AlreadyExists {
                    path: to.to_path_buf(),
                });
            }
            Err(error) if error.io_kind() == Some(std::io::ErrorKind::NotFound) => {}
            Err(error) => return Err(error),
        }
        let mut reader = self.open_read(from)?;
        let mut bytes = Vec::new();
        let mut buf = vec![0_u8; 1024 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&buf[..n]);
        }
        self.write_new(to, &bytes)?;
        if let Some(parent) = to.parent() {
            let _ = self.sync_dir(parent);
        }
        Ok(())
    }

    /// Free bytes on the volume that holds `path`, when the OS reports them.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the volume cannot be queried.
    fn free_bytes(&self, path: &Path) -> Result<Option<u64>, PlatformError> {
        Ok(self.device_for_path(path)?.free_bytes)
    }

    /// Set the modified time of `path`. Undo uses this after restoring a copy.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the time cannot be set.
    fn set_mtime(&self, path: &Path, mtime_ns: i128) -> Result<(), PlatformError> {
        let _ = (path, mtime_ns);
        Ok(())
    }

    /// Set Unix mode bits of `path`. No-op on platforms without mode bits.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the mode cannot be set.
    fn set_mode(&self, path: &Path, mode: u32) -> Result<(), PlatformError> {
        let _ = (path, mode);
        Ok(())
    }

    /// Clone `from` to `to` when the filesystem supports copy-on-write clones.
    /// Fails if `to` already exists. Never follows a symlink at `from`.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when cloning is not supported or fails.
    fn clone_file(&self, from: &Path, to: &Path) -> Result<(), PlatformError> {
        let _ = (from, to);
        Err(PlatformError::io(
            from,
            std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "this filesystem cannot clone files",
            ),
        ))
    }
}
