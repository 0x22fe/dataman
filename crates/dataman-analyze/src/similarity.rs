//! Near-duplicate matching. Two signals must agree. Sets form around one keeper.

use dataman_model::SimilarityAlgorithm;
use serde_json::Value;

use crate::audio::{chromaprint_score, durations_agree};
use crate::pdq::{PDQ_MATCH_LIMIT, PDQ_MIN_QUALITY, hamming256};
use crate::text::minhash_overlap;

/// Thresholds for near-duplicate matching.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatchLimits {
    /// TLSH distance limit.
    pub raw_distance: u32,
    /// PDQ distance limit.
    pub image_distance: u32,
    /// MinHash overlap threshold.
    pub text_overlap: f64,
}

impl Default for MatchLimits {
    fn default() -> Self {
        Self {
            raw_distance: 30,
            image_distance: PDQ_MATCH_LIMIT,
            text_overlap: 0.8,
        }
    }
}

/// One hashed file used for matching.
#[derive(Debug, Clone)]
pub struct HashedFile {
    /// Content id.
    pub content_id: i64,
    /// Algorithm.
    pub algorithm: SimilarityAlgorithm,
    /// Type hash.
    pub hash: Vec<u8>,
    /// Quality, when present.
    pub quality: Option<i64>,
    /// Size in bytes.
    pub size: i64,
    /// MIME type.
    pub mime: Option<String>,
    /// media_json from the catalog.
    pub media_json: Option<String>,
    /// TLSH bytes, when present.
    pub raw_hash: Option<Vec<u8>>,
}

/// One confirmed near-duplicate pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmedPair {
    /// Smaller content id.
    pub content_a: i64,
    /// Larger content id.
    pub content_b: i64,
    /// Algorithm.
    pub algorithm: SimilarityAlgorithm,
    /// Distance or inverse overlap, stored as an integer.
    pub distance: i64,
}

/// True when `left` and `right` are near-duplicates under two agreeing signals.
#[must_use]
pub fn pair_matches(left: &HashedFile, right: &HashedFile, limits: MatchLimits) -> Option<i64> {
    if left.algorithm != right.algorithm || left.content_id == right.content_id {
        return None;
    }
    if !same_kind(left.mime.as_deref(), right.mime.as_deref(), left.algorithm) {
        return None;
    }
    match left.algorithm {
        SimilarityAlgorithm::Pdq => image_match(left, right, limits),
        SimilarityAlgorithm::Chromaprint => audio_match(left, right),
        SimilarityAlgorithm::MinHash => text_match(left, right, limits),
        SimilarityAlgorithm::VideoFrames => None,
    }
}

/// Find confirmed pairs. Compares only within one algorithm.
#[must_use]
pub fn find_pairs(files: &[HashedFile], limits: MatchLimits) -> Vec<ConfirmedPair> {
    let mut pairs = Vec::new();
    for (index, left) in files.iter().enumerate() {
        for right in files.iter().skip(index + 1) {
            if let Some(distance) = pair_matches(left, right, limits) {
                let (content_a, content_b) = if left.content_id < right.content_id {
                    (left.content_id, right.content_id)
                } else {
                    (right.content_id, left.content_id)
                };
                pairs.push(ConfirmedPair {
                    content_a,
                    content_b,
                    algorithm: left.algorithm,
                    distance,
                });
            }
        }
    }
    pairs
}

/// Search `queries` against `corpus` and return how many queries found a match
/// at `image_distance`. Used by the similarity-search benchmark.
#[must_use]
pub fn search_pdq(corpus: &[[u8; 32]], queries: &[[u8; 32]], image_distance: u32) -> usize {
    let mut hits = 0;
    for query in queries {
        if corpus
            .iter()
            .any(|hash| hamming256(query, hash) <= image_distance)
        {
            hits += 1;
        }
    }
    hits
}

fn image_match(left: &HashedFile, right: &HashedFile, limits: MatchLimits) -> Option<i64> {
    if left.quality.unwrap_or(0) < PDQ_MIN_QUALITY || right.quality.unwrap_or(0) < PDQ_MIN_QUALITY {
        return None;
    }
    if left.hash.len() != 32 || right.hash.len() != 32 {
        return None;
    }
    let distance = hamming256(&left.hash, &right.hash);
    if distance > limits.image_distance {
        return None;
    }
    if !image_second_signal(left, right) {
        return None;
    }
    Some(i64::from(distance))
}

fn image_second_signal(left: &HashedFile, right: &HashedFile) -> bool {
    let (lw, lh) = dimensions(left.media_json.as_deref());
    let (rw, rh) = dimensions(right.media_json.as_deref());
    if let (Some(lw), Some(lh), Some(rw), Some(rh)) = (lw, lh, rw, rh)
        && lw > 0
        && lh > 0
        && rw > 0
        && rh > 0
    {
        if lw == rw && lh == rh {
            return true;
        }
        let left_aspect = f64::from(lw) / f64::from(lh);
        let right_aspect = f64::from(rw) / f64::from(rh);
        if (left_aspect - right_aspect).abs() / left_aspect.max(right_aspect) <= 0.05 {
            return true;
        }
    }
    size_close(left.size, right.size, 50)
}

fn audio_match(left: &HashedFile, right: &HashedFile) -> Option<i64> {
    let score = chromaprint_score(&left.hash, &right.hash);
    if score < 850 {
        return None;
    }
    let left_ms = duration_ms(left.media_json.as_deref()).unwrap_or(0);
    let right_ms = duration_ms(right.media_json.as_deref()).unwrap_or(0);
    if left_ms == 0 || right_ms == 0 || !durations_agree(left_ms, right_ms) {
        return None;
    }
    Some(i64::from(1000_u32.saturating_sub(score)))
}

fn text_match(left: &HashedFile, right: &HashedFile, limits: MatchLimits) -> Option<i64> {
    if !size_close(left.size, right.size, 50) {
        return None;
    }
    let overlap = minhash_overlap(&left.hash, &right.hash);
    if overlap < limits.text_overlap {
        return None;
    }
    if !text_second_signal(left, right, limits) {
        return None;
    }
    Some(((1.0 - overlap) * 1000.0).round() as i64)
}

fn text_second_signal(left: &HashedFile, right: &HashedFile, limits: MatchLimits) -> bool {
    if let (Some(raw_left), Some(raw_right)) = (&left.raw_hash, &right.raw_hash)
        && let Some(distance) = tlsh_distance(raw_left, raw_right)
        && distance <= limits.raw_distance.saturating_add(20)
    {
        return true;
    }
    if let (Some(left_chars), Some(right_chars)) = (
        chars_of(left.media_json.as_deref()),
        chars_of(right.media_json.as_deref()),
    ) && size_close(left_chars as i64, right_chars as i64, 15)
    {
        return true;
    }
    size_close(left.size, right.size, 25)
}

fn chars_of(media: Option<&str>) -> Option<u64> {
    let media = media?;
    let value = serde_json::from_str::<Value>(media).ok()?;
    value.get("chars").and_then(Value::as_u64)
}

fn tlsh_distance(left: &[u8], right: &[u8]) -> Option<u32> {
    let left_text = std::str::from_utf8(left).ok()?;
    let right_text = std::str::from_utf8(right).ok()?;
    let left_hash: tlsh2::TlshDefault = left_text.parse().ok()?;
    let right_hash: tlsh2::TlshDefault = right_text.parse().ok()?;
    u32::try_from(left_hash.diff(&right_hash, true)).ok()
}

fn same_kind(left: Option<&str>, right: Option<&str>, algorithm: SimilarityAlgorithm) -> bool {
    match algorithm {
        SimilarityAlgorithm::Pdq => {
            left.is_some_and(|mime| mime.starts_with("image/"))
                && right.is_some_and(|mime| mime.starts_with("image/"))
        }
        SimilarityAlgorithm::Chromaprint => {
            left.is_some_and(|mime| mime.starts_with("audio/"))
                && right.is_some_and(|mime| mime.starts_with("audio/"))
        }
        SimilarityAlgorithm::MinHash => true,
        SimilarityAlgorithm::VideoFrames => false,
    }
}

fn dimensions(media: Option<&str>) -> (Option<u32>, Option<u32>) {
    let Some(media) = media else {
        return (None, None);
    };
    let Ok(value) = serde_json::from_str::<Value>(media) else {
        return (None, None);
    };
    (
        value
            .get("width")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok()),
        value
            .get("height")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok()),
    )
}

fn duration_ms(media: Option<&str>) -> Option<u64> {
    let media = media?;
    let value = serde_json::from_str::<Value>(media).ok()?;
    value.get("duration_ms").and_then(Value::as_u64)
}

fn size_close(left: i64, right: i64, percent: i64) -> bool {
    let larger = left.max(right).max(1);
    let diff = left.abs_diff(right) as i64;
    diff.saturating_mul(100) / larger <= percent
}
