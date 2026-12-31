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

mod budget;
mod cancel;
mod error;
mod hash;
mod reader;
mod result;
mod sniff;

pub use budget::MemoryBudget;
pub use cancel::CancelToken;
pub use error::AnalyzeError;
pub use reader::{
    ANALYSIS_VERSION, BLOCK_SIZE, KEEP_IN_MEMORY_BYTES, RAW_HASH_LIMIT_BYTES, ReadCounter,
    analyze_file, analyze_file_with_retry,
};
pub use result::{Analysis, FileKindGuess, SecondReadReason};
pub use sniff::{is_compressed_or_encrypted, sniff_mime};

pub use dataman_model;
pub use dataman_platform;
