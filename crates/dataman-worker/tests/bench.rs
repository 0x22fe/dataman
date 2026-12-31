//! Recorded worker-parallelism benchmark. Ignored in the commit hook.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use dataman_model::{DeviceCapability, DeviceClass};
use dataman_platform::{DeviceInfo, FileSystem, RealFs};
use dataman_worker::{WorkerConfig, WorkerPool};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir() -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "dataman-worker-bench-{}-{}-{n}",
        std::process::id(),
        n
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_with_plan(capabilities: i64, files: usize, size: usize) -> f64 {
    let dir = temp_dir();
    let fs = RealFs::new();
    let mut paths = Vec::new();
    for index in 0..files {
        let mut bytes = vec![0_u8; size];
        for (offset, byte) in bytes.iter_mut().enumerate() {
            *byte = b"The quick brown fox jumps over the lazy dog. "[(index + offset) % 45];
        }
        let path = dir.join(format!("f{index:03}.bin"));
        fs.write_new(&path, &bytes).unwrap();
        paths.push(path);
    }
    let pool = WorkerPool::new(WorkerConfig::default());
    pool.add_device(
        DeviceInfo {
            stable_key: "bench".to_string(),
            label: Some("bench".to_string()),
            class: DeviceClass::Internal,
            fs_type: "ext4".to_string(),
            mount_path: dir.clone(),
            capabilities,
            total_bytes: None,
            free_bytes: None,
        },
        Arc::new(RealFs::new()),
    );
    let started = Instant::now();
    for path in &paths {
        loop {
            match pool.try_submit("bench", path.clone()) {
                Ok(()) => break,
                Err(_) => std::thread::sleep(Duration::from_millis(1)),
            }
        }
    }
    let mut done = 0;
    let mut bytes_read = 0_u64;
    while done < files && started.elapsed() < Duration::from_secs(60) {
        for result in pool.drain_results() {
            done += 1;
            if let Some(analysis) = result.analysis {
                bytes_read += analysis.size;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    pool.shutdown();
    let secs = started.elapsed().as_secs_f64().max(0.000_001);
    bytes_read as f64 / secs / (1024.0 * 1024.0)
}

#[test]
#[ignore = "benchmark; run with --ignored"]
fn record_parallel_reader_speed() {
    let spinning = run_with_plan(DeviceCapability::SPINNING_DISK, 32, 2 * 1024 * 1024);
    let ssd = run_with_plan(DeviceCapability::SOLID_STATE, 32, 2 * 1024 * 1024);
    println!("spinning-disk readers: {spinning:.1} MB/s");
    println!("solid-state readers: {ssd:.1} MB/s");
    assert!(
        spinning > 1.0,
        "spinning analysis slowed to {spinning:.1} MB/s"
    );
    assert!(ssd > 1.0, "SSD analysis slowed to {ssd:.1} MB/s");
}
