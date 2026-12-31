//! Result of analyzing one file.

use dataman_model::{RawHashStatus, TypeHashStatus};

use crate::budget::MemoryGuard;

/// Why a later step may read the file again.
///
/// These are the cases listed in the plan. A first analysis uses at most one
/// extra read, and only when the file changed during the first pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondReadReason {
    /// Images, documents and most archives over 64 MB need to jump around.
    LargeRandomAccess,
    /// Large audio whose index is at the end.
    AudioIndexAtEnd,
    /// ffmpeg opens the file itself.
    Video,
    /// The file changed during the read and was retried once.
    ChangedDuringRead,
    /// Near-duplicate confirmation, previews and patches, done later.
    ReviewLater,
    /// Both copies are hashed again before a permanent deletion.
    PermanentDeleteCheck,
}

/// Coarse type used to decide later work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKindGuess {
    /// Image.
    Image,
    /// Audio.
    Audio,
    /// Video.
    Video,
    /// Text or a document.
    Document,
    /// Archive.
    Archive,
    /// Anything else.
    Other,
}

/// Analysis of one regular file.
#[derive(Debug)]
pub struct Analysis {
    /// SHA-256 of the bytes that were read.
    pub sha256: [u8; 32],
    /// Size in bytes.
    pub size: u64,
    /// First 16 bytes.
    pub header: Vec<u8>,
    /// Entropy in bits per byte times 1000.
    pub entropy_milli: i64,
    /// Compressed size of samples, per 1000.
    pub sample_permille: Option<i64>,
    /// Sniffed MIME type.
    pub mime: Option<String>,
    /// Coarse kind.
    pub kind: FileKindGuess,
    /// TLSH bytes.
    pub raw_hash: Option<Vec<u8>>,
    /// Raw hash status stored in the catalog.
    pub raw_hash_status: RawHashStatus,
    /// Type-specific hash status. PR 13 fills the hashes.
    pub type_hash_status: TypeHashStatus,
    /// Whole file, when it was kept in memory.
    pub bytes: Option<Vec<u8>>,
    /// Holds the memory reservation for [`Analysis::bytes`].
    pub memory: Option<MemoryGuard>,
    /// How many times this analysis opened the file.
    pub read_passes: u32,
    /// Reasons a later step may read the file again.
    pub later_reads: Vec<SecondReadReason>,
    /// Analysis algorithm version.
    pub analysis_version: i64,
}
