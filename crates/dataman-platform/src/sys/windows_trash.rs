//! Windows Recycle Bin via `ITransferSource::RecycleItem`, which recycles or fails.

#![allow(unsafe_code)]

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Storage::EnhancedStorage::PKEY_FileName;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, BHID_Transfer, FOLDERID_RecycleBinFolder, IEnumShellItems, IShellItem,
    IShellItem2, ITransferSource, KF_FLAG_DEFAULT, PID_DISPLACED_FROM, PSGUID_DISPLACED,
    SHCreateItemFromParsingName, SHGetKnownFolderItem, SIGDN_DESKTOPABSOLUTEPARSING,
    SIGDN_FILESYSPATH, TSF_NORMAL,
};
use windows::core::{Interface, PCWSTR};
use windows_sys::Win32::Storage::FileSystem::{GetLogicalDrives, GetLongPathNameW};

use crate::error::PlatformError;
use crate::identity::FileId;
use crate::meta::TrashReceipt;
use crate::recycle_info::original_path_from_info;

const DISPLACED_FROM: PROPERTYKEY = PROPERTYKEY {
    fmtid: PSGUID_DISPLACED,
    pid: PID_DISPLACED_FROM,
};

/// Recycle `path` or fail. Never falls back to permanent deletion.
pub fn trash(path: &Path, file_id: Option<FileId>) -> Result<TrashReceipt, PlatformError> {
    let _com = ComGuard::new(path)?;
    let item = shell_item(path)?;
    let recycled = recycle_item(path, &item)?;
    if path.exists() {
        return Err(PlatformError::TrashUnavailable {
            path: path.to_path_buf(),
        });
    }
    let mut trash_path = filesystem_path(&recycled).filter(|candidate| candidate.exists());
    if trash_path.is_none() {
        trash_path = find_locked(path, file_id.as_ref())?.and_then(|found| found.trash_path);
    }
    let Some(trash_path) = trash_path.filter(|candidate| candidate.exists()) else {
        return Err(PlatformError::TrashUnavailable {
            path: path.to_path_buf(),
        });
    };
    Ok(TrashReceipt {
        original: path.to_path_buf(),
        trash_path: Some(trash_path),
        file_id,
    })
}

/// Find a recycled item by original path.
pub fn find(
    original: &Path,
    file_id: Option<&FileId>,
) -> Result<Option<TrashReceipt>, PlatformError> {
    match ComGuard::new(original) {
        Ok(_com) => find_locked(original, file_id),
        Err(_) => Ok(find_on_disk(original, file_id)),
    }
}

/// `$I` metadata file that belongs to a recycled `$R` path.
pub fn info_sibling(trash_path: &Path) -> Option<PathBuf> {
    let name = trash_path.file_name()?.to_str()?;
    let rest = name.strip_prefix("$R")?;
    Some(trash_path.with_file_name(format!("$I{rest}")))
}

fn find_locked(
    original: &Path,
    file_id: Option<&FileId>,
) -> Result<Option<TrashReceipt>, PlatformError> {
    if let Ok(Some(found)) = find_in_shell(original, file_id) {
        return Ok(Some(found));
    }
    Ok(find_on_disk(original, file_id))
}

fn find_in_shell(
    original: &Path,
    file_id: Option<&FileId>,
) -> Result<Option<TrashReceipt>, PlatformError> {
    let mut path_match = None;
    for item in recycle_bin_items(original)? {
        let Some(recorded) = original_path_from_item(&item) else {
            continue;
        };
        if !same_windows_path(&recorded, original) {
            continue;
        }
        let trash_path = filesystem_path(&item).filter(|path| path.exists());
        let found_id = trash_path
            .as_ref()
            .and_then(|path| crate::sys::windows::metadata(path).ok())
            .and_then(|meta| meta.file_id);
        let receipt = TrashReceipt {
            original: original.to_path_buf(),
            trash_path,
            file_id: found_id.clone().or_else(|| file_id.cloned()),
        };
        if identity_matches(file_id, found_id.as_ref()) {
            return Ok(Some(receipt));
        }
        if path_match.is_none() {
            path_match = Some(receipt);
        }
    }
    Ok(path_match)
}

fn find_on_disk(original: &Path, file_id: Option<&FileId>) -> Option<TrashReceipt> {
    let mut path_match = None;
    for dir in recycle_sid_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !name.starts_with("$I") {
                continue;
            }
            let Ok(bytes) = std::fs::read(entry.path()) else {
                continue;
            };
            let Some(recorded) = original_path_from_info(&bytes) else {
                continue;
            };
            if !same_windows_path(Path::new(&recorded), original) {
                continue;
            }
            let trash_path = dir.join(format!("$R{}", &name[2..]));
            if crate::sys::windows::metadata(&trash_path).is_err() {
                continue;
            }
            let found_id = crate::sys::windows::metadata(&trash_path)
                .ok()
                .and_then(|meta| meta.file_id);
            let receipt = TrashReceipt {
                original: original.to_path_buf(),
                trash_path: Some(trash_path),
                file_id: found_id.clone().or_else(|| file_id.cloned()),
            };
            if identity_matches(file_id, found_id.as_ref()) {
                return Some(receipt);
            }
            if path_match.is_none() {
                path_match = Some(receipt);
            }
        }
    }
    path_match
}

fn identity_matches(expected: Option<&FileId>, found: Option<&FileId>) -> bool {
    match (expected, found) {
        (Some(expected), Some(found)) => expected == found,
        _ => true,
    }
}

fn original_path_from_item(item: &IShellItem) -> Option<PathBuf> {
    let folder = shell_string(item, &DISPLACED_FROM).ok()?;
    let name = shell_string(item, &PKEY_FileName).ok()?;
    if folder.as_os_str().is_empty() || name.as_os_str().is_empty() {
        return None;
    }
    Some(PathBuf::from(folder).join(name))
}

fn recycle_sid_dirs() -> Vec<PathBuf> {
    // SAFETY: GetLogicalDrives takes no pointers.
    let mask = unsafe { GetLogicalDrives() };
    let mut dirs = Vec::new();
    for index in 0..26 {
        if mask & (1 << index) == 0 {
            continue;
        }
        let letter = (b'A' + index) as char;
        let bin = PathBuf::from(format!(r"{letter}:\$Recycle.Bin"));
        let Ok(entries) = std::fs::read_dir(&bin) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            }
        }
    }
    dirs
}

fn same_windows_path(left: &Path, right: &Path) -> bool {
    normalize_windows_path(left) == normalize_windows_path(right)
}

fn normalize_windows_path(path: &Path) -> String {
    let expanded = expand_long_path(path);
    let mut text = expanded.to_string_lossy().replace('/', "\\");
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        text = stripped.to_string();
    }
    while text.ends_with('\\') && text.len() > 3 {
        text.pop();
    }
    text.to_lowercase()
}

fn expand_long_path(path: &Path) -> PathBuf {
    if let Some(long) = long_path(path) {
        return long;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && let Some(long_parent) = long_path(parent)
    {
        return long_parent.join(name);
    }
    path.to_path_buf()
}

fn long_path(path: &Path) -> Option<PathBuf> {
    let wide = wide_path(path);
    let mut buf = vec![0u16; 512];
    loop {
        // SAFETY: `wide` is NUL-terminated and `buf` is a live writable buffer.
        let written =
            unsafe { GetLongPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
        if written == 0 {
            return None;
        }
        if (written as usize) < buf.len() {
            buf.truncate(written as usize);
            return Some(PathBuf::from(OsString::from_wide(&buf)));
        }
        buf.resize(written as usize + 1, 0);
    }
}

struct ComGuard {
    uninit: bool,
}

impl ComGuard {
    fn new(path: &Path) -> Result<Self, PlatformError> {
        // SAFETY: COM init for this thread. S_FALSE means it was already initialised.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_err() {
            return Err(PlatformError::TrashUnavailable {
                path: path.to_path_buf(),
            });
        }
        Ok(Self { uninit: true })
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninit {
            // SAFETY: paired with the successful CoInitializeEx in `new`.
            unsafe { CoUninitialize() };
        }
    }
}

fn recycle_item(path: &Path, item: &IShellItem) -> Result<IShellItem, PlatformError> {
    // SAFETY: `item` is a live shell item for `path`.
    let folder = unsafe { item.GetParent() }.map_err(|_| PlatformError::TrashUnavailable {
        path: path.to_path_buf(),
    })?;
    // SAFETY: BindToHandler asks the parent folder for its transfer source.
    let source: ITransferSource =
        unsafe { folder.BindToHandler(None, &BHID_Transfer) }.map_err(|_| {
            PlatformError::TrashUnavailable {
                path: path.to_path_buf(),
            }
        })?;
    let recycle_bin = recycle_bin_item(path)?;
    // SAFETY: RecycleItem only recycles; it does not permanently delete.
    unsafe { source.RecycleItem(item, &recycle_bin, TSF_NORMAL.0 as u32) }.map_err(|_| {
        PlatformError::TrashUnavailable {
            path: path.to_path_buf(),
        }
    })
}

fn recycle_bin_item(path: &Path) -> Result<IShellItem, PlatformError> {
    // SAFETY: FOLDERID_RecycleBinFolder is the documented Recycle Bin known folder.
    unsafe { SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None) }.map_err(
        |_| PlatformError::TrashUnavailable {
            path: path.to_path_buf(),
        },
    )
}

fn recycle_bin_items(path: &Path) -> Result<Vec<IShellItem>, PlatformError> {
    let bin = recycle_bin_item(path)?;
    // SAFETY: BHID_EnumItems enumerates the Recycle Bin folder.
    let enumerator: IEnumShellItems =
        unsafe { bin.BindToHandler(None, &BHID_EnumItems) }.map_err(|_| {
            PlatformError::TrashUnavailable {
                path: path.to_path_buf(),
            }
        })?;
    let mut items = Vec::new();
    loop {
        let mut fetched = 0u32;
        let mut slot = [None];
        // SAFETY: `slot` holds one optional item; `fetched` is a live out pointer.
        if unsafe { enumerator.Next(&mut slot, Some(&mut fetched)) }.is_err() || fetched == 0 {
            break;
        }
        if let Some(item) = slot[0].take() {
            items.push(item);
        } else {
            break;
        }
    }
    Ok(items)
}

fn shell_item(path: &Path) -> Result<IShellItem, PlatformError> {
    let wide = wide_path(path);
    // SAFETY: `wide` is a NUL-terminated path that lives for this call.
    unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }.map_err(|_| {
        PlatformError::TrashUnavailable {
            path: path.to_path_buf(),
        }
    })
}

fn filesystem_path(item: &IShellItem) -> Option<PathBuf> {
    display_path(item, SIGDN_FILESYSPATH)
        .ok()
        .or_else(|| display_path(item, SIGDN_DESKTOPABSOLUTEPARSING).ok())
        .filter(|path| !path.as_os_str().is_empty())
}

fn display_path(
    item: &IShellItem,
    kind: windows::Win32::UI::Shell::SIGDN,
) -> Result<PathBuf, PlatformError> {
    // SAFETY: GetDisplayName returns a CoTaskMem string that we free below.
    let name =
        unsafe { item.GetDisplayName(kind) }.map_err(|_| PlatformError::TrashUnavailable {
            path: PathBuf::from("recycle-bin"),
        })?;
    let path = pwstr_to_path(name);
    // SAFETY: `name` was allocated by GetDisplayName.
    unsafe { CoTaskMemFree(Some(name.0 as *const _)) };
    Ok(path)
}

fn shell_string(item: &IShellItem, key: &PROPERTYKEY) -> Result<OsString, PlatformError> {
    let item2: IShellItem2 = item.cast().map_err(|_| PlatformError::TrashUnavailable {
        path: PathBuf::from("recycle-bin"),
    })?;
    // SAFETY: `key` is a documented Recycle Bin or file-name property.
    let name = unsafe { item2.GetString(key) }.map_err(|_| PlatformError::TrashUnavailable {
        path: PathBuf::from("recycle-bin"),
    })?;
    let value = pwstr_to_os_string(name);
    // SAFETY: `name` was allocated by GetString.
    unsafe { CoTaskMemFree(Some(name.0 as *const _)) };
    Ok(value)
}

fn pwstr_to_path(name: windows::core::PWSTR) -> PathBuf {
    PathBuf::from(pwstr_to_os_string(name))
}

fn pwstr_to_os_string(name: windows::core::PWSTR) -> OsString {
    if name.is_null() {
        return OsString::new();
    }
    let mut len = 0;
    // SAFETY: `name` is a NUL-terminated UTF-16 string from the shell.
    unsafe {
        while *name.0.add(len) != 0 {
            len += 1;
        }
        OsString::from_wide(std::slice::from_raw_parts(name.0, len))
    }
}

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}
