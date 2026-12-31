//! Hung devices, cancellation, bounded queues and reader plans.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use dataman_model::{DeviceCapability, DeviceClass};
use dataman_platform::{
    DeviceInfo, Fault, FaultFs, FaultKind, FileSystem, FsOp, RealFs, wait_until,
};
use dataman_worker::{ReaderPlan, StuckChoice, SubmitError, WorkerConfig, WorkerPool, reader_plan};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir() -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("dataman-worker-{}-{}-{n}", std::process::id(), n));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn device(key: &str, class: DeviceClass, capabilities: i64) -> DeviceInfo {
    DeviceInfo {
        stable_key: key.to_string(),
        label: Some(key.to_string()),
        class,
        fs_type: "ext4".to_string(),
        mount_path: PathBuf::from("/"),
        capabilities,
        total_bytes: None,
        free_bytes: None,
    }
}

fn short_config() -> WorkerConfig {
    WorkerConfig {
        memory_limit_bytes: 16 * 1024 * 1024,
        stuck_read: Duration::from_millis(400),
        wait_notice: Duration::from_millis(80),
        stuck_prompt: Duration::from_millis(160),
        queue_limit: 8,
        max_stuck_workers: 4,
    }
}

fn write_file(dir: &std::path::Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    RealFs::new().write_new(&path, bytes).unwrap();
    path
}

#[test]
fn reader_plan_follows_the_device_table() {
    let spinning = device(
        "hdd",
        DeviceClass::Internal,
        DeviceCapability::SPINNING_DISK,
    );
    assert_eq!(reader_plan(&spinning), ReaderPlan::Spinning { readers: 1 });
    let ssd = device("ssd", DeviceClass::Internal, DeviceCapability::SOLID_STATE);
    match reader_plan(&ssd) {
        ReaderPlan::SolidState { readers } => assert!((1..=8).contains(&readers)),
        other => panic!("expected SSD plan, got {other:?}"),
    }
    let network = device("nas", DeviceClass::Network, 0);
    assert_eq!(reader_plan(&network), ReaderPlan::Network { readers: 2 });
    let unknown = device("unk", DeviceClass::Internal, 0);
    assert_eq!(
        reader_plan(&unknown),
        ReaderPlan::Unknown { start: 2, max: 8 }
    );
}

#[test]
fn hung_device_does_not_block_another_device() {
    let dir = temp_dir();
    let hung_dir = dir.join("hung");
    let fast_dir = dir.join("fast");
    fs::create_dir_all(&hung_dir).unwrap();
    fs::create_dir_all(&fast_dir).unwrap();
    let hung_file = write_file(&hung_dir, "stuck.bin", b"stuck-bytes-xxxxxxxxxxxx");
    let fast_file = write_file(&fast_dir, "ok.txt", b"fast-bytes-yyyyyyyyyyyyyyyy");

    let hung_fs = Arc::new(FaultFs::new(RealFs::new()));
    hung_fs.push(Fault {
        op: Some(FsOp::OpenRead),
        kind: FaultKind::Hang,
    });
    let pool = WorkerPool::new(short_config());
    pool.add_device(device("hung", DeviceClass::Network, 0), hung_fs.clone());
    pool.add_device(
        device("fast", DeviceClass::Internal, DeviceCapability::SOLID_STATE),
        Arc::new(RealFs::new()),
    );
    pool.try_submit("hung", hung_file).unwrap();
    assert!(wait_until(Duration::from_secs(2), || hung_fs.is_hanging()));
    pool.try_submit("fast", fast_file).unwrap();

    let started = Instant::now();
    let mut fast_done = false;
    while started.elapsed() < Duration::from_secs(3) {
        for result in pool.drain_results() {
            if result.device == "fast" {
                assert!(result.analysis.is_some(), "{result:?}");
                fast_done = true;
            }
        }
        if fast_done {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        fast_done,
        "the healthy device must finish while the other hangs"
    );
    assert!(
        wait_until(Duration::from_secs(2), || !pool
            .progress()
            .waiting
            .is_empty()),
        "a stuck read must show up as waiting"
    );

    let shutdown_started = Instant::now();
    pool.shutdown();
    assert!(
        shutdown_started.elapsed() < Duration::from_secs(2),
        "quitting must not wait for a stuck read"
    );
    hung_fs.release_hangs();
}

#[test]
fn stuck_read_times_out_and_replaces_the_worker() {
    let dir = temp_dir();
    let hung_file = write_file(&dir, "stuck.bin", b"stuck-timeout-bytes-zzzz");
    let later = write_file(&dir, "later.txt", b"later-bytes-aaaaaaaaaaaa");
    let hung_fs = Arc::new(FaultFs::new(RealFs::new()));
    hung_fs.push(Fault {
        op: Some(FsOp::OpenRead),
        kind: FaultKind::Hang,
    });
    let pool = WorkerPool::new(short_config());
    pool.add_device(device("nas", DeviceClass::Network, 0), hung_fs.clone());
    pool.try_submit("nas", hung_file).unwrap();
    assert!(wait_until(Duration::from_secs(2), || hung_fs.is_hanging()));
    pool.try_submit("nas", later).unwrap();

    let started = Instant::now();
    let mut timed_out = false;
    let mut later_done = false;
    while started.elapsed() < Duration::from_secs(3) {
        for result in pool.drain_results() {
            if result.timed_out {
                timed_out = true;
            }
            if result.analysis.is_some() {
                later_done = true;
            }
        }
        if timed_out && later_done {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    hung_fs.release_hangs();
    pool.shutdown();
    assert!(timed_out, "the stuck file must be recorded as timed out");
    assert!(later_done, "a replacement worker must continue the queue");
}

#[test]
fn full_queue_returns_busy_without_waiting() {
    let dir = temp_dir();
    let hung_fs = Arc::new(FaultFs::new(RealFs::new()));
    // Network devices start two readers. Hang every OpenRead so neither
    // reader can drain the queue while the test fills it.
    hung_fs.push(Fault {
        op: Some(FsOp::OpenRead),
        kind: FaultKind::Hang,
    });
    hung_fs.push(Fault {
        op: Some(FsOp::OpenRead),
        kind: FaultKind::Hang,
    });
    let mut config = short_config();
    config.queue_limit = 1;
    config.stuck_read = Duration::from_secs(30);
    let pool = WorkerPool::new(config);
    pool.add_device(device("nas", DeviceClass::Network, 0), hung_fs.clone());
    let first = write_file(&dir, "a.bin", b"aaaaaaaaaaaaaaaaaaaa");
    pool.try_submit("nas", first).unwrap();
    assert!(wait_until(Duration::from_secs(2), || hung_fs
        .hanging_count()
        >= 1));
    let second = write_file(&dir, "b.bin", b"bbbbbbbbbbbbbbbbbbbb");
    pool.try_submit("nas", second).unwrap();
    assert!(wait_until(Duration::from_secs(2), || hung_fs
        .hanging_count()
        >= 2));
    // Both readers are hung and the queue is empty. The next submit fills
    // queue_limit 1; the one after that must report busy without waiting.
    let fill = write_file(&dir, "fill.bin", b"cccccccccccccccccccc");
    assert_eq!(pool.try_submit("nas", fill), Ok(()));
    let overflow = write_file(&dir, "overflow.bin", b"dddddddddddddddddddd");
    let started = Instant::now();
    let busy = pool.try_submit("nas", overflow);
    let waited = started.elapsed();
    hung_fs.release_hangs();
    pool.shutdown();
    assert_eq!(
        busy,
        Err(SubmitError::Busy),
        "a full queue must report busy instead of blocking"
    );
    assert!(
        waited < Duration::from_millis(200),
        "try_submit must not wait on a full queue, waited {waited:?}"
    );
}

#[test]
fn cancel_is_acknowledged_at_once() {
    let pool = WorkerPool::new(short_config());
    let started = Instant::now();
    pool.cancel();
    assert!(started.elapsed() < Duration::from_millis(100));
    assert!(pool.progress().cancelled);
    pool.shutdown();
}

#[test]
fn skip_device_marks_it_unavailable() {
    let dir = temp_dir();
    let hung_fs = Arc::new(FaultFs::new(RealFs::new()));
    hung_fs.push(Fault {
        op: Some(FsOp::OpenRead),
        kind: FaultKind::Hang,
    });
    let mut config = short_config();
    config.stuck_read = Duration::from_secs(30);
    let pool = WorkerPool::new(config);
    pool.add_device(device("nas", DeviceClass::Network, 0), hung_fs.clone());
    let path = write_file(&dir, "stuck.bin", b"cccccccccccccccccccc");
    pool.try_submit("nas", path).unwrap();
    assert!(wait_until(Duration::from_secs(2), || hung_fs.is_hanging()));
    pool.decide_stuck("nas", StuckChoice::SkipDevice);
    let extra = write_file(&dir, "more.bin", b"dddddddddddddddddddd");
    let error = pool.try_submit("nas", extra).unwrap_err();
    hung_fs.release_hangs();
    pool.shutdown();
    assert!(matches!(error, SubmitError::Unavailable(_)));
}
