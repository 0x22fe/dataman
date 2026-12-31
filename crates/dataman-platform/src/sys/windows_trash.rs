//! Windows Recycle Bin via `ITransferSource::RecycleItem`, which recycles or fails.

#![allow(unsafe_code)]

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::StructuredStorage::PropVariantToBSTR;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, BHID_Transfer, FOLDERID_RecycleBinFolder, IEnumShellItems, IShellItem,
    IShellItem2, ITransferSource, KF_FLAG_DEFAULT, PID_DISPLACED_FROM, PSGUID_DISPLACED,
    SHCreateItemFromParsingName, SHGetKnownFolderItem, SIGDN_FILESYSPATH, TSF_NORMAL,
};
use windows::core::{Interface, PCWSTR};

use crate::error::PlatformError;
use crate::identity::FileId;
use crate::meta::TrashReceipt;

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
    let trash_path = display_path(&recycled).ok();
    Ok(TrashReceipt {
        original: path.to_path_buf(),
        trash_path,
        file_id,
    })
}

/// Find a recycled item by original path.
pub fn find(
    original: &Path,
    file_id: Option<&FileId>,
) -> Result<Option<TrashReceipt>, PlatformError> {
    let _com = ComGuard::new(original)?;
    let wanted = original.to_string_lossy();
    for item in recycle_bin_items(original)? {
        let Ok(from) = displaced_from(&item) else {
            continue;
        };
        if from.to_string_lossy() != wanted {
            continue;
        }
        let trash_path = display_path(&item).ok();
        let found_id = trash_path
            .as_ref()
            .and_then(|path| crate::sys::windows::metadata(path).ok())
            .and_then(|meta| meta.file_id);
        if let (Some(expected), Some(found)) = (file_id, found_id.as_ref())
            && expected != found
        {
            continue;
        }
        return Ok(Some(TrashReceipt {
            original: original.to_path_buf(),
            trash_path,
            file_id: found_id.or_else(|| file_id.cloned()),
        }));
    }
    Ok(None)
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

fn display_path(item: &IShellItem) -> Result<PathBuf, PlatformError> {
    // SAFETY: GetDisplayName returns a CoTaskMem string that we free below.
    let name = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }.map_err(|_| {
        PlatformError::TrashUnavailable {
            path: PathBuf::from("recycle-bin"),
        }
    })?;
    let path = pwstr_to_path(name);
    // SAFETY: `name` was allocated by GetDisplayName.
    unsafe { CoTaskMemFree(Some(name.0 as *const _)) };
    Ok(path)
}

fn displaced_from(item: &IShellItem) -> Result<PathBuf, PlatformError> {
    let item2: IShellItem2 = item.cast().map_err(|_| PlatformError::TrashUnavailable {
        path: PathBuf::from("recycle-bin"),
    })?;
    // SAFETY: DISPLACED_FROM is the Recycle Bin original-location property.
    let variant = unsafe { item2.GetProperty(&DISPLACED_FROM) }.map_err(|_| {
        PlatformError::TrashUnavailable {
            path: PathBuf::from("recycle-bin"),
        }
    })?;
    // SAFETY: `variant` is a live PROPVARIANT from GetProperty.
    let bstr =
        unsafe { PropVariantToBSTR(&variant) }.map_err(|_| PlatformError::TrashUnavailable {
            path: PathBuf::from("recycle-bin"),
        })?;
    Ok(PathBuf::from(OsString::from_wide(&bstr)))
}

fn pwstr_to_path(name: windows::core::PWSTR) -> PathBuf {
    if name.is_null() {
        return PathBuf::new();
    }
    let mut len = 0;
    // SAFETY: `name` is a NUL-terminated UTF-16 string from the shell.
    unsafe {
        while *name.0.add(len) != 0 {
            len += 1;
        }
        PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(name.0, len)))
    }
}

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}
