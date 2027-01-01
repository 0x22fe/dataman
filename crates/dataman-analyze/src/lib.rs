//! Single-pass file analysis for dataman.
//!
//! A file is read once, in 1 MB blocks. Each block feeds SHA-256, entropy, the
//! first 16 bytes, file type, compression samples and the raw similarity hash.
//! Files up to 64 MB stay in memory when the shared budget allows it, so later
//! type-specific hashes can use the same bytes. The raw similarity hash covers
//! only the first 16 MB.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod audio;
mod budget;
mod cancel;
mod error;
mod hash;
mod heic;
mod image_hash;
mod patch;
mod pdq;
mod preview;
mod reader;
mod result;
mod similarity;
mod sniff;
mod text;
mod typehash;

pub use audio::{
    AudioHashError, AudioTypeHash, CHROMAPRINT_VERSION, chromaprint_score, durations_agree,
    hash_audio,
};
pub use budget::MemoryBudget;
pub use cancel::CancelToken;
pub use error::AnalyzeError;
pub use heic::{
    DecodedRgb, HeicDecoder, HeicError, default_heic_decoder, heic_enabled, looks_like_heic,
};
pub use image_hash::{
    ImageHashError, ImageTypeHash, decode_rgb, hash_image, hash_image_with, shade_preview,
};
pub use patch::{
    BuiltPatch, LARGE_PATCH_BYTES, MAX_PATCH_FILE_BYTES, PatchError, PatchHeader, build_patch,
    hopeless_pair, parse_header, restore_bytes, saves_enough, sha256_hex,
};
pub use pdq::{PDQ_MATCH_LIMIT, PDQ_MIN_QUALITY, PDQ_VERSION, hamming256, pdq_hash};
pub use preview::{PREVIEW_LIMIT_BYTES, PairPreview, preview_pair};
pub use reader::{
    ANALYSIS_VERSION, BLOCK_SIZE, KEEP_IN_MEMORY_BYTES, RAW_HASH_LIMIT_BYTES, ReadCounter,
    analyze_file, analyze_file_with_retry, classify_mime,
};
pub use result::{Analysis, FileKindGuess, SecondReadReason};
pub use similarity::{
    ConfirmedPair, HashedFile, MatchLimits, find_pairs, pair_matches, search_pdq,
};
pub use sniff::{is_compressed_or_encrypted, sniff_mime};
pub use text::{
    MINHASH_SLOTS, MINHASH_VERSION, TextHashError, TextTypeHash, extract_text, hash_text,
    line_diff, minhash_overlap,
};
pub use typehash::{TypeHash, hash_typed};

pub use dataman_model;
pub use dataman_platform;
