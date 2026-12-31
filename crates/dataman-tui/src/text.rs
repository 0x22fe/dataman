//! Display helpers. Control characters in names are escaped.

use dataman_model::StoredPath;

/// Escape control characters in `text` for display.
#[must_use]
pub fn escape_display(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_control() {
            out.push_str(&format!("\\u{{{:04X}}}", ch as u32));
        } else {
            out.push(ch);
        }
    }
    out
}

/// Display a stored path with control characters escaped.
#[must_use]
pub fn display_path(path: &str) -> String {
    match StoredPath::from_stored_bytes(path.as_bytes().to_vec()) {
        Ok(stored) => stored.to_display_string(),
        Err(_) => escape_display(path),
    }
}

/// Clip `text` to `width` columns, keeping an ellipsis when needed.
#[must_use]
pub fn clip(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= width {
        return text.to_string();
    }
    if width == 1 {
        return "…".to_string();
    }
    let mut out: String = chars.into_iter().take(width - 1).collect();
    out.push('…');
    out
}
