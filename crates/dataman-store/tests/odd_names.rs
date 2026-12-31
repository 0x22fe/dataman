//! Odd file names round-trip through the filesystem and JSON.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use dataman_model::StoredPath;

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir() -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("dataman-odd-{}-{}-{n}", std::process::id(), n));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn odd_name() -> std::ffi::OsString {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::OsString::from_vec(b"odd-\xFF-name".to_vec())
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&[u16::from(b'o'), 0xD800, u16::from(b'd')])
    }
}

#[test]
fn odd_file_name_round_trips_on_disk_and_in_json() {
    let dir = temp_dir();
    let path = dir.join(odd_name());
    match fs::write(&path, b"payload") {
        Ok(()) => {}
        Err(error) => {
            // APFS rejects some non-UTF-8 names. Conversion is still tested in the model crate.
            eprintln!("skipping filesystem create: {error}");
            return;
        }
    }

    let stored = StoredPath::from_path(&path).unwrap();
    let json = serde_json::to_vec(&stored).unwrap();
    let back: StoredPath = serde_json::from_slice(&json).unwrap();
    assert_eq!(back.as_bytes(), stored.as_bytes());
    let restored = back.to_path_buf().unwrap();
    assert_eq!(restored, path);
    assert_eq!(fs::read(&restored).unwrap(), b"payload");

    let listed: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert!(listed.iter().any(|listed_path| listed_path == &path));
    let from_list = StoredPath::from_path(&listed[0]).unwrap();
    assert_eq!(from_list.to_path_buf().unwrap(), listed[0]);
}
