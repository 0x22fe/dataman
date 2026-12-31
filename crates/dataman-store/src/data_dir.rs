//! OS data folder under `dataman`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use dataman_model::{Config, ConsolidateProfile, ProvidersFile, Scheme, SecretsFile, StoredPath};

use crate::error::StoreError;
use crate::json_file::{Loaded, load_json, save_json};

/// Failure while locating or creating the data folder.
#[derive(Debug, thiserror::Error)]
pub enum DataDirError {
    /// A required environment variable is missing.
    #[error("cannot find the dataman data folder: {0}")]
    MissingEnvironment(&'static str),
    /// The folder is on a network drive, where SQLite WAL does not work.
    #[error("{path}: the data folder cannot live on a network drive")]
    NetworkDrive {
        /// Rejected folder.
        path: PathBuf,
    },
    /// Creating or tightening the folder failed.
    #[error("{path}: {source}")]
    Io {
        /// Folder that failed.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
}

/// Opened dataman data folder.
#[derive(Debug, Clone)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    /// Path of the OS data folder, without creating it.
    ///
    /// # Errors
    ///
    /// Returns [`DataDirError::MissingEnvironment`] when home or app-data
    /// variables are missing.
    pub fn os_path() -> Result<PathBuf, DataDirError> {
        os_data_dir()
    }

    /// Create or open the OS data folder.
    ///
    /// # Errors
    ///
    /// Returns [`DataDirError`] when the location cannot be resolved, the folder
    /// is on a network drive, or the folder cannot be created privately.
    pub fn open() -> Result<Self, DataDirError> {
        Self::open_at(Self::os_path()?)
    }

    /// Create or open a data folder at `root`.
    ///
    /// Tests use this so they never write to the real user folder.
    ///
    /// # Errors
    ///
    /// Same as [`DataDir::open`].
    pub fn open_at(root: impl Into<PathBuf>) -> Result<Self, DataDirError> {
        let root = root.into();
        refuse_network_drive(&root)?;
        create_private_dir(&root)?;
        for child in [
            "schemes",
            "profiles",
            "logs",
            "tools/ffmpeg",
            "backups",
            "tmp",
        ] {
            create_private_dir(&root.join(child))?;
        }
        create_private_dir(&root.join("profiles").join("consolidate"))?;
        Ok(Self { root })
    }

    /// Folder root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `config.json` path.
    #[must_use]
    pub fn config_path(&self) -> PathBuf {
        self.root.join("config.json")
    }

    /// `providers.json` path.
    #[must_use]
    pub fn providers_path(&self) -> PathBuf {
        self.root.join("providers.json")
    }

    /// `secrets.json` path.
    #[must_use]
    pub fn secrets_path(&self) -> PathBuf {
        self.root.join("secrets.json")
    }

    /// `logs/` folder for compressed logs and crash reports.
    #[must_use]
    pub fn logs_path(&self) -> PathBuf {
        self.root.join("logs")
    }

    /// `catalog.db` path.
    #[must_use]
    pub fn catalog_path(&self) -> PathBuf {
        self.root.join("catalog.db")
    }

    /// `journal.db` path.
    #[must_use]
    pub fn journal_path(&self) -> PathBuf {
        self.root.join("journal.db")
    }

    /// `backups/` folder.
    #[must_use]
    pub fn backups_path(&self) -> PathBuf {
        self.root.join("backups")
    }

    /// Path of `schemes/<name>.json`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Invalid`] when `name` is not a safe file stem.
    pub fn scheme_path(&self, name: &str) -> Result<PathBuf, StoreError> {
        Ok(self.root.join("schemes").join(safe_json_name(name)?))
    }

    /// Path of `profiles/<command>/<name>.json`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Invalid`] when `command` or `name` is not a safe file stem.
    pub fn profile_path(&self, command: &str, name: &str) -> Result<PathBuf, StoreError> {
        Ok(self
            .root
            .join("profiles")
            .join(safe_stem(command)?)
            .join(safe_json_name(name)?))
    }

    /// Load `config.json`, or return defaults when the file does not exist.
    ///
    /// A damaged file is reported and left unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the file exists and cannot be loaded.
    pub fn load_config(&self) -> Result<Loaded<Config>, StoreError> {
        load_or_default(self.config_path(), Config::default())
    }

    /// Save `config.json`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the existing file is damaged or read-only, or
    /// when writing fails.
    pub fn save_config(&self, config: &Config) -> Result<(), StoreError> {
        save_json(self.config_path(), config)
    }

    /// Load `providers.json`, or return defaults when the file does not exist.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the file exists and cannot be loaded.
    pub fn load_providers(&self) -> Result<Loaded<ProvidersFile>, StoreError> {
        load_or_default(self.providers_path(), ProvidersFile::default())
    }

    /// Save `providers.json`.
    ///
    /// # Errors
    ///
    /// Same as [`DataDir::save_config`].
    pub fn save_providers(&self, providers: &ProvidersFile) -> Result<(), StoreError> {
        save_json(self.providers_path(), providers)
    }

    /// Load `secrets.json`. A missing file is an error; secrets are created later.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the file cannot be loaded.
    pub fn load_secrets(&self) -> Result<Loaded<SecretsFile>, StoreError> {
        load_json(self.secrets_path())
    }

    /// Save `secrets.json`.
    ///
    /// # Errors
    ///
    /// Same as [`DataDir::save_config`].
    pub fn save_secrets(&self, secrets: &SecretsFile) -> Result<(), StoreError> {
        save_json(self.secrets_path(), secrets)
    }

    /// Load a scheme file.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the name is unsafe or the file cannot be loaded.
    pub fn load_scheme(&self, name: &str) -> Result<Loaded<Scheme>, StoreError> {
        load_json(self.scheme_path(name)?)
    }

    /// Save a scheme file.
    ///
    /// # Errors
    ///
    /// Same as [`DataDir::save_config`].
    pub fn save_scheme(&self, name: &str, scheme: &Scheme) -> Result<(), StoreError> {
        save_json(self.scheme_path(name)?, scheme)
    }

    /// Load a consolidate profile.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the name is unsafe or the file cannot be loaded.
    pub fn load_consolidate_profile(
        &self,
        name: &str,
    ) -> Result<Loaded<ConsolidateProfile>, StoreError> {
        load_json(self.profile_path("consolidate", name)?)
    }

    /// Save a consolidate profile.
    ///
    /// # Errors
    ///
    /// Same as [`DataDir::save_config`].
    pub fn save_consolidate_profile(
        &self,
        name: &str,
        profile: &ConsolidateProfile,
    ) -> Result<(), StoreError> {
        save_json(self.profile_path("consolidate", name)?, profile)
    }

    /// Exact stored path of the data folder.
    ///
    /// # Errors
    ///
    /// Returns a path error when the folder path cannot be stored exactly.
    pub fn stored_root(&self) -> Result<StoredPath, dataman_model::PathError> {
        StoredPath::from_path(&self.root)
    }
}

fn load_or_default<T>(path: PathBuf, default: T) -> Result<Loaded<T>, StoreError>
where
    T: serde::de::DeserializeOwned + crate::json_file::Versioned,
{
    if path.exists() {
        load_json(path)
    } else {
        Ok(Loaded::Current(default))
    }
}

fn os_data_dir() -> Result<PathBuf, DataDirError> {
    #[cfg(target_os = "macos")]
    {
        let home = env::var_os("HOME").ok_or(DataDirError::MissingEnvironment("HOME"))?;
        Ok(PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("dataman"))
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(xdg) = env::var_os("XDG_DATA_HOME") {
            let xdg = PathBuf::from(xdg);
            if xdg.is_absolute() {
                return Ok(xdg.join("dataman"));
            }
        }
        let home = env::var_os("HOME").ok_or(DataDirError::MissingEnvironment("HOME"))?;
        Ok(PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("dataman"))
    }
    #[cfg(windows)]
    {
        let local =
            env::var_os("LOCALAPPDATA").ok_or(DataDirError::MissingEnvironment("LOCALAPPDATA"))?;
        Ok(PathBuf::from(local).join("dataman"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        Err(DataDirError::MissingEnvironment("unsupported OS"))
    }
}

fn create_private_dir(path: &Path) -> Result<(), DataDirError> {
    fs::create_dir_all(path).map_err(|source| DataDirError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|source| {
            DataDirError::Io {
                path: path.to_path_buf(),
                source,
            }
        })?;
    }
    Ok(())
}

fn refuse_network_drive(path: &Path) -> Result<(), DataDirError> {
    if is_network_drive(path) {
        Err(DataDirError::NetworkDrive {
            path: path.to_path_buf(),
        })
    } else {
        Ok(())
    }
}

fn is_network_drive(path: &Path) -> bool {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if text.starts_with(r"\\") || text.starts_with("//") {
            return true;
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(fs_type) = linux_fs_type(path) {
            return is_network_fs(&fs_type);
        }
    }
    let _ = path;
    false
}

#[cfg(target_os = "linux")]
fn is_network_fs(fs_type: &str) -> bool {
    matches!(
        fs_type,
        "nfs"
            | "nfs4"
            | "cifs"
            | "smb3"
            | "smbfs"
            | "ncpfs"
            | "afs"
            | "coda"
            | "9p"
            | "fuse.sshfs"
            | "fuse.rclone"
    )
}

#[cfg(target_os = "linux")]
fn linux_fs_type(path: &Path) -> Option<String> {
    let mountinfo = fs::read_to_string("/proc/self/mountinfo").ok()?;
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir().ok()?.join(path)
    };
    let mut best: Option<(usize, String)> = None;
    for line in mountinfo.lines() {
        let Some((mount_point, fs_type)) = parse_mountinfo_line(line) else {
            continue;
        };
        if absolute.starts_with(&mount_point) {
            let len = mount_point.as_os_str().len();
            if best.as_ref().is_none_or(|(best_len, _)| len >= *best_len) {
                best = Some((len, fs_type));
            }
        }
    }
    best.map(|(_, fs_type)| fs_type)
}

/// Parse one `/proc/self/mountinfo` line into mount point and filesystem type.
#[cfg(target_os = "linux")]
fn parse_mountinfo_line(line: &str) -> Option<(PathBuf, String)> {
    let (before, after) = line.split_once(" - ")?;
    let mount_point = before.split_whitespace().nth(4)?;
    let fs_type = after.split_whitespace().next()?;
    Some((
        PathBuf::from(unescape_mount(mount_point)),
        fs_type.to_string(),
    ))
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

fn safe_json_name(name: &str) -> Result<String, StoreError> {
    let stem = safe_stem(name)?;
    Ok(format!("{stem}.json"))
}

fn safe_stem(name: &str) -> Result<String, StoreError> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name == "."
        || name == ".."
    {
        Err(StoreError::Invalid {
            path: PathBuf::from(name),
            location: "name".to_string(),
            message: "must be a single file name".to_string(),
        })
    } else {
        Ok(name.to_string())
    }
}
