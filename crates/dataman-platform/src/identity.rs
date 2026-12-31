//! File identity: device plus inode, or a Windows volume serial and file index.

use std::fmt;

/// Stable identity of one file or folder on one volume.
///
/// Two names are the same file only when both the volume and the file id match.
/// Inode numbers alone are not unique across devices.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct FileId {
    bytes: Vec<u8>,
}

impl FileId {
    /// Identity from stored bytes.
    #[must_use]
    pub fn from_bytes(bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            bytes: bytes.into(),
        }
    }

    /// Unix identity: 8-byte device, then 8-byte inode, little-endian.
    #[must_use]
    pub fn from_unix(dev: u64, ino: u64) -> Self {
        let mut bytes = Vec::with_capacity(16);
        bytes.extend_from_slice(&dev.to_le_bytes());
        bytes.extend_from_slice(&ino.to_le_bytes());
        Self { bytes }
    }

    /// Windows identity: 8-byte volume serial, then 8-byte file index, little-endian.
    #[must_use]
    pub fn from_windows(volume_serial: u64, file_index: u64) -> Self {
        Self::from_unix(volume_serial, file_index)
    }

    /// Exact stored bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl fmt::Debug for FileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("FileId")
            .field(&hex_bytes(&self.bytes))
            .finish()
    }
}

fn hex_bytes(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::FileId;

    #[test]
    fn unix_identity_includes_the_device() {
        let a = FileId::from_unix(1, 42);
        let b = FileId::from_unix(2, 42);
        assert_ne!(a, b);
        assert_eq!(a, FileId::from_unix(1, 42));
    }
}
