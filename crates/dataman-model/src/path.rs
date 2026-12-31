//! Exact path storage and JSON encoding.

use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::wtf8::{self, Wtf8Error};

/// A path stored as exact bytes.
///
/// On Unix the bytes are the OS bytes. On Windows they are WTF-8, which can
/// represent unpaired UTF-16 surrogates. Convert to text only for display.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StoredPath {
    bytes: Vec<u8>,
}

/// Why a path could not be stored or restored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathError {
    /// The path contains a NUL byte, which no OS path may contain.
    InteriorNul,
    /// Windows bytes were not well-formed WTF-8.
    InvalidWtf8(Wtf8Error),
    /// A JSON `{ "bytes": ... }` value was not valid base64.
    InvalidBase64,
    /// A JSON path object had keys other than `bytes`.
    InvalidJson,
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InteriorNul => write!(f, "path contains a NUL byte"),
            Self::InvalidWtf8(error) => write!(f, "{error}"),
            Self::InvalidBase64 => write!(f, "path bytes are not valid base64"),
            Self::InvalidJson => write!(f, "path must be a string or {{\"bytes\": \"<base64>\"}}"),
        }
    }
}

impl std::error::Error for PathError {}

impl StoredPath {
    /// Store the exact bytes of `path`.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::InteriorNul`] when the path contains a NUL byte, or
    /// [`PathError::InvalidWtf8`] when Windows bytes are not well-formed WTF-8.
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self, PathError> {
        Self::from_os_str(path.as_ref().as_os_str())
    }

    /// Store the exact bytes of an OS string.
    ///
    /// # Errors
    ///
    /// Same as [`StoredPath::from_path`].
    pub fn from_os_str(value: &OsStr) -> Result<Self, PathError> {
        Self::from_stored_bytes(os_str_to_stored_bytes(value)?)
    }

    /// Store already-encoded path bytes.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::InteriorNul`] when the bytes contain NUL, or
    /// [`PathError::InvalidWtf8`] on Windows when the bytes are not WTF-8.
    pub fn from_stored_bytes(bytes: impl Into<Vec<u8>>) -> Result<Self, PathError> {
        let bytes = bytes.into();
        if bytes.contains(&0) {
            return Err(PathError::InteriorNul);
        }
        #[cfg(windows)]
        if !wtf8::is_valid(&bytes) {
            return Err(PathError::InvalidWtf8(Wtf8Error { offset: 0 }));
        }
        Ok(Self { bytes })
    }

    /// Exact stored bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Rebuild an OS path from the stored bytes.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::InvalidWtf8`] when Windows bytes cannot be decoded.
    pub fn to_path_buf(&self) -> Result<PathBuf, PathError> {
        Ok(PathBuf::from(self.to_os_string()?))
    }

    /// Rebuild an OS string from the stored bytes.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::InvalidWtf8`] when Windows bytes cannot be decoded.
    pub fn to_os_string(&self) -> Result<OsString, PathError> {
        stored_bytes_to_os_string(&self.bytes)
    }

    /// Convert to text for display, escaping control characters.
    ///
    /// Invalid sequences become the replacement character. This is never used
    /// as a stored identity.
    #[must_use]
    pub fn to_display_string(&self) -> String {
        let text = stored_bytes_to_display(&self.bytes);
        escape_controls(&text)
    }

    /// True when the stored bytes are valid UTF-8 and can be a JSON string.
    #[must_use]
    pub fn is_unicode(&self) -> bool {
        wtf8::is_utf8(&self.bytes)
    }
}

impl fmt::Debug for StoredPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("StoredPath")
            .field(&self.to_display_string())
            .finish()
    }
}

impl fmt::Display for StoredPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_display_string())
    }
}

impl TryFrom<&Path> for StoredPath {
    type Error = PathError;

    fn try_from(path: &Path) -> Result<Self, Self::Error> {
        Self::from_path(path)
    }
}

impl TryFrom<PathBuf> for StoredPath {
    type Error = PathError;

    fn try_from(path: PathBuf) -> Result<Self, Self::Error> {
        Self::from_path(path)
    }
}

impl Serialize for StoredPath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Ok(text) = std::str::from_utf8(&self.bytes) {
            serializer.serialize_str(text)
        } else {
            let mut map = serializer.serialize_map(Some(1))?;
            map.serialize_entry("bytes", &STANDARD.encode(&self.bytes))?;
            map.end()
        }
    }
}

impl<'de> Deserialize<'de> for StoredPath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StoredPathVisitor)
    }
}

struct StoredPathVisitor;

impl<'de> Visitor<'de> for StoredPathVisitor {
    type Value = StoredPath;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a Unicode path string or {\"bytes\": \"<base64>\"}")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        StoredPath::from_stored_bytes(value.as_bytes()).map_err(E::custom)
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
        self.visit_str(&value)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut bytes_b64: Option<String> = None;
        while let Some(key) = map.next_key::<String>()? {
            if key != "bytes" {
                return Err(de::Error::custom(PathError::InvalidJson));
            }
            if bytes_b64.is_some() {
                return Err(de::Error::custom("duplicate bytes field"));
            }
            bytes_b64 = Some(map.next_value()?);
        }
        let encoded = bytes_b64.ok_or_else(|| de::Error::custom(PathError::InvalidJson))?;
        let bytes = STANDARD
            .decode(encoded.as_bytes())
            .map_err(|_| de::Error::custom(PathError::InvalidBase64))?;
        StoredPath::from_stored_bytes(bytes).map_err(de::Error::custom)
    }
}

impl JsonSchema for StoredPath {
    fn schema_name() -> Cow<'static, str> {
        "StoredPath".into()
    }

    fn schema_id() -> Cow<'static, str> {
        concat!(module_path!(), "::StoredPath").into()
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A Unicode path string, or exact bytes as {\"bytes\": \"<base64>\"} when the name is not valid Unicode.",
            "oneOf": [
                { "type": "string" },
                {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["bytes"],
                    "properties": {
                        "bytes": { "type": "string", "contentEncoding": "base64" }
                    }
                }
            ]
        })
    }
}

fn os_str_to_stored_bytes(value: &OsStr) -> Result<Vec<u8>, PathError> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(value.as_bytes().to_vec())
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = value.encode_wide().collect();
        Ok(wtf8::encode_wide(&wide))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let text = value.to_str().ok_or(PathError::InvalidJson)?;
        Ok(text.as_bytes().to_vec())
    }
}

fn stored_bytes_to_os_string(bytes: &[u8]) -> Result<OsString, PathError> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Ok(OsString::from_vec(bytes.to_vec()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let wide = wtf8::decode_wide(bytes).map_err(PathError::InvalidWtf8)?;
        Ok(OsString::from_wide(&wide))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let text = std::str::from_utf8(bytes).map_err(|_| PathError::InvalidJson)?;
        Ok(OsString::from(text))
    }
}

fn stored_bytes_to_display(bytes: &[u8]) -> String {
    #[cfg(windows)]
    {
        match wtf8::decode_wide(bytes) {
            Ok(wide) => String::from_utf16_lossy(&wide),
            Err(_) => String::from_utf8_lossy(bytes).into_owned(),
        }
    }
    #[cfg(not(windows))]
    {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn escape_controls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() {
            out.push_str(&format!("\\u{{{:04X}}}", ch as u32));
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::StoredPath;
    use serde_json::json;
    use std::ffi::OsString;
    use std::path::PathBuf;

    fn odd_os_string() -> OsString {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            OsString::from_vec(b"odd-\xFF-name-\x80".to_vec())
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            OsString::from_wide(&[
                u16::from(b'o'),
                u16::from(b'd'),
                u16::from(b'd'),
                0xD800,
                u16::from(b'x'),
            ])
        }
        #[cfg(not(any(unix, windows)))]
        {
            OsString::from("odd-name")
        }
    }

    #[test]
    fn unicode_path_round_trips_through_os_and_json() {
        let original = PathBuf::from("Photos/2024/été.jpeg");
        let stored = StoredPath::from_path(&original).unwrap();
        assert_eq!(stored.to_path_buf().unwrap(), original);
        let json = serde_json::to_value(&stored).unwrap();
        assert_eq!(json, json!("Photos/2024/été.jpeg"));
        let back: StoredPath = serde_json::from_value(json).unwrap();
        assert_eq!(back, stored);
    }

    #[test]
    fn odd_name_round_trips_exactly() {
        let original = PathBuf::from(odd_os_string());
        let stored = StoredPath::from_path(&original).unwrap();
        assert_eq!(stored.to_path_buf().unwrap(), original);
        assert!(!stored.is_unicode());
        let json = serde_json::to_value(&stored).unwrap();
        assert!(json.get("bytes").is_some(), "odd names use the bytes form");
        let back: StoredPath = serde_json::from_value(json).unwrap();
        assert_eq!(back.as_bytes(), stored.as_bytes());
        assert_eq!(back.to_path_buf().unwrap(), original);
    }

    #[test]
    fn stored_bytes_round_trip() {
        let stored = StoredPath::from_path(PathBuf::from(odd_os_string())).unwrap();
        let again = StoredPath::from_stored_bytes(stored.as_bytes().to_vec()).unwrap();
        assert_eq!(again, stored);
        assert_eq!(again.to_path_buf().unwrap(), stored.to_path_buf().unwrap());
    }

    #[test]
    fn display_escapes_control_characters() {
        let stored = StoredPath::from_stored_bytes(b"a\nb".to_vec()).unwrap();
        assert_eq!(stored.to_display_string(), "a\\u{000A}b");
    }

    #[test]
    fn rejects_nul() {
        assert!(StoredPath::from_stored_bytes(b"a\0b".to_vec()).is_err());
    }
}
