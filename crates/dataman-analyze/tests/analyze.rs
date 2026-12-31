//! Single-pass analysis, cancellation, read counts and the listed second reads.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use dataman_analyze::{
    CancelToken, KEEP_IN_MEMORY_BYTES, MemoryBudget, RAW_HASH_LIMIT_BYTES, ReadCounter,
    SecondReadReason, analyze_file, analyze_file_with_retry,
};
use dataman_model::{RawHashStatus, TypeHashStatus};
use dataman_platform::{FileSystem, RealFs};
use sha2::{Digest, Sha256};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir() -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("dataman-analyze-{}-{}-{n}", std::process::id(), n));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_file(dir: &std::path::Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    RealFs::new().write_new(&path, bytes).unwrap();
    path
}

#[test]
fn one_pass_matches_sha256_and_keeps_small_files() {
    let dir = temp_dir();
    let payload = b"hello dataman analysis payload with enough bytes for a hash........";
    let path = write_file(&dir, "note.txt", payload);
    let counter = ReadCounter::new();
    let analysis = analyze_file(
        &RealFs::new(),
        &path,
        &MemoryBudget::default(),
        &CancelToken::new(),
        Some(&counter),
    )
    .unwrap();
    let expected: [u8; 32] = Sha256::digest(payload).into();
    assert_eq!(analysis.sha256, expected);
    assert_eq!(analysis.size, payload.len() as u64);
    assert_eq!(&analysis.header, &payload[..16]);
    assert_eq!(analysis.read_passes, 1);
    assert_eq!(counter.opens(), 1);
    assert_eq!(analysis.bytes.as_deref(), Some(payload.as_slice()));
    assert!(analysis.sample_permille.is_some());
}

#[test]
fn empty_file_is_hashed_without_a_raw_similarity_hash() {
    let dir = temp_dir();
    let path = write_file(&dir, "empty", b"");
    let analysis = analyze_file(
        &RealFs::new(),
        &path,
        &MemoryBudget::default(),
        &CancelToken::new(),
        None,
    )
    .unwrap();
    assert_eq!(analysis.size, 0);
    assert_eq!(analysis.raw_hash_status, RawHashStatus::TooSmall);
}

#[test]
fn compressed_data_skips_the_raw_similarity_hash() {
    let dir = temp_dir();
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0];
    jpeg.extend(std::iter::repeat_n(0_u8, 200));
    let path = write_file(&dir, "photo.jpg", &jpeg);
    let analysis = analyze_file(
        &RealFs::new(),
        &path,
        &MemoryBudget::default(),
        &CancelToken::new(),
        None,
    )
    .unwrap();
    assert_eq!(analysis.mime.as_deref(), Some("image/jpeg"));
    assert_eq!(analysis.raw_hash_status, RawHashStatus::Skipped);
    assert_eq!(analysis.type_hash_status, TypeHashStatus::Pending);
}

#[test]
fn raw_hash_covers_only_the_first_16_mb() {
    let dir = temp_dir();
    let size = (RAW_HASH_LIMIT_BYTES as usize) + 4096;
    let mut payload = vec![0_u8; size];
    for (index, byte) in payload.iter_mut().enumerate() {
        *byte = b"The quick brown fox jumps over the lazy dog. "[index % 45];
    }
    let path = write_file(&dir, "large.bin", &payload);
    let analysis = analyze_file(
        &RealFs::new(),
        &path,
        &MemoryBudget::new(KEEP_IN_MEMORY_BYTES * 2),
        &CancelToken::new(),
        None,
    )
    .unwrap();
    assert_eq!(analysis.size, size as u64);
    assert_eq!(analysis.raw_hash_status, RawHashStatus::First16MbOnly);
}

#[test]
fn cancel_stops_before_the_next_block() {
    let dir = temp_dir();
    let path = write_file(&dir, "cancel.bin", &vec![3_u8; 3 * 1024 * 1024]);
    let cancel = CancelToken::new();
    cancel.cancel();
    let error = analyze_file(
        &RealFs::new(),
        &path,
        &MemoryBudget::default(),
        &cancel,
        None,
    )
    .unwrap_err();
    assert!(matches!(
        error,
        dataman_analyze::AnalyzeError::Cancelled { .. }
    ));
}

#[test]
fn video_is_listed_as_needing_a_later_read() {
    let dir = temp_dir();
    // Minimal ftyp box so infer reports video/mp4.
    let mut mp4 = vec![0, 0, 0, 24];
    mp4.extend_from_slice(b"ftypisom");
    mp4.extend_from_slice(&[0; 64]);
    let path = write_file(&dir, "clip.mp4", &mp4);
    let analysis = analyze_file(
        &RealFs::new(),
        &path,
        &MemoryBudget::default(),
        &CancelToken::new(),
        None,
    )
    .unwrap();
    assert!(analysis.later_reads.contains(&SecondReadReason::Video));
}

#[test]
fn symlink_is_not_analyzed() {
    let dir = temp_dir();
    let target = write_file(&dir, "target.txt", b"abc");
    let link = dir.join("link.txt");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_file(&target, &link).is_err() {
            return;
        }
    }
    let error = analyze_file(
        &RealFs::new(),
        &link,
        &MemoryBudget::default(),
        &CancelToken::new(),
        None,
    )
    .unwrap_err();
    assert!(matches!(
        error,
        dataman_analyze::AnalyzeError::NotAFile { .. }
    ));
}

#[test]
fn memory_budget_refuses_to_keep_bytes_when_full() {
    let dir = temp_dir();
    let path = write_file(&dir, "kept.txt", b"abcdefghijklmnopqrstuvwxyz0123456789");
    let budget = MemoryBudget::new(8);
    let analysis = analyze_file(&RealFs::new(), &path, &budget, &CancelToken::new(), None).unwrap();
    assert!(analysis.bytes.is_none());
}

#[test]
fn retry_helper_reports_a_stable_file_once() {
    let dir = temp_dir();
    let path = write_file(&dir, "stable.txt", b"stable-bytes-for-retry-check-xxxx");
    let counter = ReadCounter::new();
    let analysis = analyze_file_with_retry(
        &RealFs::new(),
        &path,
        &MemoryBudget::default(),
        &CancelToken::new(),
        Some(&counter),
    )
    .unwrap();
    assert_eq!(counter.opens(), 1);
    assert_eq!(analysis.read_passes, 1);
}

#[test]
fn cancel_during_a_large_read_returns_quickly() {
    let dir = temp_dir();
    let path = write_file(&dir, "big.bin", &vec![9_u8; 8 * 1024 * 1024]);
    let cancel = CancelToken::new();
    let cancel_flag = cancel.clone();
    let handle = thread::spawn(move || {
        thread::sleep(Duration::from_millis(5));
        cancel_flag.cancel();
    });
    let started = std::time::Instant::now();
    let result = analyze_file(
        &RealFs::new(),
        &path,
        &MemoryBudget::default(),
        &cancel,
        None,
    );
    handle.join().unwrap();
    // Either the read finished first on a fast disk, or cancel won. Both are
    // valid; cancel must not hang.
    assert!(started.elapsed() < Duration::from_secs(5));
    if let Err(error) = result {
        assert!(matches!(
            error,
            dataman_analyze::AnalyzeError::Cancelled { .. }
        ));
    }
}
