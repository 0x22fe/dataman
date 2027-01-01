//! Text and document extraction, then MinHash.

use std::io::{Cursor, Read};

/// MinHash algorithm version stored with each hash.
pub const MINHASH_VERSION: i64 = 1;

/// Number of MinHash slots.
pub const MINHASH_SLOTS: usize = 64;

/// Text hash plus extracted length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextTypeHash {
    /// Packed MinHash values.
    pub hash: Vec<u8>,
    /// Extracted character count.
    pub chars: usize,
}

/// Failure while hashing text or a document.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TextHashError {
    /// The document type is not extracted in this revision.
    #[error("document format is not supported")]
    Unsupported,
    /// Extraction failed.
    #[error("document extract failed: {0}")]
    Extract(String),
    /// Too little text to hash.
    #[error("not enough text to hash")]
    TooSmall,
}

/// Extract text from `bytes` and compute a MinHash.
///
/// # Errors
///
/// Returns [`TextHashError`] when extraction fails or the text is too small.
pub fn hash_text(bytes: &[u8], mime: Option<&str>) -> Result<TextTypeHash, TextHashError> {
    let text = extract_text(bytes, mime)?;
    minhash_text(&text)
}

/// Extract readable text from a text file or a document.
///
/// # Errors
///
/// Returns [`TextHashError`] when the format is unsupported or damaged.
pub fn extract_text(bytes: &[u8], mime: Option<&str>) -> Result<String, TextHashError> {
    let mime = mime.unwrap_or("");
    if mime == "application/pdf" || bytes.starts_with(b"%PDF") {
        return extract_pdf(bytes);
    }
    if mime.contains("officedocument.wordprocessingml")
        || mime.contains("opendocument.text")
        || bytes.starts_with(b"PK")
    {
        if let Ok(text) = extract_zip_xml(bytes) {
            return Ok(text);
        }
        if mime.contains("officedocument") || mime.contains("opendocument") {
            return Err(TextHashError::Extract("zip document".to_string()));
        }
    }
    if mime == "application/rtf" || bytes.starts_with(b"{\\rtf") {
        return Ok(strip_rtf(&String::from_utf8_lossy(bytes)));
    }
    if mime.starts_with("text/")
        || mime.contains("json")
        || mime.contains("xml")
        || mime.contains("javascript")
        || mime.is_empty()
        || looks_like_text(bytes)
    {
        return Ok(String::from_utf8_lossy(bytes).into_owned());
    }
    Err(TextHashError::Unsupported)
}

fn minhash_text(text: &str) -> Result<TextTypeHash, TextHashError> {
    let tokens = tokenize(text);
    if tokens.len() < 3 {
        return Err(TextHashError::TooSmall);
    }
    let mut slots = [u64::MAX; MINHASH_SLOTS];
    for window in tokens.windows(3) {
        let shingle = format!("{} {} {}", window[0], window[1], window[2]);
        for (index, slot) in slots.iter_mut().enumerate() {
            let hashed = hash_shingle(&shingle, index as u64);
            if hashed < *slot {
                *slot = hashed;
            }
        }
    }
    let mut hash = Vec::with_capacity(MINHASH_SLOTS * 8);
    for slot in slots {
        hash.extend_from_slice(&slot.to_le_bytes());
    }
    Ok(TextTypeHash {
        hash,
        chars: text.chars().count(),
    })
}

/// Estimated Jaccard overlap of two MinHash values, 0.0 to 1.0.
#[must_use]
pub fn minhash_overlap(left: &[u8], right: &[u8]) -> f64 {
    let left_slots = slots(left);
    let right_slots = slots(right);
    if left_slots.is_empty() || left_slots.len() != right_slots.len() {
        return 0.0;
    }
    let same = left_slots
        .iter()
        .zip(right_slots.iter())
        .filter(|(a, b)| a == b)
        .count();
    same as f64 / left_slots.len() as f64
}

fn slots(bytes: &[u8]) -> Vec<u64> {
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|chunk| u64::from_le_bytes(*chunk))
        .collect()
}

fn tokenize(text: &str) -> Vec<String> {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(|token| token.to_lowercase())
        .collect()
}

fn hash_shingle(shingle: &str, seed: u64) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64 ^ seed.wrapping_mul(0x100_0000_01b3);
    for byte in shingle.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

fn extract_pdf(bytes: &[u8]) -> Result<String, TextHashError> {
    let file = pdf::file::FileOptions::cached()
        .parse_options(pdf::object::ParseOptions::tolerant())
        .load(bytes.to_vec())
        .map_err(|error| TextHashError::Extract(error.to_string()))?;
    let resolver = file.resolver();
    let mut text = String::new();
    for page in file.pages() {
        let Ok(page) = page else {
            continue;
        };
        let Some(contents) = page.contents.as_ref() else {
            continue;
        };
        let Ok(ops) = contents.operations(&resolver) else {
            continue;
        };
        append_pdf_ops(&ops, &mut text);
    }
    if text.trim().is_empty() {
        return Err(TextHashError::TooSmall);
    }
    Ok(text)
}

fn append_pdf_ops(ops: &[pdf::content::Op], text: &mut String) {
    for op in ops {
        match op {
            pdf::content::Op::TextDraw { text: drawn } => {
                push_pdf_string(drawn, text);
            }
            pdf::content::Op::TextDrawAdjusted { array } => {
                for item in array {
                    if let pdf::content::TextDrawAdjusted::Text(drawn) = item {
                        push_pdf_string(drawn, text);
                    }
                }
            }
            pdf::content::Op::TextNewline | pdf::content::Op::MoveTextPosition { .. }
                if !text.ends_with('\n') && !text.is_empty() =>
            {
                text.push('\n');
            }
            _ => {}
        }
    }
}

fn push_pdf_string(drawn: &pdf::primitive::PdfString, text: &mut String) {
    let decoded = drawn.to_string_lossy();
    if decoded.is_empty() {
        return;
    }
    if !text.is_empty()
        && !text.ends_with(char::is_whitespace)
        && !decoded.starts_with(char::is_whitespace)
    {
        text.push(' ');
    }
    text.push_str(&decoded);
}

fn extract_zip_xml(bytes: &[u8]) -> Result<String, TextHashError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| TextHashError::Extract(error.to_string()))?;
    let names = ["word/document.xml", "content.xml"];
    for name in names {
        if let Ok(mut file) = archive.by_name(name) {
            let mut xml = String::new();
            file.read_to_string(&mut xml)
                .map_err(|error| TextHashError::Extract(error.to_string()))?;
            return Ok(strip_xml(&xml));
        }
    }
    Err(TextHashError::Unsupported)
}

fn strip_xml(xml: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in xml.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn strip_rtf(rtf: &str) -> String {
    let mut out = String::new();
    let mut chars = rtf.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            while chars.peek().is_some_and(|next| next.is_ascii_alphabetic()) {
                chars.next();
            }
            if chars.peek() == Some(&' ') {
                chars.next();
            }
            continue;
        }
        if ch == '{' || ch == '}' {
            continue;
        }
        out.push(ch);
    }
    out
}

fn looks_like_text(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let sample = &bytes[..bytes.len().min(512)];
    let printable = sample
        .iter()
        .filter(|byte| matches!(**byte, 9 | 10 | 13 | 32..=126) || **byte >= 128)
        .count();
    printable * 10 >= sample.len() * 8
}

/// Line diff of two texts, limited to `limit` lines.
#[must_use]
pub fn line_diff(left: &str, right: &str, limit: usize) -> Vec<String> {
    let left_lines: Vec<&str> = left.lines().collect();
    let right_lines: Vec<&str> = right.lines().collect();
    let mut out = Vec::new();
    let max = left_lines.len().max(right_lines.len());
    for index in 0..max {
        if out.len() >= limit {
            break;
        }
        match (left_lines.get(index), right_lines.get(index)) {
            (Some(a), Some(b)) if a == b => {}
            (Some(a), Some(b)) => {
                out.push(format!("- {a}"));
                if out.len() < limit {
                    out.push(format!("+ {b}"));
                }
            }
            (Some(a), None) => out.push(format!("- {a}")),
            (None, Some(b)) => out.push(format!("+ {b}")),
            (None, None) => {}
        }
    }
    out
}
