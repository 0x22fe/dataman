//! Windows metadata, identity, rename, devices, network drives and trash.

#![allow(unsafe_code)]

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::ptr;

use crate::device::DeviceInfo;
use crate::error::PlatformError;
use crate::identity::FileId;
use crate::meta::{FileKind, FileMeta};
use dataman_model::{DeviceCapability, DeviceClass};
use windows_sys::Win32::Foundation::{
    CloseHandle, FILETIME, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE, STILL_ACTIVE,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN,
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileStandardInfo, FlushFileBuffers, GetDiskFreeSpaceExW,
    GetDriveTypeW, GetFileInformationByHandle, GetFileInformationByHandleEx, GetLogicalDrives,
    GetVolumeInformationW, MOVEFILE_WRITE_THROUGH, MoveFileExW, OPEN_EXISTING,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, SetErrorMode,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery,
    STORAGE_PROPERTY_QUERY, StorageDeviceSeekPenaltyProperty,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, GetProcessTimes, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, TerminateProcess,
};

const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;

/// No-op on Windows; placeholders are detected from attributes.
pub fn prepare_cloud_policy() {}

/// Kill this process at once. Drop does not run, and Windows Error Reporting
/// does not hold the process open while it writes a crash dump.
pub fn abort_process() -> ! {
    // SAFETY: SetErrorMode only changes this process's error-dialog flags.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    }
    // SAFETY: GetCurrentProcess returns a pseudo-handle for this process.
    // TerminateProcess ends the process immediately.
    unsafe {
        TerminateProcess(GetCurrentProcess(), 99);
    }
    std::process::abort();
}

/// One live process from a Toolhelp snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProcessEntry {
    /// Process id.
    pub pid: u32,
    /// Parent process id.
    pub ppid: u32,
    /// Creation time as a Windows file time, or 0 when it cannot be read.
    pub start: u64,
}

/// List live processes without starting PowerShell or another console host.
///
/// The hook self-test runs under the GitHub Actions `pwsh` step. Starting
/// Windows PowerShell or `pwsh` to read the process table can close that
/// step's console pipe.
#[must_use]
pub fn list_processes() -> Vec<ProcessEntry> {
    // SAFETY: TH32CS_SNAPPROCESS asks for a process snapshot of the system.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    // SAFETY: PROCESSENTRY32W is a plain C struct. dwSize must be set before use.
    let mut entry = unsafe { std::mem::zeroed::<PROCESSENTRY32W>() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut rows = Vec::new();
    // SAFETY: `snapshot` is a live Toolhelp handle and `entry` is a valid out pointer.
    let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) };
    while ok != 0 {
        rows.push(ProcessEntry {
            pid: entry.th32ProcessID,
            ppid: entry.th32ParentProcessID,
            start: process_start(entry.th32ProcessID),
        });
        // SAFETY: `snapshot` stays open until the loop ends, and `entry` is reused.
        ok = unsafe { Process32NextW(snapshot, &mut entry) };
    }
    // SAFETY: `snapshot` was returned by CreateToolhelp32Snapshot and is not used again.
    unsafe {
        CloseHandle(snapshot);
    }
    rows
}

fn process_start(pid: u32) -> u64 {
    if pid == 0 {
        return 0;
    }
    // SAFETY: OpenProcess with query rights does not take ownership of the pid.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return 0;
    }
    // SAFETY: FILETIME is a plain C struct of two integers.
    let mut created = unsafe { std::mem::zeroed::<FILETIME>() };
    let mut exit = created;
    let mut kernel = created;
    let mut user = created;
    // SAFETY: `handle` is a live process handle and the FILETIME pointers are valid.
    let ok = unsafe { GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user) };
    // SAFETY: `handle` was returned by OpenProcess and is not used again.
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 {
        return 0;
    }
    (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime)
}

/// True when `pid` still names a live process.
#[must_use]
pub fn pid_is_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    // SAFETY: OpenProcess with query rights does not take ownership of the pid.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return false;
    }
    let mut code = 0;
    // SAFETY: `handle` is a live process handle and `code` is a valid out pointer.
    let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
    // SAFETY: `handle` was returned by OpenProcess and is not used again.
    unsafe {
        CloseHandle(handle);
    }
    ok != 0 && code == STILL_ACTIVE as u32
}

/// Metadata without following a reparse point.
pub fn metadata(path: &Path) -> Result<FileMeta, PlatformError> {
    let wide = wide_path(path);
    let handle = open_handle(path, &wide)?;
    // SAFETY: BY_HANDLE_FILE_INFORMATION is a plain C struct of integers.
    let mut info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
    // SAFETY: `handle` is a live file handle and `info` is a valid out pointer.
    let ok = unsafe { GetFileInformationByHandle(handle, &mut info) };
    let allocated = allocation_size(handle);
    close(handle);
    if ok == 0 {
        return Err(PlatformError::io(path, io::Error::last_os_error()));
    }
    let attrs = info.dwFileAttributes;
    let kind = if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        FileKind::Symlink
    } else if attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
        FileKind::Directory
    } else {
        FileKind::File
    };
    let size = (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow);
    let file_index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    let mtime_ns = filetime_to_unix_ns(
        info.ftLastWriteTime.dwLowDateTime,
        info.ftLastWriteTime.dwHighDateTime,
    );
    Ok(FileMeta {
        path: path.to_path_buf(),
        kind,
        size,
        allocated,
        mtime_ns,
        ctime_ns: None,
        file_id: Some(FileId::from_windows(
            u64::from(info.dwVolumeSerialNumber),
            file_index,
        )),
        link_count: Some(u64::from(info.nNumberOfLinks)),
        cloud_placeholder: is_placeholder(attrs),
        hidden: attrs & FILE_ATTRIBUTE_HIDDEN != 0,
        mode: None,
    })
}

fn allocation_size(handle: HANDLE) -> Option<u64> {
    // SAFETY: FILE_STANDARD_INFO is a plain C struct of integers.
    let mut info = unsafe { std::mem::zeroed::<FILE_STANDARD_INFO>() };
    // SAFETY: `handle` is a live file handle and `info` is a valid out pointer.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStandardInfo,
            (&mut info as *mut FILE_STANDARD_INFO).cast(),
            u32::try_from(std::mem::size_of::<FILE_STANDARD_INFO>()).unwrap_or(0),
        )
    };
    if ok == 0 {
        None
    } else {
        u64::try_from(info.AllocationSize).ok()
    }
}

fn is_placeholder(attrs: u32) -> bool {
    attrs & FILE_ATTRIBUTE_OFFLINE != 0
        || attrs & FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS != 0
        || attrs & FILE_ATTRIBUTE_RECALL_ON_OPEN != 0
}

fn filetime_to_unix_ns(low: u32, high: u32) -> Option<i128> {
    let ticks = (u64::from(high) << 32) | u64::from(low);
    const EPOCH_DIFF: u64 = 116_444_736_000_000_000;
    if ticks < EPOCH_DIFF {
        return None;
    }
    Some(i128::from(ticks - EPOCH_DIFF) * 100)
}

/// Open a regular file for sequential reads. Placeholders are refused.
pub fn open_read(path: &Path) -> Result<Box<dyn crate::reader::FileReader>, PlatformError> {
    let meta = metadata(path)?;
    if meta.kind == FileKind::Symlink {
        return Err(PlatformError::io(
            path,
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to read a reparse point",
            ),
        ));
    }
    if meta.cloud_placeholder {
        return Err(PlatformError::CloudPlaceholder {
            path: path.to_path_buf(),
        });
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|source| PlatformError::io(path, source))?;
    Ok(Box::new(crate::reader::OsFileReader::new(
        path.to_path_buf(),
        file,
    )))
}

/// Create a new file.
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<(), PlatformError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|source| {
            if source.kind() == io::ErrorKind::AlreadyExists {
                PlatformError::AlreadyExists {
                    path: path.to_path_buf(),
                }
            } else {
                PlatformError::io(path, source)
            }
        })?;
    file.write_all(bytes)
        .map_err(|source| PlatformError::io(path, source))?;
    file.sync_all()
        .map_err(|source| PlatformError::io(path, source))?;
    Ok(())
}

/// Rename without overwrite.
pub fn rename_noreplace(from: &Path, to: &Path) -> Result<(), PlatformError> {
    let from_w = wide_path(from);
    let to_w = wide_path(to);
    // SAFETY: both buffers are NUL-terminated UTF-16 paths. Flags omit REPLACE.
    let ok = unsafe { MoveFileExW(from_w.as_ptr(), to_w.as_ptr(), MOVEFILE_WRITE_THROUGH) };
    if ok == 0 {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::AlreadyExists || error.raw_os_error() == Some(183) {
            return Err(PlatformError::AlreadyExists {
                path: to.to_path_buf(),
            });
        }
        return Err(PlatformError::io(from, error));
    }
    if let Some(parent) = to.parent() {
        let _ = sync_dir(parent);
    }
    Ok(())
}

/// Flush a file.
pub fn sync_file(path: &Path) -> Result<(), PlatformError> {
    let file = fs::File::open(path).map_err(|source| PlatformError::io(path, source))?;
    file.sync_all()
        .map_err(|source| PlatformError::io(path, source))
}

/// Flush a directory handle.
pub fn sync_dir(path: &Path) -> Result<(), PlatformError> {
    let wide = wide_path(path);
    let handle = open_handle(path, &wide)?;
    // SAFETY: `handle` is a live directory handle.
    let ok = unsafe { FlushFileBuffers(handle) };
    close(handle);
    if ok == 0 {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::InvalidInput {
            return Ok(());
        }
        return Err(PlatformError::io(path, error));
    }
    Ok(())
}

/// List drive letters.
pub fn list_devices() -> Result<Vec<DeviceInfo>, PlatformError> {
    // SAFETY: GetLogicalDrives takes no pointers.
    let mask = unsafe { GetLogicalDrives() };
    let mut devices = Vec::new();
    for index in 0..26 {
        if mask & (1 << index) == 0 {
            continue;
        }
        let letter = (b'A' + index) as char;
        let root = PathBuf::from(format!("{letter}:\\"));
        if let Ok(device) = device_from_root(&root) {
            devices.push(device);
        }
    }
    Ok(devices)
}

/// Device for `path`.
pub fn device_for_path(path: &Path) -> Result<DeviceInfo, PlatformError> {
    let text = path.to_string_lossy();
    if text.starts_with(r"\\") || text.starts_with("//") {
        return Ok(DeviceInfo {
            stable_key: format!("unc:{text}"),
            label: None,
            class: DeviceClass::Network,
            fs_type: "UNC".to_string(),
            mount_path: path.to_path_buf(),
            capabilities: 0,
            total_bytes: None,
            free_bytes: None,
        });
    }
    let root = drive_root(path)?;
    device_from_root(&root)
}

fn device_from_root(root: &Path) -> Result<DeviceInfo, PlatformError> {
    let wide = wide_path(root);
    // SAFETY: `wide` is a NUL-terminated drive root such as `C:\`.
    let drive_type = unsafe { GetDriveTypeW(wide.as_ptr()) };
    let class = match drive_type {
        2 => DeviceClass::Removable,
        4 => DeviceClass::Network,
        5 => DeviceClass::Optical,
        6 => DeviceClass::Virtual,
        _ => DeviceClass::Internal,
    };
    let mut fs_name = [0u16; 32];
    let mut label = [0u16; 64];
    let mut serial = 0u32;
    let mut max_component = 0u32;
    let mut flags = 0u32;
    // SAFETY: all out pointers refer to live buffers.
    let ok = unsafe {
        GetVolumeInformationW(
            wide.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            &mut serial,
            &mut max_component,
            &mut flags,
            fs_name.as_mut_ptr(),
            fs_name.len() as u32,
        )
    };
    let fs_type = if ok == 0 {
        "unknown".to_string()
    } else {
        utf16_to_string(&fs_name)
    };
    let label_text = utf16_to_string(&label);
    let mut total = 0u64;
    let mut free = 0u64;
    // SAFETY: out pointers are live u64s.
    unsafe {
        GetDiskFreeSpaceExW(wide.as_ptr(), ptr::null_mut(), &mut total, &mut free);
    }
    let mut capabilities = DeviceCapability::HARD_LINKS;
    if fs_type.eq_ignore_ascii_case("ReFS") {
        capabilities |= DeviceCapability::CLONES;
    }
    if matches!(
        fs_type.to_ascii_uppercase().as_str(),
        "FAT" | "FAT32" | "EXFAT"
    ) {
        capabilities &= !DeviceCapability::HARD_LINKS;
        capabilities |= DeviceCapability::IGNORES_CASE;
    }
    if fs_type.eq_ignore_ascii_case("NTFS") {
        capabilities |= DeviceCapability::IGNORES_CASE;
    }
    match seek_penalty(root) {
        Some(true) => capabilities |= DeviceCapability::SPINNING_DISK,
        Some(false) => capabilities |= DeviceCapability::SOLID_STATE,
        None => {}
    }
    Ok(DeviceInfo {
        stable_key: format!("winvol:{serial:08x}"),
        label: if label_text.is_empty() {
            None
        } else {
            Some(label_text)
        },
        class,
        fs_type,
        mount_path: root.to_path_buf(),
        capabilities,
        total_bytes: Some(total),
        free_bytes: Some(free),
    })
}

/// `Some(true)` when the volume incurs a seek penalty (spinning disk).
fn seek_penalty(root: &Path) -> Option<bool> {
    let text = root.to_string_lossy();
    let letter = text.chars().next()?;
    let device = format!(r"\\.\{letter}:");
    let wide = wide_path(Path::new(&device));
    // SAFETY: `wide` is a NUL-terminated device path such as `\\.\C:`.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    // SAFETY: DEVICE_SEEK_PENALTY_DESCRIPTOR is a plain C struct.
    let mut descriptor = unsafe { std::mem::zeroed::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() };
    let mut returned = 0u32;
    // SAFETY: `handle` is live; query and descriptor are valid buffers.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            ptr::from_ref(&query).cast(),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            ptr::from_mut(&mut descriptor).cast(),
            std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
            &mut returned,
            ptr::null_mut(),
        )
    };
    close(handle);
    if ok == 0 {
        return None;
    }
    Some(descriptor.IncursSeekPenalty)
}

fn drive_root(path: &Path) -> Result<PathBuf, PlatformError> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|source| PlatformError::io(path, source))?
            .join(path)
    };
    let text = absolute.to_string_lossy();
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        let letter = text.chars().next().unwrap_or('C');
        return Ok(PathBuf::from(format!("{letter}:\\")));
    }
    Err(PlatformError::io(
        path,
        io::Error::new(io::ErrorKind::InvalidInput, "path has no drive letter"),
    ))
}

fn open_handle(path: &Path, wide: &[u16]) -> Result<HANDLE, PlatformError> {
    // SAFETY: `wide` is a NUL-terminated path.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(PlatformError::io(path, io::Error::last_os_error()));
    }
    Ok(handle)
}

/// Clone `from` to `to` when ReFS block cloning is available.
///
/// This build reports cloning as unsupported on Windows and lets the caller
/// store the patch with a warning. ReFS clone ioctls need extra privileges
/// and a matching cluster layout.
pub fn clone_file(from: &Path, to: &Path) -> Result<(), PlatformError> {
    if to.exists() {
        return Err(PlatformError::AlreadyExists {
            path: to.to_path_buf(),
        });
    }
    let _ = from;
    Err(PlatformError::io(
        from,
        io::Error::new(
            io::ErrorKind::Unsupported,
            "this filesystem cannot clone files",
        ),
    ))
}

fn close(handle: HANDLE) {
    // SAFETY: `handle` was returned by CreateFileW and is not used again.
    unsafe {
        CloseHandle(handle);
    }
}

fn wide_path(path: &Path) -> Vec<u16> {
    OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn utf16_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|unit| *unit == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}
