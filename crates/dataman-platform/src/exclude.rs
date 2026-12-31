//! Exclude the data folder by file identity, not only by path.

use std::path::{Path, PathBuf};

use crate::error::PlatformError;
use crate::fs::FileSystem;
use crate::identity::FileId;

/// Identity of the data folder, captured after it is created.
#[derive(Debug, Clone)]
pub struct DataFolderExclusion {
    path: PathBuf,
    identity: FileId,
}

impl DataFolderExclusion {
    /// Capture the identity of `data_dir`. Follows a symlink so a second name
    /// for the same folder is still recognised.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the folder cannot be identified.
    pub fn capture(fs: &dyn FileSystem, data_dir: &Path) -> Result<Self, PlatformError> {
        let identity = identity_following(fs, data_dir)?;
        Ok(Self {
            path: data_dir.to_path_buf(),
            identity,
        })
    }

    /// Data folder path used at capture time.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Captured identity.
    #[must_use]
    pub fn identity(&self) -> &FileId {
        &self.identity
    }

    /// True when `path` is the data folder or sits inside it, including through
    /// a symlink or a second mount of the same directory.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when identity cannot be read. A missing path
    /// is not excluded.
    pub fn excludes(&self, fs: &dyn FileSystem, path: &Path) -> Result<bool, PlatformError> {
        if path == self.path {
            return Ok(true);
        }
        match identity_following(fs, path) {
            Ok(identity) if identity == self.identity => return Ok(true),
            Ok(_) => {}
            Err(error) if error.io_kind() == Some(std::io::ErrorKind::NotFound) => {
                return Ok(false);
            }
            Err(error) => return Err(error),
        }
        let mut current = path.to_path_buf();
        while let Some(parent) = current.parent() {
            if parent.as_os_str().is_empty() {
                break;
            }
            match identity_following(fs, parent) {
                Ok(identity) if identity == self.identity => return Ok(true),
                Ok(_) => {}
                Err(error) if error.io_kind() == Some(std::io::ErrorKind::NotFound) => {}
                Err(error) => return Err(error),
            }
            if parent == current {
                break;
            }
            current = parent.to_path_buf();
        }
        Ok(false)
    }
}

fn identity_following(fs: &dyn FileSystem, path: &Path) -> Result<FileId, PlatformError> {
    identity_following_depth(fs, path, 0)
}

fn identity_following_depth(
    fs: &dyn FileSystem,
    path: &Path,
    depth: u8,
) -> Result<FileId, PlatformError> {
    if depth > 16 {
        return Err(PlatformError::io(
            path,
            std::io::Error::other("too many symlink hops"),
        ));
    }
    let meta = fs.metadata(path)?;
    if meta.kind == crate::meta::FileKind::Symlink {
        let target = fs.read_link(path)?;
        let resolved = if target.is_absolute() {
            target
        } else {
            path.parent().unwrap_or(path).join(target)
        };
        return identity_following_depth(fs, &resolved, depth + 1);
    }
    meta.file_id.ok_or_else(|| {
        PlatformError::io(
            path,
            std::io::Error::other("file identity is not available"),
        )
    })
}
