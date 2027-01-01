//! Byte-exact patches: a readable header plus a compressed difference.
//!
//! A patch restores the original bytes from the keeper. The header names the
//! original, its hash, times and mode, and the keeper hash and relative path,
//! so a restore can run without the database.

use std::collections::HashMap;
use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use sha2::{Digest, Sha256};

/// Files larger than this skip a dense match index and step through the keeper.
pub const LARGE_PATCH_BYTES: usize = 16 * 1024 * 1024;
/// Hard cap so one patch cannot exhaust memory.
pub const MAX_PATCH_FILE_BYTES: usize = 256 * 1024 * 1024;

const MAGIC: &[u8] = b"DATAMAN-PATCH 1\n";
const PAYLOAD: &[u8] = b"\nDMPAYLOAD\n";
const DELTA_MAGIC: &[u8] = b"DMD1";

/// Readable metadata stored in a `.patch` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchHeader {
    /// Original file name.
    pub original_name: String,
    /// Original path relative to the patch file, or a display path.
    pub original_relpath: String,
    /// Original size in bytes.
    pub original_size: u64,
    /// SHA-256 of the original bytes, lowercase hex.
    pub original_sha256: String,
    /// Original modified time in nanoseconds, if known.
    pub original_mtime_ns: Option<i128>,
    /// Original Unix mode bits, if known.
    pub original_mode: Option<u32>,
    /// SHA-256 of the keeper bytes, lowercase hex.
    pub keeper_sha256: String,
    /// Keeper path relative to the patch file, or a display path.
    pub keeper_relpath: String,
    /// True when a clone of the keeper sits beside the patch.
    pub clone: bool,
}

/// A built patch and the space it would save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltPatch {
    /// Complete `.patch` file bytes.
    pub bytes: Vec<u8>,
    /// Parsed header.
    pub header: PatchHeader,
    /// Bytes saved versus keeping the original file.
    pub saving_bytes: u64,
    /// Saving as a ratio of the original size, from 0 to 1.
    pub saving_ratio_milli: u32,
}

/// Why a patch could not be built or restored.
#[derive(Debug, thiserror::Error)]
pub enum PatchError {
    /// The pair is too different to be worth patching.
    #[error("the files do not overlap enough to patch")]
    Hopeless,
    /// A file is larger than the patch memory cap.
    #[error("file is too large to patch")]
    TooLarge,
    /// The patch file is damaged or truncated.
    #[error("damaged patch: {0}")]
    Damaged(String),
    /// Restored bytes did not match the recorded hash.
    #[error("restored bytes do not match the original hash")]
    HashMismatch,
    /// Compression failed.
    #[error("patch compression failed: {0}")]
    Compress(String),
}

/// SHA-256 of `bytes` as lowercase hex.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(char::from(b"0123456789abcdef"[(byte >> 4) as usize]));
        out.push(char::from(b"0123456789abcdef"[(byte & 0x0f) as usize]));
    }
    out
}

/// True when a quick sample says the pair is too different to patch.
#[must_use]
pub fn hopeless_pair(keeper: &[u8], original: &[u8]) -> bool {
    if original.is_empty() {
        return true;
    }
    let min = keeper.len().min(original.len()) as u64;
    let max = keeper.len().max(original.len()) as u64;
    if max > 0 && min.saturating_mul(10) < max {
        return true;
    }
    let sample = keeper.len().min(original.len()).min(65_536);
    if sample == 0 {
        return keeper != original;
    }
    let mut same = 0_usize;
    for index in 0..sample {
        if keeper[index] == original[index] {
            same += 1;
        }
    }
    same.saturating_mul(20) < sample
}

/// True when `saving_bytes` and the original size meet the plan thresholds.
#[must_use]
pub fn saves_enough(original_size: u64, patch_size: u64, min_ratio: f64, min_bytes: u64) -> bool {
    if patch_size >= original_size {
        return false;
    }
    let saving = original_size - patch_size;
    if saving < min_bytes {
        return false;
    }
    let ratio = saving as f64 / original_size as f64;
    ratio + f64::EPSILON >= min_ratio
}

/// Build a patch that restores `original` from `keeper`.
///
/// # Errors
///
/// Returns [`PatchError`] when the pair is hopeless, too large, or the
/// test restore does not match.
pub fn build_patch(
    keeper: &[u8],
    original: &[u8],
    mut header: PatchHeader,
) -> Result<BuiltPatch, PatchError> {
    if keeper.len() > MAX_PATCH_FILE_BYTES || original.len() > MAX_PATCH_FILE_BYTES {
        return Err(PatchError::TooLarge);
    }
    if hopeless_pair(keeper, original) {
        return Err(PatchError::Hopeless);
    }
    header.original_size = original.len() as u64;
    header.original_sha256 = sha256_hex(original);
    header.keeper_sha256 = sha256_hex(keeper);
    let delta = encode_delta(keeper, original);
    let compressed = compress(&delta)?;
    let bytes = encode_file(&header, &compressed);
    let restored = restore_bytes(keeper, &bytes)?;
    if restored != original {
        return Err(PatchError::HashMismatch);
    }
    let patch_size = bytes.len() as u64;
    let original_size = original.len() as u64;
    let saving_bytes = original_size.saturating_sub(patch_size);
    let saving_ratio_milli = saving_bytes
        .saturating_mul(1000)
        .checked_div(original_size)
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0);
    Ok(BuiltPatch {
        bytes,
        header,
        saving_bytes,
        saving_ratio_milli,
    })
}

/// Parse the readable header of a patch file.
///
/// # Errors
///
/// Returns [`PatchError::Damaged`] when the header is missing or invalid.
pub fn parse_header(bytes: &[u8]) -> Result<PatchHeader, PatchError> {
    let (header, _) = split_file(bytes)?;
    Ok(header)
}

/// Restore the original bytes from `keeper` and a patch file.
///
/// # Errors
///
/// Returns [`PatchError`] when the patch is damaged or the hash does not match.
pub fn restore_bytes(keeper: &[u8], patch: &[u8]) -> Result<Vec<u8>, PatchError> {
    let (header, payload) = split_file(patch)?;
    if sha256_hex(keeper) != header.keeper_sha256 {
        return Err(PatchError::Damaged(
            "keeper hash does not match the patch".to_string(),
        ));
    }
    let delta = decompress(payload)?;
    let restored = decode_delta(keeper, &delta)?;
    if restored.len() as u64 != header.original_size
        || sha256_hex(&restored) != header.original_sha256
    {
        return Err(PatchError::HashMismatch);
    }
    Ok(restored)
}

fn encode_file(header: &PatchHeader, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    push_field(&mut out, "original-name", &header.original_name);
    push_field(&mut out, "original-relpath", &header.original_relpath);
    push_field(&mut out, "original-size", &header.original_size.to_string());
    push_field(&mut out, "original-sha256", &header.original_sha256);
    if let Some(mtime) = header.original_mtime_ns {
        push_field(&mut out, "original-mtime-ns", &mtime.to_string());
    }
    if let Some(mode) = header.original_mode {
        push_field(&mut out, "original-mode", &mode.to_string());
    }
    push_field(&mut out, "keeper-sha256", &header.keeper_sha256);
    push_field(&mut out, "keeper-relpath", &header.keeper_relpath);
    push_field(&mut out, "clone", if header.clone { "1" } else { "0" });
    out.extend_from_slice(PAYLOAD);
    out.extend_from_slice(payload);
    out
}

fn push_field(out: &mut Vec<u8>, key: &str, value: &str) {
    out.extend_from_slice(key.as_bytes());
    out.extend_from_slice(b": ");
    out.extend_from_slice(value.as_bytes());
    out.push(b'\n');
}

fn split_file(bytes: &[u8]) -> Result<(PatchHeader, &[u8]), PatchError> {
    if !bytes.starts_with(MAGIC) {
        return Err(PatchError::Damaged(
            "missing DATAMAN-PATCH header".to_string(),
        ));
    }
    let Some(split) = find_payload(bytes) else {
        return Err(PatchError::Damaged("missing payload marker".to_string()));
    };
    let header_text = std::str::from_utf8(&bytes[MAGIC.len()..split])
        .map_err(|_| PatchError::Damaged("header is not UTF-8".to_string()))?;
    let mut fields = HashMap::new();
    for line in header_text.lines() {
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once(": ") else {
            return Err(PatchError::Damaged(format!("bad header line {line}")));
        };
        fields.insert(key.to_string(), value.to_string());
    }
    let header = PatchHeader {
        original_name: required(&fields, "original-name")?,
        original_relpath: fields
            .get("original-relpath")
            .cloned()
            .unwrap_or_else(|| fields.get("original-name").cloned().unwrap_or_default()),
        original_size: required(&fields, "original-size")?
            .parse()
            .map_err(|_| PatchError::Damaged("original-size".to_string()))?,
        original_sha256: required(&fields, "original-sha256")?,
        original_mtime_ns: fields
            .get("original-mtime-ns")
            .map(|value| value.parse())
            .transpose()
            .map_err(|_| PatchError::Damaged("original-mtime-ns".to_string()))?,
        original_mode: fields
            .get("original-mode")
            .map(|value| value.parse())
            .transpose()
            .map_err(|_| PatchError::Damaged("original-mode".to_string()))?,
        keeper_sha256: required(&fields, "keeper-sha256")?,
        keeper_relpath: required(&fields, "keeper-relpath")?,
        clone: fields.get("clone").map(String::as_str) == Some("1"),
    };
    Ok((header, &bytes[split + PAYLOAD.len()..]))
}

fn required(fields: &HashMap<String, String>, key: &str) -> Result<String, PatchError> {
    fields
        .get(key)
        .cloned()
        .ok_or_else(|| PatchError::Damaged(format!("missing {key}")))
}

fn find_payload(bytes: &[u8]) -> Option<usize> {
    bytes
        .windows(PAYLOAD.len())
        .position(|window| window == PAYLOAD)
}

fn compress(bytes: &[u8]) -> Result<Vec<u8>, PatchError> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(bytes)
        .map_err(|error| PatchError::Compress(error.to_string()))?;
    encoder
        .finish()
        .map_err(|error| PatchError::Compress(error.to_string()))
}

fn decompress(bytes: &[u8]) -> Result<Vec<u8>, PatchError> {
    let mut decoder = ZlibDecoder::new(bytes);
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|error| PatchError::Damaged(error.to_string()))?;
    Ok(out)
}

fn encode_delta(keeper: &[u8], original: &[u8]) -> Vec<u8> {
    let index = build_index(keeper);
    let mut out = Vec::from(DELTA_MAGIC);
    let mut cursor = 0_usize;
    while cursor < original.len() {
        if let Some((offset, len)) = longest_match(keeper, original, cursor, &index)
            && len >= 8
        {
            out.push(1);
            out.extend_from_slice(&(offset as u64).to_le_bytes());
            out.extend_from_slice(&(len as u64).to_le_bytes());
            cursor += len;
            continue;
        }
        let start = cursor;
        cursor += 1;
        while cursor < original.len() {
            if longest_match(keeper, original, cursor, &index).is_some_and(|(_, len)| len >= 8) {
                break;
            }
            cursor += 1;
        }
        let lit = &original[start..cursor];
        out.push(2);
        out.extend_from_slice(&(lit.len() as u64).to_le_bytes());
        out.extend_from_slice(lit);
    }
    out
}

fn decode_delta(keeper: &[u8], delta: &[u8]) -> Result<Vec<u8>, PatchError> {
    if !delta.starts_with(DELTA_MAGIC) {
        return Err(PatchError::Damaged("bad delta magic".to_string()));
    }
    let mut cursor = DELTA_MAGIC.len();
    let mut out = Vec::new();
    while cursor < delta.len() {
        let kind = delta[cursor];
        cursor += 1;
        match kind {
            1 => {
                let offset = read_u64(delta, &mut cursor)? as usize;
                let len = read_u64(delta, &mut cursor)? as usize;
                let end = offset
                    .checked_add(len)
                    .ok_or_else(|| PatchError::Damaged("copy overflow".to_string()))?;
                if end > keeper.len() {
                    return Err(PatchError::Damaged("copy past keeper".to_string()));
                }
                out.extend_from_slice(&keeper[offset..end]);
            }
            2 => {
                let len = read_u64(delta, &mut cursor)? as usize;
                let end = cursor
                    .checked_add(len)
                    .ok_or_else(|| PatchError::Damaged("literal overflow".to_string()))?;
                if end > delta.len() {
                    return Err(PatchError::Damaged("truncated literal".to_string()));
                }
                out.extend_from_slice(&delta[cursor..end]);
                cursor = end;
            }
            _ => return Err(PatchError::Damaged("unknown delta record".to_string())),
        }
    }
    Ok(out)
}

fn read_u64(bytes: &[u8], cursor: &mut usize) -> Result<u64, PatchError> {
    let end = cursor
        .checked_add(8)
        .ok_or_else(|| PatchError::Damaged("truncated integer".to_string()))?;
    if end > bytes.len() {
        return Err(PatchError::Damaged("truncated integer".to_string()));
    }
    let mut buf = [0_u8; 8];
    buf.copy_from_slice(&bytes[*cursor..end]);
    *cursor = end;
    Ok(u64::from_le_bytes(buf))
}

fn build_index(keeper: &[u8]) -> HashMap<u64, Vec<usize>> {
    let mut index: HashMap<u64, Vec<usize>> = HashMap::new();
    if keeper.len() < 8 {
        return index;
    }
    let step = if keeper.len() > LARGE_PATCH_BYTES {
        16
    } else {
        1
    };
    let mut offset = 0;
    while offset + 8 <= keeper.len() {
        let key = window_key(&keeper[offset..offset + 8]);
        index.entry(key).or_default().push(offset);
        offset += step;
    }
    index
}

fn window_key(bytes: &[u8]) -> u64 {
    let mut buf = [0_u8; 8];
    buf.copy_from_slice(&bytes[..8]);
    u64::from_le_bytes(buf)
}

fn longest_match(
    keeper: &[u8],
    original: &[u8],
    cursor: usize,
    index: &HashMap<u64, Vec<usize>>,
) -> Option<(usize, usize)> {
    if cursor + 8 > original.len() {
        return None;
    }
    let key = window_key(&original[cursor..cursor + 8]);
    let positions = index.get(&key)?;
    let mut best = None;
    for &offset in positions.iter().take(32) {
        let mut len = 0;
        while cursor + len < original.len()
            && offset + len < keeper.len()
            && original[cursor + len] == keeper[offset + len]
        {
            len += 1;
        }
        if len >= 8 && best.is_none_or(|(_, best_len)| len > best_len) {
            best = Some((offset, len));
        }
    }
    best
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::{
        PatchHeader, build_patch, hopeless_pair, parse_header, restore_bytes, saves_enough,
    };

    fn header() -> PatchHeader {
        PatchHeader {
            original_name: "notes.txt".to_string(),
            original_relpath: "notes.txt".to_string(),
            original_size: 0,
            original_sha256: String::new(),
            original_mtime_ns: Some(1),
            original_mode: Some(0o644),
            keeper_sha256: String::new(),
            keeper_relpath: "keep.txt".to_string(),
            clone: false,
        }
    }

    #[test]
    fn text_edit_round_trips_and_saves_space() {
        let keeper =
            b"alpha beta gamma delta epsilon zeta eta theta iota kappa lambda\n".repeat(80);
        let mut original = keeper.clone();
        original.extend_from_slice(b"extra line that was edited\n");
        let built = build_patch(&keeper, &original, header()).unwrap();
        let restored = restore_bytes(&keeper, &built.bytes).unwrap();
        assert_eq!(restored, original);
        assert!(saves_enough(
            original.len() as u64,
            built.bytes.len() as u64,
            0.5,
            4096
        ));
        let parsed = parse_header(&built.bytes).unwrap();
        assert_eq!(parsed.original_name, "notes.txt");
        assert_eq!(parsed.keeper_relpath, "keep.txt");
    }

    #[test]
    fn damaged_patch_is_rejected() {
        assert!(parse_header(b"not a patch").is_err());
        assert!(restore_bytes(b"abc", b"DATAMAN-PATCH 1\n").is_err());
    }

    #[test]
    fn unrelated_bytes_are_hopeless() {
        let keeper = vec![1_u8; 10_000];
        let original = vec![2_u8; 10_000];
        assert!(hopeless_pair(&keeper, &original));
        assert!(build_patch(&keeper, &original, header()).is_err());
    }

    #[test]
    fn small_saving_misses_the_threshold() {
        assert!(!saves_enough(1000, 600, 0.5, 4096));
        assert!(saves_enough(20_000, 4_000, 0.5, 4096));
    }
}
