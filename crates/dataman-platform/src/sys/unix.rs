//! Unix metadata, identity, rename, devices and durability.

#![allow(unsafe_code)]

use std::ffi::{CString, OsStr};
#[cfg(target_os = "linux")]
use std::fs;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use dataman_model::{DeviceCapability, DeviceClass};

use crate::device::{DeviceInfo, fs_ignores_case, fs_lacks_hard_links, is_network_fs};
use crate::error::PlatformError;
use crate::identity::FileId;
use crate::meta::{FileKind, FileMeta};

/// Current user id, used for per-volume trash folders.
#[must_use]
pub fn uid() -> u32 {
    // SAFETY: getuid has no preconditions.
    unsafe { libc::getuid() }
}

/// Kill this process at once. Drop does not run, and a piped core handler
/// such as `systemd-coredump` does not hold the process open.
#[cfg(target_os = "linux")]
pub fn abort_process() -> ! {
    disable_core_dump();
    std::process::abort();
}

/// Stop this process from handing a core dump to the kernel's pipe handler.
///
/// A pipe handler still runs when the core size limit is 0, and the crashing
/// process waits until that handler exits. Clearing the dumpable flag skips
/// the handler, so a crash-test abort ends immediately.
#[cfg(target_os = "linux")]
pub fn disable_core_dump() {
    // SAFETY: prctl with PR_SET_DUMPABLE only changes this process.
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 0);
    }
}

/// True when this process will not hand a core dump to a pipe handler.
#[cfg(all(test, target_os = "linux"))]
pub fn core_dump_disabled() -> bool {
    // SAFETY: prctl with PR_GET_DUMPABLE only reads this process.
    unsafe { libc::prctl(libc::PR_GET_DUMPABLE) == 0 }
}

/// Prepare the process so reading a dataless cloud file fails instead of downloading.
pub fn prepare_cloud_policy() {
    #[cfg(target_os = "macos")]
    {
        // IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES = 3
        // IOPOL_SCOPE_PROCESS = 0
        // IOPOL_MATERIALIZE_DATALESS_FILES_OFF = 1
        unsafe extern "C" {
            fn setiopolicy_np(iotype: i32, scope: i32, policy: i32) -> i32;
        }
        // SAFETY: setiopolicy_np is the documented process-wide policy call.
        unsafe {
            setiopolicy_np(3, 0, 1);
        }
    }
}

/// Metadata without following a symlink.
pub fn metadata(path: &Path) -> Result<FileMeta, PlatformError> {
    let c_path = c_string(path)?;
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `c_path` is a valid C string and `stat` is a valid out pointer.
    let rc = unsafe { libc::lstat(c_path.as_ptr(), stat.as_mut_ptr()) };
    if rc != 0 {
        return Err(PlatformError::io(path, io::Error::last_os_error()));
    }
    // SAFETY: lstat succeeded, so `stat` is initialised.
    let stat = unsafe { stat.assume_init() };
    Ok(meta_from_stat(path, &stat))
}

fn meta_from_stat(path: &Path, stat: &libc::stat) -> FileMeta {
    let kind = if stat.st_mode & libc::S_IFMT == libc::S_IFLNK {
        FileKind::Symlink
    } else if stat.st_mode & libc::S_IFMT == libc::S_IFDIR {
        FileKind::Directory
    } else if stat.st_mode & libc::S_IFMT == libc::S_IFREG {
        FileKind::File
    } else {
        FileKind::Other
    };
    let mtime_ns = i128::from(stat.st_mtime)
        .saturating_mul(1_000_000_000)
        .saturating_add(mtime_nsec(stat));
    let ctime_ns = i128::from(stat.st_ctime)
        .saturating_mul(1_000_000_000)
        .saturating_add(ctime_nsec(stat));
    FileMeta {
        path: path.to_path_buf(),
        kind,
        size: u64::try_from(stat.st_size).unwrap_or(0),
        allocated: Some(widen_u64(stat.st_blocks).saturating_mul(512)),
        mtime_ns: Some(mtime_ns),
        ctime_ns: Some(ctime_ns),
        file_id: Some(FileId::from_unix(
            widen_u64(stat.st_dev),
            widen_u64(stat.st_ino),
        )),
        link_count: Some(widen_u64(stat.st_nlink)),
        cloud_placeholder: is_dataless(stat),
        hidden: path
            .file_name()
            .is_some_and(|name| name.as_bytes().first() == Some(&b'.')),
        mode: Some(widen_u32(stat.st_mode)),
    }
}

fn mtime_nsec(stat: &libc::stat) -> i128 {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        i128::from(stat.st_mtime_nsec)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = stat;
        0
    }
}

fn ctime_nsec(stat: &libc::stat) -> i128 {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        i128::from(stat.st_ctime_nsec)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = stat;
        0
    }
}

fn is_dataless(stat: &libc::stat) -> bool {
    #[cfg(target_os = "macos")]
    {
        const SF_DATALESS: u32 = 0x4000_0000;
        stat.st_flags & SF_DATALESS != 0
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = stat;
        false
    }
}

/// Open a regular file for sequential reads without following a symlink.
pub fn open_read(path: &Path) -> Result<Box<dyn crate::reader::FileReader>, PlatformError> {
    let meta = metadata(path)?;
    if meta.kind == FileKind::Symlink {
        return Err(PlatformError::io(
            path,
            io::Error::new(io::ErrorKind::InvalidInput, "refusing to read a symlink"),
        ));
    }
    if meta.cloud_placeholder {
        return Err(PlatformError::CloudPlaceholder {
            path: path.to_path_buf(),
        });
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|source| PlatformError::io(path, source))?;
    Ok(Box::new(crate::reader::OsFileReader::new(
        path.to_path_buf(),
        file,
    )))
}

/// Create a new file without overwrite.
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
    use std::io::Write;
    file.write_all(bytes)
        .map_err(|source| PlatformError::io(path, source))?;
    file.sync_all()
        .map_err(|source| PlatformError::io(path, source))?;
    Ok(())
}

/// Rename without replacing an existing destination.
pub fn rename_noreplace(from: &Path, to: &Path) -> Result<(), PlatformError> {
    let from_c = c_string(from)?;
    let to_c = c_string(to)?;
    #[cfg(target_os = "linux")]
    {
        // SAFETY: both paths are valid C strings. RENAME_NOREPLACE never overwrites.
        // musl 1.2.4 does not export renameat2, so the static Linux builds use the syscall.
        let rc = unsafe {
            #[cfg(target_env = "musl")]
            {
                libc::syscall(
                    libc::SYS_renameat2,
                    libc::AT_FDCWD,
                    from_c.as_ptr(),
                    libc::AT_FDCWD,
                    to_c.as_ptr(),
                    libc::RENAME_NOREPLACE,
                ) as i32
            }
            #[cfg(not(target_env = "musl"))]
            {
                libc::renameat2(
                    libc::AT_FDCWD,
                    from_c.as_ptr(),
                    libc::AT_FDCWD,
                    to_c.as_ptr(),
                    libc::RENAME_NOREPLACE,
                )
            }
        };
        if rc != 0 {
            return Err(rename_error(to, io::Error::last_os_error()));
        }
    }
    #[cfg(target_os = "macos")]
    {
        const RENAME_EXCL: u32 = 0x0000_0004;
        // SAFETY: both paths are valid C strings. RENAME_EXCL never overwrites.
        let rc = unsafe { libc::renamex_np(from_c.as_ptr(), to_c.as_ptr(), RENAME_EXCL) };
        if rc != 0 {
            return Err(rename_error(to, io::Error::last_os_error()));
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        if to.exists() {
            return Err(PlatformError::AlreadyExists {
                path: to.to_path_buf(),
            });
        }
        fs::rename(from, to).map_err(|source| PlatformError::io(from, source))?;
    }
    if let Some(parent) = to.parent() {
        let _ = sync_dir(parent);
    }
    if let Some(parent) = from.parent() {
        let _ = sync_dir(parent);
    }
    Ok(())
}

fn rename_error(to: &Path, source: io::Error) -> PlatformError {
    if source.kind() == io::ErrorKind::AlreadyExists || source.raw_os_error() == Some(libc::EEXIST)
    {
        PlatformError::AlreadyExists {
            path: to.to_path_buf(),
        }
    } else {
        PlatformError::io(to, source)
    }
}

/// Flush a file with the strongest available sync.
pub fn sync_file(path: &Path) -> Result<(), PlatformError> {
    let file = File::open(path).map_err(|source| PlatformError::io(path, source))?;
    file.sync_all()
        .map_err(|source| PlatformError::io(path, source))
}

/// Flush a directory.
pub fn sync_dir(path: &Path) -> Result<(), PlatformError> {
    let file = File::open(path).map_err(|source| PlatformError::io(path, source))?;
    match file.sync_all() {
        Ok(()) => Ok(()),
        Err(error) => {
            // Some network filesystems reject directory fsync.
            if error.kind() == io::ErrorKind::InvalidInput
                || error.raw_os_error() == Some(libc::ENOTSUP)
                || error.raw_os_error() == Some(libc::EOPNOTSUPP)
            {
                Ok(())
            } else {
                Err(PlatformError::io(path, error))
            }
        }
    }
}

/// List devices.
pub fn list_devices() -> Result<Vec<DeviceInfo>, PlatformError> {
    #[cfg(target_os = "linux")]
    {
        linux_devices()
    }
    #[cfg(target_os = "macos")]
    {
        macos_devices()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Ok(Vec::new())
    }
}

/// Device for `path`.
pub fn device_for_path(path: &Path) -> Result<DeviceInfo, PlatformError> {
    let absolute = absolute_existing(path)?;
    let devices = list_devices()?;
    let mut best: Option<DeviceInfo> = None;
    for device in devices {
        if absolute.starts_with(&device.mount_path) {
            let better = best.as_ref().is_none_or(|current| {
                device.mount_path.as_os_str().len() >= current.mount_path.as_os_str().len()
            });
            if better {
                best = Some(device);
            }
        }
    }
    best.ok_or_else(|| {
        PlatformError::io(
            path,
            io::Error::new(io::ErrorKind::NotFound, "no mount covers this path"),
        )
    })
}

fn absolute_existing(path: &Path) -> Result<PathBuf, PlatformError> {
    let mut current = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|source| PlatformError::io(path, source))?
            .join(path)
    };
    while !current.exists() {
        if !current.pop() {
            break;
        }
    }
    Ok(current)
}

#[cfg(target_os = "linux")]
fn linux_devices() -> Result<Vec<DeviceInfo>, PlatformError> {
    let mountinfo = fs::read_to_string("/proc/self/mountinfo")
        .map_err(|source| PlatformError::io("/proc/self/mountinfo", source))?;
    let mut devices = Vec::new();
    for line in mountinfo.lines() {
        let Some((mount_path, fs_type, source)) = parse_mountinfo_line(line) else {
            continue;
        };
        devices.push(device_from_parts(mount_path, fs_type, source, None));
    }
    Ok(devices)
}

#[cfg(target_os = "linux")]
fn parse_mountinfo_line(line: &str) -> Option<(PathBuf, String, String)> {
    let (before, after) = line.split_once(" - ")?;
    let mount_point = before.split_whitespace().nth(4)?;
    let mut after_parts = after.split_whitespace();
    let fs_type = after_parts.next()?.to_string();
    let source = after_parts.next().unwrap_or("").to_string();
    Some((PathBuf::from(unescape_mount(mount_point)), fs_type, source))
}

#[cfg(target_os = "linux")]
fn unescape_mount(value: &str) -> String {
    let mut out = String::new();
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\' && index + 3 < bytes.len() {
            let oct = &value[index + 1..index + 4];
            if let Ok(code) = u8::from_str_radix(oct, 8) {
                out.push(code as char);
                index += 4;
                continue;
            }
        }
        out.push(bytes[index] as char);
        index += 1;
    }
    out
}

#[cfg(target_os = "macos")]
fn macos_devices() -> Result<Vec<DeviceInfo>, PlatformError> {
    // SAFETY: a null buffer asks getfsstat for the mount count.
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    if count < 0 {
        return Err(PlatformError::io("/", io::Error::last_os_error()));
    }
    // SAFETY: a zeroed statfs is a valid empty mount record that getfsstat fills.
    let mut buf = vec![unsafe { std::mem::zeroed::<libc::statfs>() }; count as usize];
    let bytes = (buf.len() * std::mem::size_of::<libc::statfs>()) as libc::c_int;
    // SAFETY: `buf` is large enough for `count` statfs records.
    let filled = unsafe { libc::getfsstat(buf.as_mut_ptr(), bytes, libc::MNT_NOWAIT) };
    if filled < 0 {
        return Err(PlatformError::io("/", io::Error::last_os_error()));
    }
    buf.truncate(filled as usize);
    let mut devices = Vec::new();
    for stat in buf {
        let mount_path = c_buf_to_path(&stat.f_mntonname);
        let fs_type = c_buf_to_string(&stat.f_fstypename);
        let source = c_buf_to_string(&stat.f_mntfromname);
        let local = stat.f_flags & (libc::MNT_LOCAL as u32) != 0;
        let mut device = device_from_parts(mount_path, fs_type, source, None);
        if !local {
            device.class = DeviceClass::Network;
        }
        devices.push(device);
    }
    Ok(devices)
}

#[cfg(target_os = "macos")]
fn c_buf_to_string(buf: &[libc::c_char]) -> String {
    let bytes: Vec<u8> = buf
        .iter()
        .copied()
        .take_while(|byte| *byte != 0)
        .map(|byte| byte as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(target_os = "macos")]
fn c_buf_to_path(buf: &[libc::c_char]) -> PathBuf {
    PathBuf::from(c_buf_to_string(buf))
}

fn device_from_parts(
    mount_path: PathBuf,
    fs_type: String,
    source: String,
    label: Option<String>,
) -> DeviceInfo {
    let class = classify(&fs_type, &mount_path);
    let mut capabilities = 0;
    if !fs_lacks_hard_links(&fs_type) {
        capabilities |= DeviceCapability::HARD_LINKS;
    }
    if matches!(
        fs_type.to_ascii_lowercase().as_str(),
        "apfs" | "btrfs" | "xfs" | "refs"
    ) {
        capabilities |= DeviceCapability::CLONES;
    }
    if fs_ignores_case(&fs_type) {
        capabilities |= DeviceCapability::IGNORES_CASE;
    }
    if fs_type.eq_ignore_ascii_case("apfs") {
        capabilities |= DeviceCapability::NORMALIZES_NAMES;
    }
    match media_kind(&source) {
        Some(true) => capabilities |= DeviceCapability::SPINNING_DISK,
        Some(false) => capabilities |= DeviceCapability::SOLID_STATE,
        None => {}
    }
    DeviceInfo {
        stable_key: if source.is_empty() {
            format!("mount:{}", mount_path.display())
        } else {
            source
        },
        label,
        class,
        fs_type,
        mount_path,
        capabilities,
        total_bytes: None,
        free_bytes: None,
    }
}

fn classify(fs_type: &str, mount_path: &Path) -> DeviceClass {
    if is_network_fs(fs_type) {
        return DeviceClass::Network;
    }
    let lower = fs_type.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "tmpfs"
            | "devtmpfs"
            | "overlay"
            | "squashfs"
            | "ramfs"
            | "proc"
            | "sysfs"
            | "cgroup"
            | "cgroup2"
            | "devfs"
            | "autofs"
    ) {
        return DeviceClass::Virtual;
    }
    if matches!(lower.as_str(), "iso9660" | "udf" | "cd9660") {
        return DeviceClass::Optical;
    }
    let mount = mount_path.to_string_lossy();
    if mount.starts_with("/media")
        || mount.starts_with("/run/media")
        || mount.starts_with("/Volumes")
    {
        return DeviceClass::Removable;
    }
    DeviceClass::Internal
}

fn widen_u64<T: TryInto<u64>>(value: T) -> u64 {
    value.try_into().unwrap_or(0)
}

fn widen_u32<T: TryInto<u32>>(value: T) -> u32 {
    value.try_into().unwrap_or(0)
}

/// `Some(true)` when the source is a spinning disk, `Some(false)` when it is
/// solid-state, and `None` when the OS does not say.
fn media_kind(source: &str) -> Option<bool> {
    #[cfg(target_os = "linux")]
    {
        linux_rotational(source)
    }
    #[cfg(target_os = "macos")]
    {
        macos_rotational(source)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = source;
        None
    }
}

#[cfg(target_os = "linux")]
fn linux_rotational(source: &str) -> Option<bool> {
    let name = source.strip_prefix("/dev/")?;
    let name = name.rsplit('/').next().unwrap_or(name);
    let candidates = [
        format!("/sys/block/{name}/queue/rotational"),
        format!("/sys/class/block/{name}/queue/rotational"),
        format!("/sys/class/block/{name}/../queue/rotational"),
    ];
    for path in candidates {
        if let Ok(text) = fs::read_to_string(&path) {
            return match text.trim() {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            };
        }
    }
    None
}

/// Whole-disk name for a macOS source such as `/dev/disk1s2`.
///
/// Partition slices share the parent disk's media type, so the ioctl runs on
/// `disk1` rather than `disk1s2`.
#[cfg(any(target_os = "macos", test))]
fn macos_whole_disk_name(source: &str) -> Option<String> {
    let name = source.strip_prefix("/dev/")?;
    if let Some(index) = name.find('s') {
        // disk1s2 -> disk1
        if let Some(rest) = name.strip_prefix("disk") {
            if let Some(s) = rest.find('s') {
                Some(format!("disk{}", &rest[..s]))
            } else {
                Some(name.to_string())
            }
        } else {
            Some(name[..index].to_string())
        }
    } else {
        Some(name.to_string())
    }
}

#[cfg(target_os = "macos")]
fn macos_rotational(source: &str) -> Option<bool> {
    let disk = macos_whole_disk_name(source)?;
    let path = format!("/dev/{disk}");
    let c_path = CString::new(path).ok()?;
    // SAFETY: opening a disk device for ioctl; failure is reported as unknown.
    let fd = unsafe { libc::open(c_path.as_ptr(), libc::O_RDONLY) };
    if fd < 0 {
        return None;
    }
    let mut solid: u32 = 0;
    // DKIOCISSOLIDSTATE = _IOR('d', 90, uint32_t) on Darwin.
    const DKIOCISSOLIDSTATE: libc::c_ulong = 0x4004_645a;
    // SAFETY: `fd` is open and `solid` is a live u32.
    let rc = unsafe { libc::ioctl(fd, DKIOCISSOLIDSTATE, &mut solid) };
    // SAFETY: `fd` was returned by open.
    unsafe {
        libc::close(fd);
    }
    if rc != 0 {
        return None;
    }
    Some(solid == 0)
}

/// Clone `from` to `to` with the OS copy-on-write call. Never overwrites.
pub fn clone_file(from: &Path, to: &Path) -> Result<(), PlatformError> {
    if to.exists() {
        return Err(PlatformError::AlreadyExists {
            path: to.to_path_buf(),
        });
    }
    #[cfg(target_os = "macos")]
    {
        let src = c_string(from)?;
        let dst = c_string(to)?;
        // SAFETY: both paths are valid C strings; clonefile does not follow a
        // destination that we already refused.
        let rc = unsafe { libc::clonefile(src.as_ptr(), dst.as_ptr(), 0) };
        if rc == 0 {
            Ok(())
        } else {
            Err(PlatformError::io(from, io::Error::last_os_error()))
        }
    }
    #[cfg(target_os = "linux")]
    {
        linux_ficlone(from, to)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Err(PlatformError::io(
            from,
            io::Error::new(
                io::ErrorKind::Unsupported,
                "this filesystem cannot clone files",
            ),
        ))
    }
}

#[cfg(target_os = "linux")]
fn linux_ficlone(from: &Path, to: &Path) -> Result<(), PlatformError> {
    use std::os::unix::io::AsRawFd;
    let source = File::open(from).map_err(|source_err| PlatformError::io(from, source_err))?;
    let dest = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)
        .map_err(|source_err| {
            if source_err.kind() == io::ErrorKind::AlreadyExists {
                PlatformError::AlreadyExists {
                    path: to.to_path_buf(),
                }
            } else {
                PlatformError::io(to, source_err)
            }
        })?;
    // libc::FICLONE is libc::Ioctl: c_ulong on Linux gnu, c_int on Linux musl.
    // SAFETY: both descriptors are open files; FICLONE clones extents.
    let rc = unsafe { libc::ioctl(dest.as_raw_fd(), libc::FICLONE, source.as_raw_fd()) };
    if rc == 0 {
        dest.sync_all()
            .map_err(|source_err| PlatformError::io(to, source_err))?;
        return Ok(());
    }
    drop(dest);
    let _ = fs::remove_file(to);
    Err(PlatformError::io(from, io::Error::last_os_error()))
}

fn c_string(path: &Path) -> Result<CString, PlatformError> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| {
        PlatformError::io(
            path,
            io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte"),
        )
    })
}

#[allow(dead_code)]
fn _os_str(_: &OsStr) {}

#[cfg(test)]
mod tests {
    use super::macos_whole_disk_name;

    #[test]
    fn macos_partition_maps_to_the_whole_disk() {
        assert_eq!(
            macos_whole_disk_name("/dev/disk1s2").as_deref(),
            Some("disk1")
        );
        assert_eq!(
            macos_whole_disk_name("/dev/disk1").as_deref(),
            Some("disk1")
        );
        assert_eq!(
            macos_whole_disk_name("/dev/disk12s3").as_deref(),
            Some("disk12")
        );
        assert_eq!(macos_whole_disk_name("disk1s2"), None);
    }
}
