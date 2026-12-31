//! Stats totals against an independent walk, plus find and history.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dataman_engine::{
    CancelToken, CatalogRequest, FindRequest, HistoryListRequest, HistoryShowRequest, StatsRequest,
    list_history, run_catalog, run_find, run_stats, show_history,
};
use dataman_model::{DeviceClass, OperationSource, RecurseArchives};
use dataman_platform::{FileKind, FileSystem, RealFs};
use dataman_store::{DataDir, Store};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("dataman-stats-{label}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn open_store(dir: &Path) -> Store {
    Store::open(DataDir::open_at(dir).unwrap()).unwrap()
}

fn catalog_request(root: &Path) -> CatalogRequest {
    CatalogRequest {
        roots: vec![root.to_path_buf()],
        exclude_globs: Vec::new(),
        exclude_classes: vec![DeviceClass::Network, DeviceClass::Cloud],
        archives: RecurseArchives::Off,
        metadata_only: false,
        resume: false,
        include_system: true,
        include_application: true,
        source: OperationSource::Cli,
        app_version: "0.1.0".to_string(),
    }
}

fn write_fixture(root: &Path) {
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::create_dir_all(root.join("photos")).unwrap();
    fs::write(root.join("docs").join("a.txt"), b"alpha-bytes").unwrap();
    fs::write(root.join("docs").join("b.txt"), b"bravo").unwrap();
    fs::write(root.join("photos").join("c.txt"), b"charlie-data").unwrap();
    fs::write(root.join("readme.txt"), b"root").unwrap();
    fs::write(root.join("copy-a.txt"), b"alpha-bytes").unwrap();
    fs::write(root.join("id_rsa"), b"-----BEGIN KEY-----").unwrap();
    let original = root.join("docs").join("a.txt");
    let link = root.join("docs").join("a-link.txt");
    fs::hard_link(&original, &link).unwrap();
}

struct Independent {
    files: i64,
    bytes: i64,
    allocated: i64,
}

fn count_independently(root: &Path) -> Independent {
    let fs = RealFs::new();
    let mut files = 0_i64;
    let mut bytes = 0_i64;
    let mut allocated = 0_i64;
    let mut seen = HashSet::new();
    walk(root, &fs, &mut files, &mut bytes, &mut allocated, &mut seen);
    Independent {
        files,
        bytes,
        allocated,
    }
}

fn walk(
    path: &Path,
    fs: &RealFs,
    files: &mut i64,
    bytes: &mut i64,
    allocated: &mut i64,
    seen: &mut HashSet<Vec<u8>>,
) {
    let meta = fs.metadata(path).unwrap();
    match meta.kind {
        FileKind::Directory => {
            for child in fs.read_dir(path).unwrap() {
                walk(&child.path, fs, files, bytes, allocated, seen);
            }
        }
        FileKind::File => {
            *files += 1;
            *bytes += i64::try_from(meta.size).unwrap();
            let key = meta
                .file_id
                .as_ref()
                .map(|id| id.as_bytes().to_vec())
                .unwrap_or_else(|| path.display().to_string().into_bytes());
            if seen.insert(key) {
                *allocated += i64::try_from(meta.allocated.unwrap_or(meta.size)).unwrap();
            }
        }
        FileKind::Symlink | FileKind::Other => {}
    }
}

#[test]
fn stats_match_independently_counted_totals() {
    let data = temp_dir("match-data");
    let tree = temp_dir("match-tree");
    write_fixture(&tree);
    let store = open_store(&data);
    run_catalog(
        &store,
        Arc::new(RealFs::new()),
        catalog_request(&tree),
        &CancelToken::new(),
    )
    .unwrap();
    let report = run_stats(
        &store,
        StatsRequest {
            paths: vec![tree.clone()],
            by: None,
            top: 10,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    let independent = count_independently(&tree);
    assert_eq!(report.files, independent.files);
    assert_eq!(report.bytes, independent.bytes);
    assert_eq!(report.allocated, independent.allocated);
    assert!(report.compression_is_estimate);
    assert!(report.duplicate_savings_bytes > 0);
    assert_eq!(report.near_duplicate_savings_bytes, 0);
    let journal = store.journal().reader().unwrap();
    assert!(journal.operation_count().unwrap() >= 2);
}

#[test]
fn find_filters_query_mime_size_and_sensitive() {
    let data = temp_dir("find-data");
    let tree = temp_dir("find-tree");
    write_fixture(&tree);
    let store = open_store(&data);
    run_catalog(
        &store,
        Arc::new(RealFs::new()),
        catalog_request(&tree),
        &CancelToken::new(),
    )
    .unwrap();
    let by_name = run_find(
        &store,
        FindRequest {
            query: Some("readme".to_string()),
            mime: None,
            larger_than: None,
            sensitive: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    assert_eq!(by_name.matches.len(), 1);
    let large = run_find(
        &store,
        FindRequest {
            query: None,
            mime: None,
            larger_than: Some(8),
            sensitive: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    assert!(large.matches.iter().all(|item| item.size > 8));
    let sensitive = run_find(
        &store,
        FindRequest {
            query: None,
            mime: None,
            larger_than: None,
            sensitive: true,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    assert!(
        sensitive
            .matches
            .iter()
            .any(|item| item.path.ends_with("id_rsa"))
    );
}

#[test]
fn history_hides_read_only_unless_all() {
    let data = temp_dir("hist-data");
    let tree = temp_dir("hist-tree");
    write_fixture(&tree);
    let store = open_store(&data);
    run_catalog(
        &store,
        Arc::new(RealFs::new()),
        catalog_request(&tree),
        &CancelToken::new(),
    )
    .unwrap();
    run_stats(
        &store,
        StatsRequest {
            paths: Vec::new(),
            by: None,
            top: 5,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    let hidden = list_history(
        &store,
        HistoryListRequest {
            all: false,
            command: None,
            path: None,
            since_ms: None,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    assert!(hidden.operations.is_empty());
    let shown = list_history(
        &store,
        HistoryListRequest {
            all: true,
            command: Some("stats".to_string()),
            path: None,
            since_ms: None,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    assert_eq!(shown.operations.len(), 1);
    let detail = show_history(
        &store,
        HistoryShowRequest {
            id: shown.operations[0].id,
            files: true,
            failed: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    assert_eq!(detail.command, "stats");
}
