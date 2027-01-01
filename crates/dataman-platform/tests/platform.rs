//! Same platform suite on Linux, macOS and Windows.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

#[cfg(windows)]
use dataman_platform::list_processes;
use dataman_platform::{
    DataFolderExclusion, Fault, FaultFs, FaultKind, FileKind, FileReader, FileSystem, FsOp, RealFs,
    RecordedPath, compare_recorded_change, observe_path, path_is_network, pid_is_alive, wait_until,
};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir() -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("dataman-platform-{}-{}-{n}", std::process::id(), n));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn identity_is_stable_and_shared_by_hard_links() {
    let dir = temp_dir();
    let fs = RealFs::new();
    let file = dir.join("a.txt");
    fs.write_new(&file, b"hello").unwrap();
    let first = fs.metadata(&file).unwrap();
    let second = fs.metadata(&file).unwrap();
    assert_eq!(first.file_id, second.file_id);
    assert!(first.file_id.is_some());
    let link = dir.join("b.txt");
    fs.hard_link(&file, &link).unwrap();
    let linked = fs.metadata(&link).unwrap();
    assert_eq!(first.file_id, linked.file_id);
    let other = dir.join("c.txt");
    fs.write_new(&other, b"other").unwrap();
    assert_ne!(first.file_id, fs.metadata(&other).unwrap().file_id);
    assert!(first.allocated.is_some());
    assert_eq!(first.allocated, linked.allocated);
}

#[test]
fn symlink_metadata_does_not_follow() {
    let dir = temp_dir();
    let fs = RealFs::new();
    let target = dir.join("target.txt");
    fs.write_new(&target, b"target").unwrap();
    let link = dir.join("link.txt");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_file(&target, &link).is_err() {
            return;
        }
    }
    let meta = fs.metadata(&link).unwrap();
    assert_eq!(meta.kind, FileKind::Symlink);
    assert_ne!(meta.file_id, fs.metadata(&target).unwrap().file_id);
    assert!(fs.read(&link, None).is_err());
}

#[test]
fn rename_never_overwrites() {
    let dir = temp_dir();
    let fs = RealFs::new();
    let from = dir.join("from.txt");
    let to = dir.join("to.txt");
    fs.write_new(&from, b"from").unwrap();
    fs.write_new(&to, b"to").unwrap();
    let error = fs.rename_noreplace(&from, &to).unwrap_err();
    assert!(matches!(
        error,
        dataman_platform::PlatformError::AlreadyExists { .. }
    ));
    assert_eq!(fs.read(&to, None).unwrap(), b"to");
    assert_eq!(fs.read(&from, None).unwrap(), b"from");
    let dest = dir.join("moved.txt");
    fs.rename_noreplace(&from, &dest).unwrap();
    assert!(fs.metadata(&from).is_err());
    assert_eq!(fs.read(&dest, None).unwrap(), b"from");
}

#[test]
fn trash_and_restore_round_trip() {
    let dir = temp_dir();
    let trash_home = dir.join("trash-home");
    fs::create_dir_all(&trash_home).unwrap();
    let fs = RealFs::with_trash_root(&trash_home);
    let file = dir.join("gone.txt");
    fs.write_new(&file, b"keep-me").unwrap();
    let receipt = fs.trash(&file).unwrap();
    assert!(fs.metadata(&file).is_err());
    let found = fs.find_in_trash(&file, receipt.file_id.as_ref()).unwrap();
    assert!(found.is_some() || receipt.trash_path.is_some());
    fs.restore_from_trash(&receipt).unwrap();
    assert_eq!(fs.read(&file, None).unwrap(), b"keep-me");
}

#[test]
fn data_folder_is_excluded_by_identity_through_a_symlink() {
    let dir = temp_dir();
    let fs = RealFs::new();
    let data = dir.join("dataman-data");
    fs.create_dir(&data).unwrap();
    fs.write_new(&data.join("config.json"), b"{}").unwrap();
    let exclusion = DataFolderExclusion::capture(&fs, &data).unwrap();
    assert!(exclusion.excludes(&fs, &data).unwrap());
    assert!(exclusion.excludes(&fs, &data.join("config.json")).unwrap());
    let outside = dir.join("photos");
    fs.create_dir(&outside).unwrap();
    assert!(!exclusion.excludes(&fs, &outside).unwrap());
    let alias = dir.join("alias");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&data, &alias).unwrap();
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_dir(&data, &alias).is_err() {
            return;
        }
    }
    assert!(
        exclusion.excludes(&fs, &alias).unwrap(),
        "a symlink to the data folder must still be excluded"
    );
}

#[test]
fn local_temp_is_not_a_network_drive() {
    let dir = temp_dir();
    assert!(!path_is_network(&dir).unwrap());
    let devices = RealFs::new().list_devices().unwrap();
    assert!(!devices.is_empty());
    let device = RealFs::new().device_for_path(&dir).unwrap();
    assert!(!device.is_network());
}

#[test]
fn fault_injection_fail_hang_and_crash() {
    let dir = temp_dir();
    let inner = RealFs::new();
    let file = dir.join("f.txt");
    inner.write_new(&file, b"x").unwrap();
    let fs = Arc::new(FaultFs::new(inner));
    fs.push(Fault {
        op: Some(FsOp::Read),
        kind: FaultKind::Fail,
    });
    assert!(fs.read(&file, None).is_err());
    fs.push(Fault {
        op: Some(FsOp::Metadata),
        kind: FaultKind::Crash,
    });
    let crash = fs.metadata(&file).unwrap_err();
    assert!(matches!(
        crash,
        dataman_platform::PlatformError::Injected { kind: "crash", .. }
    ));

    fs.push(Fault {
        op: Some(FsOp::ReadDir),
        kind: FaultKind::Hang,
    });
    let hanging = Arc::clone(&fs);
    let hang_dir = dir.clone();
    let handle = thread::spawn(move || hanging.read_dir(&hang_dir));
    assert!(wait_until(Duration::from_secs(2), || fs.is_hanging()));
    fs.release_hangs();
    handle.join().unwrap().unwrap();
}

#[test]
fn two_hangs_are_counted_until_released() {
    let dir = temp_dir();
    let fs = Arc::new(FaultFs::new(RealFs::new()));
    fs.push(Fault {
        op: Some(FsOp::ReadDir),
        kind: FaultKind::Hang,
    });
    fs.push(Fault {
        op: Some(FsOp::ReadDir),
        kind: FaultKind::Hang,
    });
    let first = Arc::clone(&fs);
    let first_dir = dir.clone();
    let first_handle = thread::spawn(move || first.read_dir(&first_dir));
    assert!(wait_until(Duration::from_secs(2), || fs.hanging_count() == 1));
    let second = Arc::clone(&fs);
    let second_dir = dir.clone();
    let second_handle = thread::spawn(move || second.read_dir(&second_dir));
    assert!(wait_until(Duration::from_secs(2), || fs.hanging_count() == 2));
    fs.release_hangs();
    first_handle.join().unwrap().unwrap();
    second_handle.join().unwrap().unwrap();
    assert_eq!(fs.hanging_count(), 0);
    assert!(!fs.is_hanging());
}

#[test]
fn journal_paths_are_compared_with_the_disk() {
    let dir = temp_dir();
    let fs = RealFs::new();
    let present = dir.join("present.txt");
    fs.write_new(&present, b"abc").unwrap();
    let meta = fs.metadata(&present).unwrap();
    let observation = observe_path(
        &fs,
        &RecordedPath {
            path: present.clone(),
            file_id: meta.file_id.clone(),
            size: Some(meta.size),
            mtime_ns: meta.mtime_ns,
        },
    )
    .unwrap();
    match observation {
        dataman_platform::PathObservation::Present {
            identity_matches,
            size_matches,
            ..
        } => {
            assert_eq!(identity_matches, Some(true));
            assert_eq!(size_matches, Some(true));
        }
        other => panic!("expected present, got {other:?}"),
    }
    let missing = observe_path(
        &fs,
        &RecordedPath {
            path: dir.join("missing.txt"),
            file_id: None,
            size: None,
            mtime_ns: None,
        },
    )
    .unwrap();
    assert!(matches!(
        missing,
        dataman_platform::PathObservation::Missing { .. }
    ));
    let change = compare_recorded_change(
        &fs,
        7,
        Some(&RecordedPath {
            path: present,
            file_id: None,
            size: None,
            mtime_ns: None,
        }),
        Some(&RecordedPath {
            path: dir.join("new.txt"),
            file_id: None,
            size: None,
            mtime_ns: None,
        }),
    )
    .unwrap();
    assert_eq!(change.change_id, 7);
    assert!(matches!(
        change.new,
        Some(dataman_platform::PathObservation::Missing { .. })
    ));
}

#[cfg(windows)]
#[test]
fn windows_recycle_bin_round_trip() {
    let dir = temp_dir();
    let fs = RealFs::new();
    let file = dir.join("recycle-me.txt");
    fs.write_new(&file, b"recycle").unwrap();
    let receipt = fs.trash(&file).unwrap();
    assert!(fs.metadata(&file).is_err());
    let trash_path = receipt
        .trash_path
        .as_ref()
        .expect("recycle path is recoverable");
    assert!(fs.metadata(trash_path).is_ok());
    assert_eq!(fs.read(trash_path, None).unwrap(), b"recycle");
    let found = fs
        .find_in_trash(&file, receipt.file_id.as_ref())
        .unwrap()
        .expect("recycled file is in the Recycle Bin");
    fs.restore_from_trash(&found).unwrap();
    assert_eq!(fs.read(&file, None).unwrap(), b"recycle");
}

#[test]
fn sequential_open_reads_in_blocks() {
    let dir = temp_dir();
    let fs = RealFs::new();
    let file = dir.join("blocks.bin");
    let payload = vec![7_u8; 1500];
    fs.write_new(&file, &payload).unwrap();
    let mut reader = fs.open_read(&file).unwrap();
    let mut first = [0_u8; 1024];
    let n = reader.read(&mut first).unwrap();
    assert_eq!(n, 1024);
    let mut rest = Vec::new();
    loop {
        let mut buf = [0_u8; 256];
        let n = FileReader::read(&mut *reader, &mut buf).unwrap();
        if n == 0 {
            break;
        }
        rest.extend_from_slice(&buf[..n]);
    }
    assert_eq!(rest.len(), 476);
    assert_eq!(fs.read(&file, None).unwrap(), payload);
}

#[test]
fn listing_does_not_follow_symlinks() {
    let dir = temp_dir();
    let fs = RealFs::new();
    fs.write_new(&dir.join("file.txt"), b"z").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.join("file.txt"), dir.join("link.txt")).unwrap();
    let entries = fs.read_dir(&dir).unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry.meta.kind == FileKind::File)
    );
    #[cfg(unix)]
    assert!(
        entries
            .iter()
            .any(|entry| entry.meta.kind == FileKind::Symlink)
    );
}

#[test]
fn pid_is_alive_tracks_this_process_and_a_finished_child() {
    assert!(pid_is_alive(std::process::id()));
    assert!(!pid_is_alive(0));
    let mut child = if cfg!(windows) {
        std::process::Command::new("cmd")
            .args(["/C", "exit", "0"])
            .spawn()
            .unwrap()
    } else {
        std::process::Command::new("true").spawn().unwrap()
    };
    let pid = child.id();
    child.wait().unwrap();
    assert!(!pid_is_alive(pid));
}

#[cfg(windows)]
#[test]
fn list_processes_includes_this_process_and_a_live_child() {
    let current = std::process::id();
    let mut child = std::process::Command::new("cmd")
        .args(["/C", "ping", "-n", "6", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let child_pid = child.id();
    let rows = list_processes();
    let self_row = rows.iter().find(|row| row.pid == current).unwrap();
    let child_row = rows.iter().find(|row| row.pid == child_pid).unwrap();
    assert_eq!(child_row.ppid, current);
    assert_ne!(self_row.start, 0);
    assert_ne!(child_row.start, 0);
    let again = list_processes();
    let again_child = again.iter().find(|row| row.pid == child_pid).unwrap();
    assert_eq!(again_child.start, child_row.start);
    let _ = child.kill();
    child.wait().unwrap();
}
