//! Short integer keys derived from hashes and paths.

use sha2::{Digest, Sha256};

/// First eight bytes of `bytes`, interpreted as a big-endian signed integer.
///
/// SQLite stores this in an `INTEGER` column. The catalog uses it as
/// `content.sha256_key`. The journal uses the same shape for path and file keys.
#[must_use]
pub fn first_eight_key(bytes: &[u8]) -> i64 {
    let mut prefix = [0_u8; 8];
    let take = bytes.len().min(8);
    prefix[..take].copy_from_slice(&bytes[..take]);
    i64::from_be_bytes(prefix)
}

/// SHA-256 of `bytes`, as 32 raw bytes.
#[must_use]
pub fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Short key for a path, used by `file_change.old_path_key` and `new_path_key`.
#[must_use]
pub fn path_key(path: &[u8]) -> i64 {
    first_eight_key(&sha256_bytes(path))
}

/// Short key for a file identity: volume stable key plus file id bytes.
#[must_use]
pub fn file_key(volume_stable_key: &str, file_id: &[u8]) -> i64 {
    let mut input = Vec::with_capacity(volume_stable_key.len() + 1 + file_id.len());
    input.extend_from_slice(volume_stable_key.as_bytes());
    input.push(0);
    input.extend_from_slice(file_id);
    first_eight_key(&sha256_bytes(&input))
}

/// Content key from a 32-byte SHA-256 digest.
#[must_use]
pub fn sha256_key(sha256: &[u8; 32]) -> i64 {
    first_eight_key(sha256)
}

#[cfg(test)]
mod tests {
    use super::{first_eight_key, path_key, sha256_key};

    #[test]
    fn sha256_key_uses_the_first_eight_bytes() {
        let mut digest = [0_u8; 32];
        digest[0] = 0x01;
        digest[7] = 0x02;
        assert_eq!(sha256_key(&digest), first_eight_key(&digest));
        assert_eq!(sha256_key(&digest), 0x0100_0000_0000_0002);
    }

    #[test]
    fn path_keys_differ_for_different_bytes() {
        assert_ne!(path_key(b"/a"), path_key(b"/b"));
        assert_eq!(path_key(b"/a"), path_key(b"/a"));
    }
}
