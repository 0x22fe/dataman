//! WTF-8 encoding used for Windows path bytes.
//!
//! WTF-8 is UTF-8 plus three-byte encodings of unpaired UTF-16 surrogates, so a
//! Windows name round-trips even when it is not well-formed Unicode.

use std::fmt;

/// A byte sequence that is not well-formed WTF-8.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wtf8Error {
    /// Byte offset where decoding failed.
    pub offset: usize,
}

impl fmt::Display for Wtf8Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid WTF-8 at byte {}", self.offset)
    }
}

impl std::error::Error for Wtf8Error {}

/// Encode UTF-16 code units as WTF-8.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn encode_wide(wide: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(wide.len());
    let mut index = 0;
    while index < wide.len() {
        let unit = wide[index];
        if (0xD800..=0xDBFF).contains(&unit)
            && index + 1 < wide.len()
            && (0xDC00..=0xDFFF).contains(&wide[index + 1])
        {
            let high = u32::from(unit - 0xD800);
            let low = u32::from(wide[index + 1] - 0xDC00);
            let scalar = 0x10000 + ((high << 10) | low);
            push_scalar(&mut out, scalar);
            index += 2;
            continue;
        }
        if (0xD800..=0xDFFF).contains(&unit) {
            push_surrogate(&mut out, unit);
        } else {
            push_scalar(&mut out, u32::from(unit));
        }
        index += 1;
    }
    out
}

/// Decode WTF-8 into UTF-16 code units.
///
/// # Errors
///
/// Returns [`Wtf8Error`] when `bytes` is not well-formed WTF-8.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn decode_wide(bytes: &[u8]) -> Result<Vec<u16>, Wtf8Error> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let (scalar, width, surrogate) = decode_one(bytes, index)?;
        if surrogate || scalar <= 0xFFFF {
            out.push(scalar as u16);
        } else {
            let rest = scalar - 0x10000;
            out.push(0xD800 + ((rest >> 10) as u16));
            out.push(0xDC00 + ((rest & 0x3FF) as u16));
        }
        index += width;
    }
    Ok(out)
}

/// Return true when `bytes` is well-formed WTF-8.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_valid(bytes: &[u8]) -> bool {
    decode_wide(bytes).is_ok()
}

/// Return true when `bytes` is well-formed UTF-8, so it can be stored as a JSON string.
pub fn is_utf8(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok()
}

#[cfg_attr(not(windows), allow(dead_code))]
fn push_scalar(out: &mut Vec<u8>, scalar: u32) {
    if scalar <= 0x7F {
        out.push(scalar as u8);
    } else if scalar <= 0x7FF {
        out.push(0xC0 | ((scalar >> 6) as u8));
        out.push(0x80 | ((scalar & 0x3F) as u8));
    } else if scalar <= 0xFFFF {
        out.push(0xE0 | ((scalar >> 12) as u8));
        out.push(0x80 | (((scalar >> 6) & 0x3F) as u8));
        out.push(0x80 | ((scalar & 0x3F) as u8));
    } else {
        out.push(0xF0 | ((scalar >> 18) as u8));
        out.push(0x80 | (((scalar >> 12) & 0x3F) as u8));
        out.push(0x80 | (((scalar >> 6) & 0x3F) as u8));
        out.push(0x80 | ((scalar & 0x3F) as u8));
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn push_surrogate(out: &mut Vec<u8>, unit: u16) {
    let scalar = u32::from(unit);
    out.push(0xE0 | ((scalar >> 12) as u8));
    out.push(0x80 | (((scalar >> 6) & 0x3F) as u8));
    out.push(0x80 | ((scalar & 0x3F) as u8));
}

#[cfg_attr(not(windows), allow(dead_code))]
fn decode_one(bytes: &[u8], index: usize) -> Result<(u32, usize, bool), Wtf8Error> {
    let first = bytes[index];
    if first <= 0x7F {
        return Ok((u32::from(first), 1, false));
    }
    if (0xC2..=0xDF).contains(&first) {
        let b1 = cont(bytes, index, 1)?;
        let scalar = (u32::from(first & 0x1F) << 6) | u32::from(b1 & 0x3F);
        return Ok((scalar, 2, false));
    }
    if (0xE0..=0xEF).contains(&first) {
        let b1 = cont(bytes, index, 1)?;
        let b2 = cont(bytes, index, 2)?;
        if first == 0xE0 && b1 < 0xA0 {
            return Err(Wtf8Error { offset: index });
        }
        let scalar =
            (u32::from(first & 0x0F) << 12) | (u32::from(b1 & 0x3F) << 6) | u32::from(b2 & 0x3F);
        let surrogate = (0xD800..=0xDFFF).contains(&scalar);
        if (0xD800..=0xDFFF).contains(&scalar) || scalar >= 0x800 {
            return Ok((scalar, 3, surrogate));
        }
        return Err(Wtf8Error { offset: index });
    }
    if (0xF0..=0xF4).contains(&first) {
        let b1 = cont(bytes, index, 1)?;
        let b2 = cont(bytes, index, 2)?;
        let b3 = cont(bytes, index, 3)?;
        if first == 0xF0 && b1 < 0x90 {
            return Err(Wtf8Error { offset: index });
        }
        if first == 0xF4 && b1 > 0x8F {
            return Err(Wtf8Error { offset: index });
        }
        let scalar = (u32::from(first & 0x07) << 18)
            | (u32::from(b1 & 0x3F) << 12)
            | (u32::from(b2 & 0x3F) << 6)
            | u32::from(b3 & 0x3F);
        return Ok((scalar, 4, false));
    }
    Err(Wtf8Error { offset: index })
}

#[cfg_attr(not(windows), allow(dead_code))]
fn cont(bytes: &[u8], index: usize, offset: usize) -> Result<u8, Wtf8Error> {
    match bytes.get(index + offset) {
        Some(byte) if (*byte & 0xC0) == 0x80 => Ok(*byte),
        _ => Err(Wtf8Error { offset: index }),
    }
}

#[cfg(test)]
mod tests {
    use super::{decode_wide, encode_wide, is_utf8, is_valid};

    #[test]
    fn ascii_round_trip() {
        let wide: Vec<u16> = "dataman".encode_utf16().collect();
        let bytes = encode_wide(&wide);
        assert_eq!(bytes, b"dataman");
        assert_eq!(decode_wide(&bytes).unwrap(), wide);
    }

    #[test]
    fn unpaired_surrogate_round_trip() {
        let wide = vec![0xD800, u16::from(b'x')];
        let bytes = encode_wide(&wide);
        assert!(!is_utf8(&bytes));
        assert!(is_valid(&bytes));
        assert_eq!(decode_wide(&bytes).unwrap(), wide);
    }

    #[test]
    fn paired_surrogates_become_utf8() {
        let wide: Vec<u16> = "😀".encode_utf16().collect();
        let bytes = encode_wide(&wide);
        assert_eq!(bytes, "😀".as_bytes());
        assert_eq!(decode_wide(&bytes).unwrap(), wide);
    }

    #[test]
    fn rejects_truncated_sequence() {
        assert!(decode_wide(&[0xE0, 0xA0]).is_err());
    }
}
