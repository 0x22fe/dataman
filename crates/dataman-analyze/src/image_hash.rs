//! Decode images, including HEIC, and compute a PDQ hash.

use image::ImageReader;
use std::io::Cursor;

use crate::budget::MemoryBudget;
use crate::heic::{DecodedRgb, HeicDecoder, HeicError, default_heic_decoder, looks_like_heic};
use crate::pdq::pdq_hash;

/// Image hash plus the dimensions used as the second signal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageTypeHash {
    /// PDQ bytes.
    pub hash: Vec<u8>,
    /// PDQ quality, 0 to 100.
    pub quality: i64,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// Failure while hashing an image.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImageHashError {
    /// HEIC support is missing or decoding failed.
    #[error("{0}")]
    Heic(#[from] HeicError),
    /// The image crate could not decode the bytes.
    #[error("image decode failed: {0}")]
    Decode(String),
    /// The picture is too large for the memory budget.
    #[error("image is too large for the memory budget")]
    TooLarge,
    /// The picture is too small or too flat to hash.
    #[error("image cannot be hashed")]
    Unhashable,
}

/// Decode `bytes` and compute a PDQ hash.
///
/// # Errors
///
/// Returns [`ImageHashError`] when the file cannot be decoded or hashed.
pub fn hash_image(
    bytes: &[u8],
    mime: Option<&str>,
    budget: &MemoryBudget,
) -> Result<ImageTypeHash, ImageHashError> {
    hash_image_with(bytes, mime, budget, default_heic_decoder().as_ref())
}

/// Decode `bytes` with `decoder` and compute a PDQ hash.
///
/// # Errors
///
/// Returns [`ImageHashError`] when the file cannot be decoded or hashed.
pub fn hash_image_with(
    bytes: &[u8],
    mime: Option<&str>,
    budget: &MemoryBudget,
    decoder: &dyn HeicDecoder,
) -> Result<ImageTypeHash, ImageHashError> {
    let picture = decode_rgb(bytes, mime, budget, decoder)?;
    let (hash, quality) =
        pdq_hash(picture.width, picture.height, &picture.rgb).ok_or(ImageHashError::Unhashable)?;
    Ok(ImageTypeHash {
        hash: hash.to_vec(),
        quality,
        width: picture.width,
        height: picture.height,
    })
}

/// Decode an image to RGB, using the HEIC decoder when needed.
///
/// # Errors
///
/// Returns [`ImageHashError`] when decoding fails.
pub fn decode_rgb(
    bytes: &[u8],
    mime: Option<&str>,
    budget: &MemoryBudget,
    decoder: &dyn HeicDecoder,
) -> Result<DecodedRgb, ImageHashError> {
    if looks_like_heic(bytes)
        || mime.is_some_and(|name| name.contains("heic") || name.contains("heif"))
    {
        return Ok(decoder.decode_rgb(bytes, budget)?);
    }
    decode_with_image(bytes, budget)
}

fn decode_with_image(bytes: &[u8], budget: &MemoryBudget) -> Result<DecodedRgb, ImageHashError> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| ImageHashError::Decode(error.to_string()))?;
    let image = reader
        .decode()
        .map_err(|error| ImageHashError::Decode(error.to_string()))?;
    let rgb = image.to_rgb8();
    let width = rgb.width();
    let height = rgb.height();
    let needed = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(3);
    if budget.try_acquire(needed.max(1)).is_none() {
        return Err(ImageHashError::TooLarge);
    }
    Ok(DecodedRgb {
        width,
        height,
        rgb: rgb.into_raw(),
    })
}

/// Tiny grayscale preview as shade characters, at most `cols` by `rows`.
#[must_use]
pub fn shade_preview(picture: &DecodedRgb, cols: usize, rows: usize) -> Vec<String> {
    const SHADES: &[u8] = b" .:-=+*#%@";
    let cols = cols.max(1);
    let rows = rows.max(1);
    let mut lines = Vec::with_capacity(rows);
    for y in 0..rows {
        let mut line = String::with_capacity(cols);
        let py = (y as u32)
            .saturating_mul(picture.height)
            .checked_div(rows as u32)
            .unwrap_or(0)
            .min(picture.height.saturating_sub(1));
        for x in 0..cols {
            let px = (x as u32)
                .saturating_mul(picture.width)
                .checked_div(cols as u32)
                .unwrap_or(0)
                .min(picture.width.saturating_sub(1));
            let index = ((py * picture.width + px) * 3) as usize;
            let luma = if index + 2 < picture.rgb.len() {
                (u16::from(picture.rgb[index])
                    + u16::from(picture.rgb[index + 1])
                    + u16::from(picture.rgb[index + 2]))
                    / 3
            } else {
                0
            };
            let shade = SHADES[(usize::from(luma) * (SHADES.len() - 1)) / 255];
            line.push(char::from(shade));
        }
        lines.push(line);
    }
    lines
}
