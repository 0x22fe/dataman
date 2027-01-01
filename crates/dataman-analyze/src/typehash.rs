//! Type-specific hashes computed from file bytes.

use dataman_model::{SimilarityAlgorithm, TypeHashStatus};
use serde_json::json;

use crate::audio::{AudioHashError, hash_audio};
use crate::budget::MemoryBudget;
use crate::heic::heic_enabled;
use crate::image_hash::{ImageHashError, hash_image};
use crate::result::FileKindGuess;
use crate::text::{TextHashError, hash_text};

/// One type-specific hash ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeHash {
    /// Algorithm.
    pub algorithm: SimilarityAlgorithm,
    /// Algorithm version.
    pub algo_version: i64,
    /// Quality, when the algorithm has one.
    pub quality: Option<i64>,
    /// Hash bytes.
    pub hash: Vec<u8>,
    /// Media fields stored in `content.media_json`.
    pub media_json: Option<String>,
    /// Status after hashing.
    pub status: TypeHashStatus,
}

/// Compute the type-specific hash for `bytes`.
#[must_use]
pub fn hash_typed(
    bytes: &[u8],
    mime: Option<&str>,
    kind: FileKindGuess,
    budget: &MemoryBudget,
) -> TypeHash {
    match kind {
        FileKindGuess::Image => hash_image_kind(bytes, mime, budget),
        FileKindGuess::Audio => hash_audio_kind(bytes, mime),
        FileKindGuess::Document => hash_text_kind(bytes, mime),
        FileKindGuess::Video => TypeHash {
            algorithm: SimilarityAlgorithm::VideoFrames,
            algo_version: 1,
            quality: None,
            hash: Vec::new(),
            media_json: None,
            status: TypeHashStatus::FfmpegMissing,
        },
        FileKindGuess::Archive | FileKindGuess::Other => TypeHash {
            algorithm: SimilarityAlgorithm::MinHash,
            algo_version: 1,
            quality: None,
            hash: Vec::new(),
            media_json: None,
            status: TypeHashStatus::NotNeeded,
        },
    }
}

fn hash_image_kind(bytes: &[u8], mime: Option<&str>, budget: &MemoryBudget) -> TypeHash {
    match hash_image(bytes, mime, budget) {
        Ok(hashed) => TypeHash {
            algorithm: SimilarityAlgorithm::Pdq,
            algo_version: crate::pdq::PDQ_VERSION,
            quality: Some(hashed.quality),
            hash: hashed.hash,
            media_json: Some(
                json!({
                    "width": hashed.width,
                    "height": hashed.height,
                    "quality": hashed.quality,
                })
                .to_string(),
            ),
            status: TypeHashStatus::Done,
        },
        Err(ImageHashError::Heic(crate::heic::HeicError::Disabled)) => TypeHash {
            algorithm: SimilarityAlgorithm::Pdq,
            algo_version: crate::pdq::PDQ_VERSION,
            quality: None,
            hash: Vec::new(),
            media_json: None,
            status: TypeHashStatus::Unsupported,
        },
        Err(ImageHashError::TooLarge)
        | Err(ImageHashError::Heic(crate::heic::HeicError::TooLarge)) => TypeHash {
            algorithm: SimilarityAlgorithm::Pdq,
            algo_version: crate::pdq::PDQ_VERSION,
            quality: None,
            hash: Vec::new(),
            media_json: None,
            status: TypeHashStatus::TooLarge,
        },
        Err(_) => TypeHash {
            algorithm: SimilarityAlgorithm::Pdq,
            algo_version: crate::pdq::PDQ_VERSION,
            quality: None,
            hash: Vec::new(),
            media_json: None,
            status: if mime.is_some_and(|name| name.contains("heic") || name.contains("heif"))
                && !heic_enabled()
            {
                TypeHashStatus::Unsupported
            } else {
                TypeHashStatus::Failed
            },
        },
    }
}

fn hash_audio_kind(bytes: &[u8], mime: Option<&str>) -> TypeHash {
    match hash_audio(bytes, mime) {
        Ok(hashed) => TypeHash {
            algorithm: SimilarityAlgorithm::Chromaprint,
            algo_version: crate::audio::CHROMAPRINT_VERSION,
            quality: None,
            hash: hashed.hash,
            media_json: Some(json!({ "duration_ms": hashed.duration_ms }).to_string()),
            status: TypeHashStatus::Done,
        },
        Err(AudioHashError::Unsupported) => TypeHash {
            algorithm: SimilarityAlgorithm::Chromaprint,
            algo_version: crate::audio::CHROMAPRINT_VERSION,
            quality: None,
            hash: Vec::new(),
            media_json: None,
            status: TypeHashStatus::Unsupported,
        },
        Err(_) => TypeHash {
            algorithm: SimilarityAlgorithm::Chromaprint,
            algo_version: crate::audio::CHROMAPRINT_VERSION,
            quality: None,
            hash: Vec::new(),
            media_json: None,
            status: TypeHashStatus::Failed,
        },
    }
}

fn hash_text_kind(bytes: &[u8], mime: Option<&str>) -> TypeHash {
    match hash_text(bytes, mime) {
        Ok(hashed) => TypeHash {
            algorithm: SimilarityAlgorithm::MinHash,
            algo_version: crate::text::MINHASH_VERSION,
            quality: None,
            hash: hashed.hash,
            media_json: Some(json!({ "chars": hashed.chars }).to_string()),
            status: TypeHashStatus::Done,
        },
        Err(TextHashError::Unsupported) => TypeHash {
            algorithm: SimilarityAlgorithm::MinHash,
            algo_version: crate::text::MINHASH_VERSION,
            quality: None,
            hash: Vec::new(),
            media_json: None,
            status: TypeHashStatus::Unsupported,
        },
        Err(_) => TypeHash {
            algorithm: SimilarityAlgorithm::MinHash,
            algo_version: crate::text::MINHASH_VERSION,
            quality: None,
            hash: Vec::new(),
            media_json: None,
            status: TypeHashStatus::Failed,
        },
    }
}
