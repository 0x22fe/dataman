//! OS trash: freedesktop on Linux, home or volume Trash on macOS, Recycle Bin on Windows.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::PlatformError;
use crate::fs::FileSystem;
use crate::identity::FileId;
use crate::meta::TrashReceipt;
use crate::real::RealFs;

/// Move `path` to the trash using `fs` for identity and rename.
pub fn trash_path(fs: &RealFs, path: &Path) -> Result<TrashReceipt, PlatformError> {
    if fs.trash_root().is_some() {
        return folder_trash(fs, path);
    }
    #[cfg(windows)]
    {
        let meta = fs.metadata(path)?;
        crate::sys::windows_trash::trash(path, meta.file_id)
    }
    #[cfg(unix)]
    {
        folder_trash(fs, path)
    }
}

/// Restore a receipt without overwriting.
pub fn restore(fs: &RealFs, receipt: &TrashReceipt) -> Result<(), PlatformError> {
    if fs.metadata(&receipt.original).is_ok() {
        return Err(PlatformError::AlreadyExists {
            path: receipt.original.clone(),
        });
    }
    let Some(trash_path) = receipt.trash_path.as_ref() else {
        return Err(PlatformError::TrashUnavailable {
            path: receipt.original.clone(),
        });
    };
    fs.rename_noreplace(trash_path, &receipt.original)?;
    let info = trash_info_path(fs, trash_path);
    let _ = std::fs::remove_file(info);
    #[cfg(windows)]
    if fs.trash_root().is_none()
        && let Some(info) = crate::sys::windows_trash::info_sibling(trash_path)
    {
        let _ = std::fs::remove_file(info);
    }
    Ok(())
}

/// Find a trashed file by original path.
pub fn find(
    fs: &RealFs,
    original: &Path,
    file_id: Option<&FileId>,
) -> Result<Option<TrashReceipt>, PlatformError> {
    if fs.trash_root().is_some() || cfg!(unix) {
        return find_in_folder(fs, original, file_id);
    }
    #[cfg(windows)]
    {
        find_windows(original, file_id)
    }
    #[cfg(not(windows))]
    {
        find_in_folder(fs, original, file_id)
    }
}

fn folder_trash(fs: &RealFs, path: &Path) -> Result<TrashReceipt, PlatformError> {
    let meta = fs.metadata(path)?;
    let trash_dir = trash_files_dir_for(fs, path)?;
    fs::create_dir_all(&trash_dir).map_err(|source| PlatformError::io(&trash_dir, source))?;
    let info_dir = info_dir_for(fs, &trash_dir);
    fs::create_dir_all(&info_dir).map_err(|source| PlatformError::io(&info_dir, source))?;
    let name = unique_trash_name(path);
    let dest = trash_dir.join(&name);
    fs.rename_noreplace(path, &dest)?;
    let info_path = info_dir.join(format!("{name}.trashinfo"));
    let body = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        path.to_string_lossy(),
        now_rfc3339()
    );
    fs::write(&info_path, body).map_err(|source| PlatformError::io(&info_path, source))?;
    Ok(TrashReceipt {
        original: path.to_path_buf(),
        trash_path: Some(dest),
        file_id: meta.file_id,
    })
}

fn find_in_folder(
    fs: &RealFs,
    original: &Path,
    file_id: Option<&FileId>,
) -> Result<Option<TrashReceipt>, PlatformError> {
    for trash_dir in trash_search_dirs(fs, original)? {
        if let Some(found) = find_in_one_folder(fs, original, file_id, &trash_dir)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

fn find_in_one_folder(
    fs: &RealFs,
    original: &Path,
    file_id: Option<&FileId>,
    trash_dir: &Path,
) -> Result<Option<TrashReceipt>, PlatformError> {
    let info_dir = info_dir_for(fs, trash_dir);
    let entries = match fs::read_dir(&info_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(PlatformError::io(&info_dir, source)),
    };
    let wanted = original.to_string_lossy();
    for entry in entries {
        let entry = entry.map_err(|source| PlatformError::io(&info_dir, source))?;
        let info_path = entry.path();
        let Ok(text) = fs::read_to_string(&info_path) else {
            continue;
        };
        let Some(recorded) = text.lines().find_map(|line| line.strip_prefix("Path=")) else {
            continue;
        };
        if recorded != wanted {
            continue;
        }
        let name = info_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .trim_end_matches(".trashinfo");
        let trash_path = trash_dir.join(name);
        if fs.metadata(&trash_path).is_err() {
            continue;
        }
        let found_id = fs.metadata(&trash_path).ok().and_then(|meta| meta.file_id);
        if let (Some(expected), Some(found)) = (file_id, found_id.as_ref())
            && expected != found
        {
            continue;
        }
        return Ok(Some(TrashReceipt {
            original: original.to_path_buf(),
            trash_path: Some(trash_path),
            file_id: found_id,
        }));
    }
    Ok(None)
}

fn trash_files_dir_for(fs: &RealFs, path: &Path) -> Result<PathBuf, PlatformError> {
    if let Some(root) = fs.trash_root() {
        return Ok(root.join("files"));
    }
    trash_files_dir(path)
}

fn trash_search_dirs(fs: &RealFs, path: &Path) -> Result<Vec<PathBuf>, PlatformError> {
    if let Some(root) = fs.trash_root() {
        return Ok(vec![root.join("files")]);
    }
    #[cfg(unix)]
    {
        let mut dirs = vec![home_trash_files(path)?];
        if let Ok(volume) = volume_trash_files(path)
            && !dirs.contains(&volume)
        {
            dirs.push(volume);
        }
        Ok(dirs)
    }
    #[cfg(windows)]
    {
        Ok(vec![trash_files_dir(path)?])
    }
}

fn info_dir_for(fs: &RealFs, trash_files: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if fs.trash_root().is_none() {
            return trash_files.join(".dataman-info");
        }
    }
    let _ = fs;
    trash_files.parent().unwrap_or(trash_files).join("info")
}

fn trash_info_path(fs: &RealFs, trash_path: &Path) -> PathBuf {
    let name = trash_path
        .file_name()
        .map(|name| format!("{}.trashinfo", name.to_string_lossy()))
        .unwrap_or_else(|| "file.trashinfo".to_string());
    trash_path
        .parent()
        .map(|parent| info_dir_for(fs, parent))
        .unwrap_or_else(|| PathBuf::from("info"))
        .join(name)
}

fn unique_trash_name(path: &Path) -> String {
    let base = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{base}.{stamp}")
}

fn now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

#[cfg(unix)]
fn trash_files_dir(path: &Path) -> Result<PathBuf, PlatformError> {
    let home_trash = home_trash_files(path)?;
    if same_device(path, &home_anchor(path)?)? {
        return Ok(home_trash);
    }
    volume_trash_files(path)
}

#[cfg(unix)]
fn home_trash_files(path: &Path) -> Result<PathBuf, PlatformError> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .ok_or_else(|| PlatformError::io(path, std::io::Error::other("HOME is not set")))?;
        Ok(PathBuf::from(home).join(".Trash"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Ok(home_data()?.join("Trash").join("files"))
    }
}

#[cfg(unix)]
fn home_anchor(path: &Path) -> Result<PathBuf, PlatformError> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .ok_or_else(|| PlatformError::io(path, std::io::Error::other("HOME is not set")))?;
        Ok(PathBuf::from(home))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        home_data()
    }
}

#[cfg(unix)]
fn same_device(path: &Path, other: &Path) -> Result<bool, PlatformError> {
    Ok(device_of(path)? == device_of(other)?)
}

#[cfg(unix)]
fn device_of(path: &Path) -> Result<u64, PlatformError> {
    let mut current = path.to_path_buf();
    loop {
        if let Ok(meta) = crate::sys::unix::metadata(&current)
            && let Some(id) = meta.file_id
            && id.as_bytes().len() >= 8
        {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&id.as_bytes()[..8]);
            return Ok(u64::from_le_bytes(bytes));
        }
        if !current.pop() {
            return Err(PlatformError::io(
                path,
                std::io::Error::other("cannot read the volume of this path"),
            ));
        }
    }
}

#[cfg(unix)]
fn volume_trash_files(path: &Path) -> Result<PathBuf, PlatformError> {
    let mount = mount_point(path)?;
    let uid = crate::sys::unix::uid();
    #[cfg(target_os = "macos")]
    {
        Ok(mount.join(".Trashes").join(uid.to_string()))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let shared = mount.join(".Trash");
        if shared_trash_ok(&shared) {
            return Ok(shared.join(uid.to_string()).join("files"));
        }
        Ok(mount.join(format!(".Trash-{uid}")).join("files"))
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn shared_trash_ok(path: &Path) -> bool {
    let Ok(meta) = crate::sys::unix::metadata(path) else {
        return false;
    };
    meta.kind == crate::meta::FileKind::Directory
        && meta.mode.is_some_and(|mode| mode & 0o1000 != 0)
}

#[cfg(unix)]
fn mount_point(path: &Path) -> Result<PathBuf, PlatformError> {
    let device = device_of(path)?;
    let mut current = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|source| PlatformError::io(path, source))?
            .join(path)
    };
    loop {
        let Some(parent) = current.parent() else {
            return Ok(current);
        };
        if parent.as_os_str().is_empty() {
            return Ok(current);
        }
        if device_of(parent)? != device {
            return Ok(current);
        }
        current = parent.to_path_buf();
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn home_data() -> Result<PathBuf, PlatformError> {
    let home = std::env::var_os("HOME")
        .ok_or_else(|| PlatformError::io("HOME", std::io::Error::other("HOME is not set")))?;
    Ok(PathBuf::from(home).join(".local").join("share"))
}

#[cfg(windows)]
fn trash_files_dir(path: &Path) -> Result<PathBuf, PlatformError> {
    Err(PlatformError::TrashUnavailable {
        path: path.to_path_buf(),
    })
}

#[cfg(windows)]
fn find_windows(
    original: &Path,
    file_id: Option<&FileId>,
) -> Result<Option<TrashReceipt>, PlatformError> {
    crate::sys::windows_trash::find(original, file_id)
}
