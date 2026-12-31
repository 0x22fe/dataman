//! Metadata returned by the file layer. Symlinks are never followed.

use std::path::PathBuf;

use crate::identity::FileId;

/// Kind of a directory entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// Regular file.
    File,
    /// Directory.
    Directory,
    /// Symbolic link or Windows reparse point that is a name surrogate.
    Symlink,
    /// Anything else: socket, device, fifo.
    Other,
}

/// Metadata for one path, taken without following a symlink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMeta {
    /// Path that was queried.
    pub path: PathBuf,
    /// Kind of this name.
    pub kind: FileKind,
    /// Size in bytes. Directories report 0.
    pub size: u64,
    /// Bytes really used on disk, when the OS reports them.
    pub allocated: Option<u64>,
    /// Modified time in nanoseconds since the Unix epoch, if the OS reports it.
    pub mtime_ns: Option<i128>,
    /// Status-change time in nanoseconds since the Unix epoch, if the OS reports it.
    pub ctime_ns: Option<i128>,
    /// Identity of this file, when the OS reports one.
    pub file_id: Option<FileId>,
    /// Number of names for this file, when known.
    pub link_count: Option<u64>,
    /// True when the contents are online-only.
    pub cloud_placeholder: bool,
    /// True when this name is hidden by OS rules.
    pub hidden: bool,
    /// Unix mode bits, when known.
    pub mode: Option<u32>,
}

/// One name in a directory listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    /// Full path of the child.
    pub path: PathBuf,
    /// File name only.
    pub name: PathBuf,
    /// Metadata without following a symlink.
    pub meta: FileMeta,
}

/// Where a trashed file went, so undo can restore it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashReceipt {
    /// Original path.
    pub original: PathBuf,
    /// Path inside the trash, when the OS reports one.
    pub trash_path: Option<PathBuf>,
    /// Identity of the file at trash time, if known.
    pub file_id: Option<FileId>,
}
