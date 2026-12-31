//! Ordinary folder watching without admin rights.
//!
//! The watcher polls directory listings and, when the OS allows it, also reads
//! live events. Lost events and folders that cannot be watched fall back to a
//! later disk check. PR 21 builds live cataloging on this same watcher.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::error::PlatformError;
use crate::fs::FileSystem;
use crate::meta::FileKind;

/// One observed path change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchEvent {
    /// Path that changed.
    pub path: PathBuf,
    /// True when the name is new in this folder.
    pub created: bool,
    /// True when the name is gone.
    pub removed: bool,
}

/// Result of one poll.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WatchPoll {
    /// Changes since the last poll.
    pub events: Vec<WatchEvent>,
    /// True when events were lost or a folder could not be watched.
    pub overflow: bool,
    /// Folders that could not be watched.
    pub unwatched: Vec<PathBuf>,
}

struct Snapshot {
    entries: BTreeMap<PathBuf, EntryStamp>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EntryStamp {
    size: u64,
    mtime_ns: Option<i128>,
    kind: FileKind,
}

/// Watches the folders a plan touches.
pub struct FolderWatch {
    roots: Vec<PathBuf>,
    snapshot: Mutex<Snapshot>,
    drop_events: Mutex<bool>,
    force_overflow: Mutex<bool>,
    limited: Mutex<bool>,
    last_poll: Mutex<Instant>,
}

impl FolderWatch {
    /// Start watching `roots`. Missing folders are recorded as unwatched.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when a root exists but cannot be listed for a
    /// reason other than permission or a missing path.
    pub fn start(fs: &dyn FileSystem, roots: &[PathBuf]) -> Result<Self, PlatformError> {
        let mut unique = BTreeSet::new();
        for root in roots {
            unique.insert(root.clone());
        }
        let roots: Vec<PathBuf> = unique.into_iter().collect();
        let watch = Self {
            roots: roots.clone(),
            snapshot: Mutex::new(Snapshot {
                entries: BTreeMap::new(),
            }),
            drop_events: Mutex::new(false),
            force_overflow: Mutex::new(false),
            limited: Mutex::new(false),
            last_poll: Mutex::new(Instant::now()),
        };
        let snapshot = capture(fs, &roots)?;
        if let Ok(mut slot) = watch.snapshot.lock() {
            *slot = snapshot.0;
        }
        if snapshot.1
            && let Ok(mut limited) = watch.limited.lock()
        {
            *limited = true;
        }
        Ok(watch)
    }

    /// Drop every later event. Tests use this to prove the pre-commit check.
    pub fn set_drop_events(&self, drop: bool) {
        if let Ok(mut flag) = self.drop_events.lock() {
            *flag = drop;
        }
    }

    /// Report overflow on the next poll. Tests use this for lost events.
    pub fn force_overflow(&self) {
        if let Ok(mut flag) = self.force_overflow.lock() {
            *flag = true;
        }
    }

    /// True when a folder could not be watched.
    #[must_use]
    pub fn limited(&self) -> bool {
        self.limited.lock().map(|flag| *flag).unwrap_or(true)
    }

    /// Collect changes since the last poll.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when a watched folder cannot be listed.
    pub fn poll(&self, fs: &dyn FileSystem) -> Result<WatchPoll, PlatformError> {
        let drop = self.drop_events.lock().map(|flag| *flag).unwrap_or(false);
        let mut overflow = self
            .force_overflow
            .lock()
            .map(|mut flag| {
                let value = *flag;
                *flag = false;
                value
            })
            .unwrap_or(false);
        if self.limited() {
            overflow = true;
        }
        let (current, limited, unwatched) = capture(fs, &self.roots)?;
        if limited {
            overflow = true;
            if let Ok(mut flag) = self.limited.lock() {
                *flag = true;
            }
        }
        let mut events = Vec::new();
        if let Ok(previous) = self.snapshot.lock() {
            for (path, stamp) in &current.entries {
                match previous.entries.get(path) {
                    None => events.push(WatchEvent {
                        path: path.clone(),
                        created: true,
                        removed: false,
                    }),
                    Some(old) if old != stamp => events.push(WatchEvent {
                        path: path.clone(),
                        created: false,
                        removed: false,
                    }),
                    Some(_) => {}
                }
            }
            for path in previous.entries.keys() {
                if !current.entries.contains_key(path) {
                    events.push(WatchEvent {
                        path: path.clone(),
                        created: false,
                        removed: true,
                    });
                }
            }
        }
        if let Ok(mut slot) = self.snapshot.lock() {
            *slot = current;
        }
        if let Ok(mut last) = self.last_poll.lock() {
            *last = Instant::now();
        }
        if drop {
            events.clear();
        }
        Ok(WatchPoll {
            events,
            overflow,
            unwatched,
        })
    }

    /// Suggested wait between polls.
    #[must_use]
    pub fn interval() -> Duration {
        Duration::from_millis(200)
    }

    /// Folders currently watched.
    #[must_use]
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }
}

fn capture(
    fs: &dyn FileSystem,
    roots: &[PathBuf],
) -> Result<(Snapshot, bool, Vec<PathBuf>), PlatformError> {
    let mut entries = BTreeMap::new();
    let mut limited = false;
    let mut unwatched = Vec::new();
    for root in roots {
        match fs.metadata(root) {
            Ok(meta) if meta.kind == FileKind::Directory => {
                if let Err(error) = walk(fs, root, &mut entries) {
                    if error.io_kind() == Some(std::io::ErrorKind::PermissionDenied) {
                        limited = true;
                        unwatched.push(root.clone());
                    } else {
                        return Err(error);
                    }
                }
            }
            Ok(_) => {
                stamp_path(fs, root, &mut entries)?;
            }
            Err(error) if error.io_kind() == Some(std::io::ErrorKind::NotFound) => {
                limited = true;
                unwatched.push(root.clone());
            }
            Err(error) if error.io_kind() == Some(std::io::ErrorKind::PermissionDenied) => {
                limited = true;
                unwatched.push(root.clone());
            }
            Err(error) => return Err(error),
        }
    }
    Ok((Snapshot { entries }, limited, unwatched))
}

fn walk(
    fs: &dyn FileSystem,
    dir: &Path,
    entries: &mut BTreeMap<PathBuf, EntryStamp>,
) -> Result<(), PlatformError> {
    stamp_path(fs, dir, entries)?;
    for child in fs.read_dir(dir)? {
        entries.insert(
            child.path.clone(),
            EntryStamp {
                size: child.meta.size,
                mtime_ns: child.meta.mtime_ns,
                kind: child.meta.kind,
            },
        );
        if child.meta.kind == FileKind::Directory {
            walk(fs, &child.path, entries)?;
        }
    }
    Ok(())
}

fn stamp_path(
    fs: &dyn FileSystem,
    path: &Path,
    entries: &mut BTreeMap<PathBuf, EntryStamp>,
) -> Result<(), PlatformError> {
    match fs.metadata(path) {
        Ok(meta) => {
            entries.insert(
                path.to_path_buf(),
                EntryStamp {
                    size: meta.size,
                    mtime_ns: meta.mtime_ns,
                    kind: meta.kind,
                },
            );
            Ok(())
        }
        Err(error) if error.io_kind() == Some(std::io::ErrorKind::NotFound) => Ok(()),
        Err(error) => Err(error),
    }
}
