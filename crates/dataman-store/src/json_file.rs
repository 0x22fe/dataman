//! Load and save versioned JSON files.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use dataman_model::SCHEMA_VERSION;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::StoreError;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Result of loading a versioned JSON file.
#[derive(Debug, Clone, PartialEq)]
pub enum Loaded<T> {
    /// File matches the current schema and may be saved.
    Current(T),
    /// File was written by a newer dataman. Callers may read `raw` and must not save.
    Newer {
        /// Version found in the file.
        schema_version: u32,
        /// Parsed JSON, kept so a newer file can still be inspected.
        raw: serde_json::Value,
    },
}

/// Trait for JSON documents that carry `schema_version`.
pub trait Versioned {
    /// Version stored in the document.
    fn schema_version(&self) -> u32;

    /// Extra checks after deserialization.
    ///
    /// # Errors
    ///
    /// Returns a field path and message when a value is out of range.
    fn validate_document(&self) -> Result<(), (String, String)> {
        Ok(())
    }
}

impl Versioned for dataman_model::Config {
    fn schema_version(&self) -> u32 {
        self.schema_version
    }

    fn validate_document(&self) -> Result<(), (String, String)> {
        self.validate()
    }
}

impl Versioned for dataman_model::ProvidersFile {
    fn schema_version(&self) -> u32 {
        self.schema_version
    }

    fn validate_document(&self) -> Result<(), (String, String)> {
        self.validate()
    }
}

impl Versioned for dataman_model::SecretsFile {
    fn schema_version(&self) -> u32 {
        self.schema_version
    }

    fn validate_document(&self) -> Result<(), (String, String)> {
        self.validate()
    }
}

impl Versioned for dataman_model::Scheme {
    fn schema_version(&self) -> u32 {
        self.schema_version
    }

    fn validate_document(&self) -> Result<(), (String, String)> {
        self.validate()
    }
}

impl Versioned for dataman_model::ConsolidateProfile {
    fn schema_version(&self) -> u32 {
        self.schema_version
    }

    fn validate_document(&self) -> Result<(), (String, String)> {
        self.validate()
    }
}

/// Load a versioned JSON file.
///
/// A missing file is an I/O error. A damaged file is reported with its location
/// and is never rewritten.
///
/// # Errors
///
/// Returns [`StoreError`] for I/O, syntax, invalid fields, or a newer schema.
pub fn load_json<T>(path: impl AsRef<Path>) -> Result<Loaded<T>, StoreError>
where
    T: DeserializeOwned + Versioned,
{
    let path = path.as_ref();
    let text = read_to_string(path)?;
    parse_json(path, &text)
}

/// Save a versioned JSON file.
///
/// Writes a temp file, flushes it, then replaces the old file. The previous
/// version stays as `.bak`. If the existing file is damaged or from a newer
/// dataman, it is left unchanged.
///
/// # Errors
///
/// Returns [`StoreError`] when the existing file must not be replaced, or when
/// writing fails.
pub fn save_json<T>(path: impl AsRef<Path>, value: &T) -> Result<(), StoreError>
where
    T: Serialize + DeserializeOwned + Versioned,
{
    let path = path.as_ref();
    if path.exists() {
        match load_json::<T>(path) {
            Ok(Loaded::Current(_)) => {}
            Ok(Loaded::Newer { .. }) => {
                return Err(StoreError::RefusingToReplace {
                    path: path.to_path_buf(),
                });
            }
            Err(_) => {
                return Err(StoreError::RefusingToReplace {
                    path: path.to_path_buf(),
                });
            }
        }
    }

    value
        .validate_document()
        .map_err(|(location, message)| StoreError::Invalid {
            path: path.to_path_buf(),
            location,
            message,
        })?;

    if value.schema_version() != SCHEMA_VERSION {
        return Err(StoreError::Invalid {
            path: path.to_path_buf(),
            location: "schema_version".to_string(),
            message: format!(
                "this build writes schema_version {SCHEMA_VERSION}, not {}",
                value.schema_version()
            ),
        });
    }

    let mut body = serde_json::to_vec_pretty(value).map_err(|error| StoreError::Invalid {
        path: path.to_path_buf(),
        location: String::new(),
        message: error.to_string(),
    })?;
    body.push(b'\n');

    if path.exists() {
        let backup = backup_path(path);
        fs::copy(path, &backup).map_err(|source| StoreError::Io {
            path: backup,
            source,
        })?;
    }

    atomic_write(path, &body)
}

fn parse_json<T>(path: &Path, text: &str) -> Result<Loaded<T>, StoreError>
where
    T: DeserializeOwned + Versioned,
{
    let raw: serde_json::Value =
        serde_json::from_str(text).map_err(|error| StoreError::Syntax {
            path: path.to_path_buf(),
            line: error.line(),
            column: error.column(),
            message: error.to_string(),
        })?;

    let version = raw
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| StoreError::Invalid {
            path: path.to_path_buf(),
            location: "schema_version".to_string(),
            message: "missing or not an integer".to_string(),
        })?;
    let version = u32::try_from(version).map_err(|_| StoreError::Invalid {
        path: path.to_path_buf(),
        location: "schema_version".to_string(),
        message: "out of range".to_string(),
    })?;

    if version > SCHEMA_VERSION {
        return Ok(Loaded::Newer {
            schema_version: version,
            raw,
        });
    }

    let deserializer = &mut serde_json::Deserializer::from_str(text);
    let value: T = serde_path_to_error::deserialize(deserializer).map_err(|error| {
        let location = error.path().to_string();
        let inner = error.into_inner();
        if inner.is_syntax() || inner.is_eof() {
            StoreError::Syntax {
                path: path.to_path_buf(),
                line: inner.line(),
                column: inner.column(),
                message: inner.to_string(),
            }
        } else {
            StoreError::Invalid {
                path: path.to_path_buf(),
                location,
                message: inner.to_string(),
            }
        }
    })?;

    value
        .validate_document()
        .map_err(|(location, message)| StoreError::Invalid {
            path: path.to_path_buf(),
            location,
            message,
        })?;

    if value.schema_version() < SCHEMA_VERSION {
        return Err(StoreError::Invalid {
            path: path.to_path_buf(),
            location: "schema_version".to_string(),
            message: format!(
                "schema_version {} is older than {SCHEMA_VERSION} and this build has no migration",
                value.schema_version()
            ),
        });
    }

    Ok(Loaded::Current(value))
}

fn read_to_string(path: &Path) -> Result<String, StoreError> {
    let mut file = File::open(path).map_err(|source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut text = String::new();
    file.read_to_string(&mut text)
        .map_err(|source| StoreError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    Ok(text)
}

fn backup_path(path: &Path) -> PathBuf {
    let mut backup = path.as_os_str().to_os_string();
    backup.push(".bak");
    PathBuf::from(backup)
}

fn atomic_write(path: &Path, body: &[u8]) -> Result<(), StoreError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|source| StoreError::Io {
        path: parent.to_path_buf(),
        source,
    })?;

    let temp = temp_path(path);
    let write_result = (|| {
        let mut file = File::create(&temp).map_err(|source| StoreError::Io {
            path: temp.clone(),
            source,
        })?;
        file.write_all(body).map_err(|source| StoreError::Io {
            path: temp.clone(),
            source,
        })?;
        file.sync_all().map_err(|source| StoreError::Io {
            path: temp.clone(),
            source,
        })?;
        set_private_file(&temp)?;
        fs::rename(&temp, path).map_err(|source| StoreError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        sync_dir(parent)?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    write_result
}

fn temp_path(path: &Path) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut name = path
        .file_name()
        .map(std::ffi::OsString::from)
        .unwrap_or_else(|| std::ffi::OsString::from("dataman"));
    name.push(format!(".tmp-{}-{n}", std::process::id()));
    path.with_file_name(name)
}

fn set_private_file(path: &Path) -> Result<(), StoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let permissions = fs::Permissions::from_mode(0o600);
        fs::set_permissions(path, permissions).map_err(|source| StoreError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn sync_dir(path: &Path) -> Result<(), StoreError> {
    #[cfg(unix)]
    {
        let dir = File::open(path).map_err(|source| StoreError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        dir.sync_all().map_err(|source| StoreError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}
