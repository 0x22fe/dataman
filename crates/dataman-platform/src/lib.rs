//! Per-OS file layer for dataman.
//!
//! All file access goes through [`FileSystem`]. Tests swap in [`FaultFs`], which
//! can fail, hang or report a crash at any step. Only this crate may use
//! `unsafe`, and only in the OS backends.

#![deny(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod compare;
mod device;
mod error;
mod exclude;
mod fault;
mod fs;
mod identity;
mod meta;
mod reader;
mod real;
#[cfg(any(windows, test))]
mod recycle_info;
mod sys;
mod timeout;
mod trash;
mod watch;

pub use compare::{
    ChangeObservation, DiskComparison, PathObservation, RecordedPath, compare_recorded_change,
    observe_path, path_exists,
};
pub use device::{DeviceInfo, fs_ignores_case, fs_lacks_hard_links, is_network_fs};
pub use error::PlatformError;
pub use exclude::DataFolderExclusion;
pub use fault::{Fault, FaultFs, FaultKind, FsOp, wait_until};
pub use fs::FileSystem;
pub use identity::FileId;
pub use meta::{DirEntry, FileKind, FileMeta, TrashReceipt};
pub use reader::{FileReader, OsFileReader, WrappedReader};
pub use real::{RealFs, path_is_network};
pub use timeout::{DEVICE_QUERY_TIMEOUT, with_timeout};
pub use watch::{FolderWatch, WatchEvent, WatchPoll};

/// Kill this process at once. Test crash points use this so Drop does not run.
pub fn abort_process() -> ! {
    #[cfg(windows)]
    {
        sys::windows::abort_process();
    }
    #[cfg(not(windows))]
    {
        std::process::abort();
    }
}

/// True when `pid` still names a live process.
#[must_use]
pub fn pid_is_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        sys::windows::pid_is_alive(pid)
    }
    #[cfg(target_os = "linux")]
    {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        false
    }
}

pub use dataman_model;
