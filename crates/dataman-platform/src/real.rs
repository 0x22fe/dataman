//! Real operating-system [`FileSystem`].

use std::fs;
use std::path::{Path, PathBuf};

use crate::device::DeviceInfo;
use crate::error::PlatformError;
use crate::fs::FileSystem;
use crate::identity::FileId;
use crate::meta::{DirEntry, FileKind, FileMeta, TrashReceipt};
use crate::reader::FileReader;
use crate::timeout::{DEVICE_QUERY_TIMEOUT, with_timeout};

/// Operating-system file access.
#[derive(Debug, Clone, Default)]
pub struct RealFs {
    trash_root: Option<std::path::PathBuf>,
}

impl RealFs {
    /// Create a real file system and apply the cloud-placeholder read policy.
    #[must_use]
    pub fn new() -> Self {
        #[cfg(unix)]
        crate::sys::unix::prepare_cloud_policy();
        #[cfg(windows)]
        crate::sys::windows::prepare_cloud_policy();
        Self { trash_root: None }
    }

    /// Use `root` as the trash folder. Tests use this so they never touch the
    /// real user trash.
    #[must_use]
    pub fn with_trash_root(root: impl Into<std::path::PathBuf>) -> Self {
        let mut fs = Self::new();
        fs.trash_root = Some(root.into());
        fs
    }

    /// Optional trash root override.
    #[must_use]
    pub fn trash_root(&self) -> Option<&std::path::Path> {
        self.trash_root.as_deref()
    }
}

impl FileSystem for RealFs {
    fn metadata(&self, path: &Path) -> Result<FileMeta, PlatformError> {
        #[cfg(unix)]
        {
            crate::sys::unix::metadata(path)
        }
        #[cfg(windows)]
        {
            crate::sys::windows::metadata(path)
        }
    }

    fn read_dir(&self, path: &Path) -> Result<Vec<DirEntry>, PlatformError> {
        let reader = fs::read_dir(path).map_err(|source| PlatformError::io(path, source))?;
        let mut entries = Vec::new();
        for entry in reader {
            let entry = entry.map_err(|source| PlatformError::io(path, source))?;
            let child = entry.path();
            let meta = self.metadata(&child)?;
            entries.push(DirEntry {
                name: PathBuf::from(entry.file_name()),
                path: child,
                meta,
            });
        }
        Ok(entries)
    }

    fn read(&self, path: &Path, max_bytes: Option<u64>) -> Result<Vec<u8>, PlatformError> {
        let mut reader = self.open_read(path)?;
        let mut bytes = Vec::new();
        let mut buf = vec![0_u8; 1024 * 1024];
        loop {
            if let Some(max) = max_bytes
                && bytes.len() as u64 >= max
            {
                break;
            }
            let want = if let Some(max) = max_bytes {
                let remaining = max.saturating_sub(bytes.len() as u64);
                remaining.min(buf.len() as u64) as usize
            } else {
                buf.len()
            };
            if want == 0 {
                break;
            }
            let n = reader.read(&mut buf[..want])?;
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&buf[..n]);
        }
        Ok(bytes)
    }

    fn open_read(&self, path: &Path) -> Result<Box<dyn FileReader>, PlatformError> {
        #[cfg(unix)]
        {
            crate::sys::unix::open_read(path)
        }
        #[cfg(windows)]
        {
            crate::sys::windows::open_read(path)
        }
    }

    fn write_new(&self, path: &Path, bytes: &[u8]) -> Result<(), PlatformError> {
        #[cfg(unix)]
        {
            crate::sys::unix::write_new(path, bytes)
        }
        #[cfg(windows)]
        {
            crate::sys::windows::write_new(path, bytes)
        }
    }

    fn create_dir(&self, path: &Path) -> Result<(), PlatformError> {
        fs::create_dir(path).map_err(|source| {
            if source.kind() == std::io::ErrorKind::AlreadyExists {
                PlatformError::AlreadyExists {
                    path: path.to_path_buf(),
                }
            } else {
                PlatformError::io(path, source)
            }
        })
    }

    fn rename_noreplace(&self, from: &Path, to: &Path) -> Result<(), PlatformError> {
        #[cfg(unix)]
        {
            crate::sys::unix::rename_noreplace(from, to)
        }
        #[cfg(windows)]
        {
            crate::sys::windows::rename_noreplace(from, to)
        }
    }

    fn hard_link(&self, original: &Path, link: &Path) -> Result<(), PlatformError> {
        if self.metadata(link).is_ok() {
            return Err(PlatformError::AlreadyExists {
                path: link.to_path_buf(),
            });
        }
        fs::hard_link(original, link).map_err(|source| PlatformError::io(link, source))
    }

    fn read_link(&self, path: &Path) -> Result<PathBuf, PlatformError> {
        fs::read_link(path).map_err(|source| PlatformError::io(path, source))
    }

    fn remove_file(&self, path: &Path) -> Result<(), PlatformError> {
        let meta = self.metadata(path)?;
        if meta.kind == FileKind::Directory {
            return Err(PlatformError::io(
                path,
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "path is a directory"),
            ));
        }
        fs::remove_file(path).map_err(|source| PlatformError::io(path, source))
    }

    fn remove_dir(&self, path: &Path) -> Result<(), PlatformError> {
        fs::remove_dir(path).map_err(|source| PlatformError::io(path, source))
    }

    fn sync_file(&self, path: &Path) -> Result<(), PlatformError> {
        #[cfg(unix)]
        {
            crate::sys::unix::sync_file(path)
        }
        #[cfg(windows)]
        {
            crate::sys::windows::sync_file(path)
        }
    }

    fn sync_dir(&self, path: &Path) -> Result<(), PlatformError> {
        #[cfg(unix)]
        {
            crate::sys::unix::sync_dir(path)
        }
        #[cfg(windows)]
        {
            crate::sys::windows::sync_dir(path)
        }
    }

    fn trash(&self, path: &Path) -> Result<TrashReceipt, PlatformError> {
        crate::trash::trash_path(self, path)
    }

    fn restore_from_trash(&self, receipt: &TrashReceipt) -> Result<(), PlatformError> {
        crate::trash::restore(self, receipt)
    }

    fn find_in_trash(
        &self,
        original: &Path,
        file_id: Option<&FileId>,
    ) -> Result<Option<TrashReceipt>, PlatformError> {
        crate::trash::find(self, original, file_id)
    }

    fn list_devices(&self) -> Result<Vec<DeviceInfo>, PlatformError> {
        with_timeout("devices", DEVICE_QUERY_TIMEOUT, || {
            #[cfg(unix)]
            {
                crate::sys::unix::list_devices()
            }
            #[cfg(windows)]
            {
                crate::sys::windows::list_devices()
            }
        })
    }

    fn device_for_path(&self, path: &Path) -> Result<DeviceInfo, PlatformError> {
        let owned = path.to_path_buf();
        with_timeout(owned.clone(), DEVICE_QUERY_TIMEOUT, move || {
            #[cfg(unix)]
            {
                crate::sys::unix::device_for_path(&owned)
            }
            #[cfg(windows)]
            {
                crate::sys::windows::device_for_path(&owned)
            }
        })
    }

    fn copy_noreplace(&self, from: &Path, to: &Path) -> Result<(), PlatformError> {
        let meta = self.metadata(from)?;
        if meta.kind != FileKind::File {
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
        if self.metadata(to).is_ok() {
            return Err(PlatformError::AlreadyExists {
                path: to.to_path_buf(),
            });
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

    fn set_mtime(&self, path: &Path, mtime_ns: i128) -> Result<(), PlatformError> {
        let secs = mtime_ns.div_euclid(1_000_000_000);
        let nanos = mtime_ns.rem_euclid(1_000_000_000) as u32;
        let time = if secs >= 0 {
            std::time::UNIX_EPOCH
                + std::time::Duration::new(u64::try_from(secs).unwrap_or(0), nanos)
        } else {
            std::time::UNIX_EPOCH
        };
        let file = fs::File::open(path).map_err(|source| PlatformError::io(path, source))?;
        file.set_modified(time)
            .map_err(|source| PlatformError::io(path, source))
    }

    fn set_mode(&self, path: &Path, mode: u32) -> Result<(), PlatformError> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(mode))
                .map_err(|source| PlatformError::io(path, source))?;
        }
        #[cfg(not(unix))]
        {
            let _ = (path, mode);
        }
        Ok(())
    }

    fn clone_file(&self, from: &Path, to: &Path) -> Result<(), PlatformError> {
        let meta = self.metadata(from)?;
        if meta.kind != FileKind::File {
            return Err(PlatformError::io(
                from,
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "only a regular file can be cloned",
                ),
            ));
        }
        if meta.cloud_placeholder {
            return Err(PlatformError::CloudPlaceholder {
                path: from.to_path_buf(),
            });
        }
        #[cfg(unix)]
        {
            crate::sys::unix::clone_file(from, to)
        }
        #[cfg(windows)]
        {
            crate::sys::windows::clone_file(from, to)
        }
    }
}

/// True when `path` lives on a network mount, including mapped Windows drives
/// and macOS network volumes.
///
/// # Errors
///
/// Returns [`PlatformError`] when the mount cannot be queried.
pub fn path_is_network(path: &Path) -> Result<bool, PlatformError> {
    let text = path.to_string_lossy();
    if text.starts_with(r"\\") || text.starts_with("//") {
        return Ok(true);
    }
    let fs = RealFs::new();
    match fs.device_for_path(path) {
        Ok(device) => Ok(device.is_network()),
        Err(PlatformError::TimedOut { .. }) => Ok(true),
        Err(error) => Err(error),
    }
}
