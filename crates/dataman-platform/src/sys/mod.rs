//! OS backends.

#[cfg(unix)]
pub mod unix;
#[cfg(windows)]
pub mod windows;
#[cfg(windows)]
pub mod windows_trash;
