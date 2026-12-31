//! Parse a size such as `10`, `4K` or `2MiB`.

use crate::error::EngineError;

/// Parse `SIZE` as a byte count. Suffixes are powers of 1024.
///
/// # Errors
///
/// Returns [`EngineError::BadSize`] when `text` is not a size.
pub fn parse_size(text: &str) -> Result<u64, EngineError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(EngineError::BadSize {
            value: text.to_string(),
        });
    }
    let split = trimmed
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(trimmed.len());
    let (digits, suffix) = trimmed.split_at(split);
    if digits.is_empty() {
        return Err(EngineError::BadSize {
            value: text.to_string(),
        });
    }
    let value: u64 = digits.parse().map_err(|_| EngineError::BadSize {
        value: text.to_string(),
    })?;
    let factor = match suffix.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "k" | "kb" | "kib" => 1024,
        "m" | "mb" | "mib" => 1024 * 1024,
        "g" | "gb" | "gib" => 1024 * 1024 * 1024,
        "t" | "tb" | "tib" => 1024 * 1024 * 1024 * 1024,
        _ => {
            return Err(EngineError::BadSize {
                value: text.to_string(),
            });
        }
    };
    value.checked_mul(factor).ok_or(EngineError::BadSize {
        value: text.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::parse_size;

    #[test]
    fn parses_plain_and_suffixed_sizes() {
        assert_eq!(parse_size("10").unwrap(), 10);
        assert_eq!(parse_size("4K").unwrap(), 4096);
        assert_eq!(parse_size("2MiB").unwrap(), 2 * 1024 * 1024);
    }

    #[test]
    fn rejects_unknown_suffix() {
        assert!(parse_size("12Q").is_err());
        assert!(parse_size("").is_err());
    }
}
