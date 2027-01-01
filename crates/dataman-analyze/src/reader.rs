//! Single-pass reader. One open, 1 MB blocks, cancel between blocks.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dataman_model::TypeHashStatus;
use dataman_platform::{FileKind, FileSystem};

use crate::budget::MemoryBudget;
use crate::cancel::CancelToken;
use crate::error::AnalyzeError;
use crate::hash::PassState;
use crate::result::{Analysis, FileKindGuess, SecondReadReason};
use crate::sniff::sniff_mime;

/// Bytes in one read block.
pub const BLOCK_SIZE: usize = 1024 * 1024;

/// Files up to this size stay in memory when the budget allows it.
pub const KEEP_IN_MEMORY_BYTES: u64 = 64 * 1024 * 1024;

/// TLSH covers only this prefix.
pub const RAW_HASH_LIMIT_BYTES: u64 = 16 * 1024 * 1024;

/// Algorithm version stored with each content row.
pub const ANALYSIS_VERSION: i64 = 1;

/// Counts how many times files were opened for reading.
#[derive(Debug, Clone, Default)]
pub struct ReadCounter {
    opens: Arc<AtomicU64>,
}

impl ReadCounter {
    /// Create a counter at zero.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one open.
    pub fn record_open(&self) {
        self.opens.fetch_add(1, Ordering::SeqCst);
    }

    /// Number of opens recorded.
    #[must_use]
    pub fn opens(&self) -> u64 {
        self.opens.load(Ordering::SeqCst)
    }
}

/// Analyze `path` with one retry when the file changes during the read.
///
/// # Errors
///
/// Returns [`AnalyzeError`] when the file cannot be read, changes twice, or
/// the caller cancels.
pub fn analyze_file_with_retry(
    fs: &dyn FileSystem,
    path: &Path,
    budget: &MemoryBudget,
    cancel: &CancelToken,
    counter: Option<&ReadCounter>,
) -> Result<Analysis, AnalyzeError> {
    match analyze_file(fs, path, budget, cancel, counter) {
        Err(AnalyzeError::Changed { .. }) => {
            let mut analysis = analyze_file(fs, path, budget, cancel, counter)?;
            analysis.read_passes = analysis.read_passes.saturating_add(1);
            analysis
                .later_reads
                .push(SecondReadReason::ChangedDuringRead);
            Ok(analysis)
        }
        other => other,
    }
}

/// Analyze `path` in a single read pass.
///
/// # Errors
///
/// Returns [`AnalyzeError`] when the file cannot be read, changes during the
/// read, or the caller cancels.
pub fn analyze_file(
    fs: &dyn FileSystem,
    path: &Path,
    budget: &MemoryBudget,
    cancel: &CancelToken,
    counter: Option<&ReadCounter>,
) -> Result<Analysis, AnalyzeError> {
    if cancel.is_cancelled() {
        return Err(AnalyzeError::Cancelled {
            path: path.to_path_buf(),
        });
    }
    let before = fs.metadata(path)?;
    if before.kind != FileKind::File {
        return Err(AnalyzeError::NotAFile {
            path: path.to_path_buf(),
        });
    }
    if before.cloud_placeholder {
        return Err(dataman_platform::PlatformError::CloudPlaceholder {
            path: path.to_path_buf(),
        }
        .into());
    }

    if let Some(counter) = counter {
        counter.record_open();
    }
    let mut reader = fs.open_read(path)?;
    let keep_limit = if before.size <= KEEP_IN_MEMORY_BYTES {
        before.size
    } else {
        0
    };
    let memory = if keep_limit > 0 {
        budget.try_acquire(keep_limit.max(1))
    } else {
        None
    };
    let mut state = PassState::new(if memory.is_some() { keep_limit } else { 0 });
    let mut buf = vec![0_u8; BLOCK_SIZE];
    loop {
        if cancel.is_cancelled() {
            return Err(AnalyzeError::Cancelled {
                path: path.to_path_buf(),
            });
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        state.update(&buf[..n]);
    }

    let after = fs.metadata(path)?;
    if before.size != after.size
        || before.mtime_ns != after.mtime_ns
        || before.file_id != after.file_id
    {
        return Err(AnalyzeError::Changed {
            path: path.to_path_buf(),
        });
    }

    let mime = sniff_mime(state.sniff_bytes());
    let kind = classify(mime.as_deref());
    let finished = state.finish(mime.as_deref());
    if finished.size != after.size {
        return Err(AnalyzeError::Changed {
            path: path.to_path_buf(),
        });
    }

    let mut later_reads = Vec::new();
    let type_hash_status = type_status(
        kind,
        finished.size,
        finished.kept.is_some(),
        &mut later_reads,
    );

    Ok(Analysis {
        sha256: finished.sha256,
        size: finished.size,
        header: finished.header,
        entropy_milli: finished.entropy_milli,
        sample_permille: finished.sample_permille,
        mime,
        kind,
        raw_hash: finished.raw_hash,
        raw_hash_status: finished.raw_hash_status,
        type_hash_status,
        bytes: finished.kept,
        memory,
        read_passes: 1,
        later_reads,
        analysis_version: ANALYSIS_VERSION,
    })
}

/// Coarse kind from a MIME type.
#[must_use]
pub fn classify_mime(mime: Option<&str>) -> FileKindGuess {
    classify(mime)
}

fn classify(mime: Option<&str>) -> FileKindGuess {
    let Some(mime) = mime else {
        return FileKindGuess::Other;
    };
    if mime.starts_with("image/") {
        FileKindGuess::Image
    } else if mime.starts_with("audio/") {
        FileKindGuess::Audio
    } else if mime.starts_with("video/") {
        FileKindGuess::Video
    } else if mime.starts_with("text/")
        || mime.contains("document")
        || mime.contains("msword")
        || mime.contains("officedocument")
        || mime == "application/pdf"
        || mime == "application/rtf"
    {
        FileKindGuess::Document
    } else if mime.contains("zip")
        || mime.contains("tar")
        || mime.contains("gzip")
        || mime.contains("7z")
        || mime.contains("rar")
        || mime.contains("iso")
    {
        FileKindGuess::Archive
    } else {
        FileKindGuess::Other
    }
}

fn type_status(
    kind: FileKindGuess,
    size: u64,
    kept: bool,
    later_reads: &mut Vec<SecondReadReason>,
) -> TypeHashStatus {
    match kind {
        FileKindGuess::Video => {
            later_reads.push(SecondReadReason::Video);
            TypeHashStatus::Pending
        }
        FileKindGuess::Image | FileKindGuess::Document | FileKindGuess::Archive
            if size > KEEP_IN_MEMORY_BYTES || !kept =>
        {
            later_reads.push(SecondReadReason::LargeRandomAccess);
            TypeHashStatus::TooLarge
        }
        FileKindGuess::Audio if size > KEEP_IN_MEMORY_BYTES || !kept => {
            later_reads.push(SecondReadReason::AudioIndexAtEnd);
            TypeHashStatus::TooLarge
        }
        FileKindGuess::Image | FileKindGuess::Audio | FileKindGuess::Document => {
            TypeHashStatus::Pending
        }
        FileKindGuess::Archive | FileKindGuess::Other => TypeHashStatus::NotNeeded,
    }
}
