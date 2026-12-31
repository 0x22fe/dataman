//! Parse Windows Recycle Bin `$I` records.
//!
//! Each recycled item is stored as a `$R` data file beside a `$I` metadata
//! file. The `$I` record keeps the original path, so a recycled file can be
//! found even when the shell enumerator is incomplete.

/// Original path stored in a Recycle Bin `$I` file, if the bytes are a valid record.
pub(crate) fn original_path_from_info(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 24 {
        return None;
    }
    let version = u64::from_le_bytes(bytes[0..8].try_into().ok()?);
    match version {
        1 => decode_utf16_path(&bytes[24..]),
        2 => original_path_v2(bytes),
        _ => None,
    }
}

fn original_path_v2(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 28 {
        return None;
    }
    let count = u32::from_le_bytes(bytes[24..28].try_into().ok()?) as usize;
    let rest = &bytes[28..];
    // Windows 10 records a UTF-16 character count, including the trailing NUL.
    // Some parsers describe the same field as a byte length; accept that too
    // when the character count cannot fit in the remaining bytes.
    let units = if count > 0 && count.checked_mul(2).is_some_and(|n| n <= rest.len()) {
        count
    } else if count >= 2 && count.is_multiple_of(2) && count <= rest.len() {
        count / 2
    } else {
        return None;
    };
    decode_utf16_units(&rest[..units.saturating_mul(2)])
}

fn decode_utf16_path(bytes: &[u8]) -> Option<String> {
    decode_utf16_units(bytes)
}

fn decode_utf16_units(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 2 || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.as_chunks::<2>().0 {
        let unit = u16::from_le_bytes(*chunk);
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    if units.is_empty() {
        return None;
    }
    String::from_utf16(&units).ok()
}

#[cfg(test)]
mod tests {
    use super::original_path_from_info;

    fn utf16_z(text: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes
    }

    fn header(version: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&version.to_le_bytes());
        bytes.extend_from_slice(&7u64.to_le_bytes());
        bytes.extend_from_slice(&0u64.to_le_bytes());
        bytes
    }

    #[test]
    fn version_1_reads_the_original_path() {
        let mut bytes = header(1);
        bytes.extend(utf16_z(r"C:\Temp\recycle-me.txt"));
        bytes.resize(544, 0);
        assert_eq!(
            original_path_from_info(&bytes).as_deref(),
            Some(r"C:\Temp\recycle-me.txt")
        );
    }

    #[test]
    fn version_2_reads_a_character_count() {
        let path = utf16_z(r"D:\a\_temp\recycle-me.txt");
        let chars = (path.len() / 2) as u32;
        let mut bytes = header(2);
        bytes.extend_from_slice(&chars.to_le_bytes());
        bytes.extend(path);
        assert_eq!(
            original_path_from_info(&bytes).as_deref(),
            Some(r"D:\a\_temp\recycle-me.txt")
        );
    }

    #[test]
    fn version_2_reads_a_byte_length_when_needed() {
        let path = utf16_z(r"C:\Users\runner\recycle-me.txt");
        let mut bytes = header(2);
        bytes.extend_from_slice(&(path.len() as u32).to_le_bytes());
        bytes.extend(path);
        assert_eq!(
            original_path_from_info(&bytes).as_deref(),
            Some(r"C:\Users\runner\recycle-me.txt")
        );
    }

    #[test]
    fn truncated_or_unknown_records_are_rejected() {
        assert_eq!(original_path_from_info(&[0; 10]), None);
        let mut unknown = header(9);
        unknown.extend(utf16_z(r"C:\Temp\a.txt"));
        assert_eq!(original_path_from_info(&unknown), None);
        let mut short_v2 = header(2);
        short_v2.extend_from_slice(&40u32.to_le_bytes());
        short_v2.extend_from_slice(&[b'A', 0]);
        assert_eq!(original_path_from_info(&short_v2), None);
    }
}
