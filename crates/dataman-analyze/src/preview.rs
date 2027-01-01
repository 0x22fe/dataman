//! Previews and diffs for files under review. Sensitive files are never previewed.

use crate::budget::MemoryBudget;
use crate::heic::default_heic_decoder;
use crate::image_hash::{decode_rgb, shade_preview};
use crate::text::{extract_text, line_diff};

/// Preview size limit: 8 MB.
pub const PREVIEW_LIMIT_BYTES: u64 = 8 * 1024 * 1024;

/// Side-by-side preview of two files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairPreview {
    /// Left preview lines.
    pub left: Vec<String>,
    /// Right preview lines.
    pub right: Vec<String>,
    /// Diff lines, when both sides are text.
    pub diff: Vec<String>,
}

/// Build a preview. Returns `None` when a file is sensitive, too large, or unreadable.
#[must_use]
pub fn preview_pair(
    left: &[u8],
    right: &[u8],
    left_mime: Option<&str>,
    right_mime: Option<&str>,
    sensitive: bool,
    budget: &MemoryBudget,
) -> Option<PairPreview> {
    if sensitive {
        return None;
    }
    if left.len() as u64 > PREVIEW_LIMIT_BYTES || right.len() as u64 > PREVIEW_LIMIT_BYTES {
        return None;
    }
    if is_image(left_mime) && is_image(right_mime) {
        let decoder = default_heic_decoder();
        let left_pic = decode_rgb(left, left_mime, budget, decoder.as_ref()).ok()?;
        let right_pic = decode_rgb(right, right_mime, budget, decoder.as_ref()).ok()?;
        return Some(PairPreview {
            left: shade_preview(&left_pic, 24, 8),
            right: shade_preview(&right_pic, 24, 8),
            diff: vec![format!(
                "{}x{} | {}x{}",
                left_pic.width, left_pic.height, right_pic.width, right_pic.height
            )],
        });
    }
    let left_text = extract_text(left, left_mime).ok()?;
    let right_text = extract_text(right, right_mime).ok()?;
    Some(PairPreview {
        left: left_text.lines().take(8).map(ToOwned::to_owned).collect(),
        right: right_text.lines().take(8).map(ToOwned::to_owned).collect(),
        diff: line_diff(&left_text, &right_text, 12),
    })
}

fn is_image(mime: Option<&str>) -> bool {
    mime.is_some_and(|name| name.starts_with("image/"))
}
