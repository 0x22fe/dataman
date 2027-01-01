//! HEIC decoding behind a small interface.
//!
//! The default decoder is `heifer`. If that fails, `heif-oxide` is tried.
//! A build without the `heic` feature leaves both out. HEVC is covered by
//! patents in some countries; the decoder licence does not grant patent rights.

use crate::budget::MemoryBudget;

/// One decoded picture, 8-bit RGB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedRgb {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Packed RGB bytes, length `width * height * 3`.
    pub rgb: Vec<u8>,
}

/// Failure while decoding a HEIC file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HeicError {
    /// This build left HEIC support out.
    #[error("HEIC support is not in this build")]
    Disabled,
    /// The bytes are not a HEIC image this decoder can read.
    #[error("HEIC decode failed: {0}")]
    Failed(String),
    /// The decoded picture would exceed the memory budget.
    #[error("HEIC picture is too large for the memory budget")]
    TooLarge,
}

/// Decode HEIC bytes to RGB.
pub trait HeicDecoder: Send + Sync {
    /// Decode `bytes`. Damaged input returns an error and never panics.
    ///
    /// # Errors
    ///
    /// Returns [`HeicError`] when decoding fails or the picture is too large.
    fn decode_rgb(&self, bytes: &[u8], budget: &MemoryBudget) -> Result<DecodedRgb, HeicError>;
}

/// Decoder used by this build.
#[must_use]
pub fn default_heic_decoder() -> Box<dyn HeicDecoder> {
    #[cfg(feature = "heic")]
    {
        Box::new(FallbackHeicDecoder)
    }
    #[cfg(not(feature = "heic"))]
    {
        Box::new(DisabledHeicDecoder)
    }
}

/// True when this build can decode HEIC.
#[must_use]
pub const fn heic_enabled() -> bool {
    cfg!(feature = "heic")
}

/// True when `bytes` look like a HEIF/HEIC container.
#[must_use]
pub fn looks_like_heic(bytes: &[u8]) -> bool {
    if bytes.len() < 12 {
        return false;
    }
    if &bytes[4..8] != b"ftyp" {
        return false;
    }
    let brand = &bytes[8..12];
    matches!(
        brand,
        b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"mif1" | b"msf1"
    )
}

#[cfg(not(feature = "heic"))]
struct DisabledHeicDecoder;

#[cfg(not(feature = "heic"))]
impl HeicDecoder for DisabledHeicDecoder {
    fn decode_rgb(&self, _bytes: &[u8], _budget: &MemoryBudget) -> Result<DecodedRgb, HeicError> {
        Err(HeicError::Disabled)
    }
}

#[cfg(feature = "heic")]
struct FallbackHeicDecoder;

#[cfg(feature = "heic")]
impl HeicDecoder for FallbackHeicDecoder {
    fn decode_rgb(&self, bytes: &[u8], budget: &MemoryBudget) -> Result<DecodedRgb, HeicError> {
        match decode_heifer(bytes, budget) {
            Ok(image) => Ok(image),
            Err(HeicError::TooLarge) => Err(HeicError::TooLarge),
            Err(_) => decode_heif_oxide(bytes, budget),
        }
    }
}

#[cfg(feature = "heic")]
fn decode_heifer(bytes: &[u8], budget: &MemoryBudget) -> Result<DecodedRgb, HeicError> {
    let decoded = heifer::decode(bytes).map_err(|error| HeicError::Failed(error.to_string()))?;
    let width = decoded.width;
    let height = decoded.height;
    let rgba = decoded.to_rgba8();
    rgba_to_rgb(width, height, &rgba, budget)
}

#[cfg(feature = "heic")]
fn decode_heif_oxide(bytes: &[u8], budget: &MemoryBudget) -> Result<DecodedRgb, HeicError> {
    let decoded =
        heif_oxide::decode_bytes(bytes).map_err(|error| HeicError::Failed(error.to_string()))?;
    rgb_from_oxide(decoded, budget)
}

#[cfg(feature = "heic")]
fn rgb_from_oxide(
    decoded: heif_oxide::DecodedImage,
    budget: &MemoryBudget,
) -> Result<DecodedRgb, HeicError> {
    let width = decoded.width;
    let height = decoded.height;
    match decoded.pixels {
        heif_oxide::Pixels::Rgb8(rgb) => finish_rgb(width, height, rgb, budget),
        heif_oxide::Pixels::Rgba8(rgba) => rgba_to_rgb(width, height, &rgba, budget),
        heif_oxide::Pixels::Rgb16(samples) => {
            let rgb = samples.iter().map(|value| (value >> 8) as u8).collect();
            finish_rgb(width, height, rgb, budget)
        }
        heif_oxide::Pixels::Rgba16(samples) => {
            let rgba: Vec<u8> = samples.iter().map(|value| (value >> 8) as u8).collect();
            rgba_to_rgb(width, height, &rgba, budget)
        }
    }
}

#[cfg(feature = "heic")]
fn rgba_to_rgb(
    width: u32,
    height: u32,
    rgba: &[u8],
    budget: &MemoryBudget,
) -> Result<DecodedRgb, HeicError> {
    let pixels = usize::try_from(width)
        .ok()
        .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
        .ok_or(HeicError::TooLarge)?;
    if rgba.len() < pixels.saturating_mul(4) {
        return Err(HeicError::Failed("truncated RGBA buffer".to_string()));
    }
    let mut rgb = Vec::with_capacity(pixels.saturating_mul(3));
    for chunk in rgba.as_chunks::<4>().0.iter().take(pixels) {
        rgb.extend_from_slice(&chunk[..3]);
    }
    finish_rgb(width, height, rgb, budget)
}

#[cfg(feature = "heic")]
fn finish_rgb(
    width: u32,
    height: u32,
    rgb: Vec<u8>,
    budget: &MemoryBudget,
) -> Result<DecodedRgb, HeicError> {
    let needed = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(3);
    if needed == 0 || rgb.len() < usize::try_from(needed).unwrap_or(usize::MAX) {
        return Err(HeicError::Failed("empty picture".to_string()));
    }
    if budget.try_acquire(needed).is_none() {
        return Err(HeicError::TooLarge);
    }
    Ok(DecodedRgb { width, height, rgb })
}
