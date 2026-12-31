//! Recorded analysis benchmarks. Ignored in the commit hook; CI runs them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use dataman_analyze::{CancelToken, MemoryBudget, analyze_file};
use dataman_platform::{FileSystem, RealFs};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir() -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("dataman-bench-{}-{}-{n}", std::process::id(), n));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn fill(dir: &std::path::Path, files: usize, size: usize) -> Vec<PathBuf> {
    let fs = RealFs::new();
    let mut paths = Vec::new();
    for index in 0..files {
        let mut bytes = vec![0_u8; size];
        for (offset, byte) in bytes.iter_mut().enumerate() {
            *byte = ((index + offset) % 251) as u8;
        }
        let path = dir.join(format!("f{index:03}.bin"));
        fs.write_new(&path, &bytes).unwrap();
        paths.push(path);
    }
    paths
}

fn analyze_all(paths: &[PathBuf]) -> (u64, f64) {
    let fs = RealFs::new();
    let budget = MemoryBudget::default();
    let cancel = CancelToken::new();
    let started = Instant::now();
    let mut bytes = 0_u64;
    for path in paths {
        let analysis = analyze_file(&fs, path, &budget, &cancel, None).unwrap();
        bytes += analysis.size;
    }
    let secs = started.elapsed().as_secs_f64().max(0.000_001);
    (bytes, bytes as f64 / secs / (1024.0 * 1024.0))
}

#[test]
#[ignore = "benchmark; run with --ignored"]
fn record_single_pass_speed() {
    let dir = temp_dir();
    let paths = fill(&dir, 64, 2 * 1024 * 1024);
    let (bytes, mb_s) = analyze_all(&paths);
    println!(
        "single-pass analysis: {bytes} bytes, {mb_s:.1} MB/s, {} files",
        paths.len()
    );
    // A large slowdown, not a machine-specific target. Debug CI disks vary.
    assert!(
        mb_s > 1.0,
        "analysis slowed down to {mb_s:.1} MB/s, below the 1 MB/s floor"
    );
}
