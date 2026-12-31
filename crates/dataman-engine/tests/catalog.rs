//! Catalog listing, resume, cloud placeholders, links and data-folder exclusion.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use dataman_engine::{CancelToken, CatalogRequest, EngineError, run_catalog};
use dataman_model::{DeviceClass, OperationSource, RecurseArchives};
use dataman_platform::{
    DeviceInfo, DirEntry, FileMeta, FileReader, FileSystem, PlatformError, RealFs, TrashReceipt,
};
use dataman_store::{DataDir, Store};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("dataman-engine-{label}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn open_store(dir: &Path) -> Store {
    Store::open(DataDir::open_at(dir).unwrap()).unwrap()
}

fn request(root: &Path) -> CatalogRequest {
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

fn write_tree(root: &Path) {
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::create_dir_all(root.join("photos")).unwrap();
    fs::write(root.join("docs").join("a.txt"), b"alpha").unwrap();
    fs::write(root.join("docs").join("b.txt"), b"bravo").unwrap();
    fs::write(root.join("photos").join("c.txt"), b"charlie").unwrap();
    fs::write(root.join("readme.txt"), b"root").unwrap();
}

fn snapshot(store: &Store) -> dataman_store::CatalogSnapshot {
    store
        .catalog()
        .unwrap()
        .reader()
        .unwrap()
        .snapshot()
        .unwrap()
}

#[test]
fn catalog_records_files_and_hashes() {
    let data = temp_dir("basic-data");
    let tree = temp_dir("basic-tree");
    write_tree(&tree);
    let store = open_store(&data);
    let report = run_catalog(
        &store,
        Arc::new(RealFs::new()),
        request(&tree),
        &CancelToken::new(),
    )
    .unwrap();
    assert!(report.files_seen >= 4);
    assert!(report.bytes_hashed > 0);
    let snap = snapshot(&store);
    assert!(
        snap.files
            .iter()
            .any(|file| file.path.ends_with("a.txt") && file.sha256.is_some())
    );
    let journal = store.journal().reader().unwrap();
    assert_eq!(journal.operation_count().unwrap(), 1);
}

#[test]
fn unchanged_files_are_not_read_again() {
    let data = temp_dir("skip-data");
    let tree = temp_dir("skip-tree");
    write_tree(&tree);
    let store = open_store(&data);
    let first = run_catalog(
        &store,
        Arc::new(RealFs::new()),
        request(&tree),
        &CancelToken::new(),
    )
    .unwrap();
    let second = run_catalog(
        &store,
        Arc::new(RealFs::new()),
        request(&tree),
        &CancelToken::new(),
    )
    .unwrap();
    assert_eq!(first.files_seen, second.files_seen);
    assert_eq!(second.bytes_hashed, 0);
}

#[test]
fn cancelled_scan_resumes_to_the_same_result() {
    let tree = temp_dir("resume-tree");
    for index in 0..12 {
        let folder = tree.join(format!("d{index}"));
        fs::create_dir_all(&folder).unwrap();
        for file in 0..8 {
            fs::write(
                folder.join(format!("f{file}.txt")),
                format!("{index}-{file}"),
            )
            .unwrap();
        }
    }

    let full_data = temp_dir("resume-full");
    let full_store = open_store(&full_data);
    run_catalog(
        &full_store,
        Arc::new(RealFs::new()),
        request(&tree),
        &CancelToken::new(),
    )
    .unwrap();
    let expected = snapshot(&full_store);

    let data = temp_dir("resume-data");
    let store = open_store(&data);
    let cancel = CancelToken::new();
    let fs = Arc::new(CancelAfter {
        inner: RealFs::new(),
        remaining: AtomicUsize::new(3),
        cancel: cancel.clone(),
    });
    let interrupted = run_catalog(&store, fs, request(&tree), &cancel);
    assert!(matches!(interrupted, Err(EngineError::Interrupted)));

    let mut resume = request(&tree);
    resume.resume = true;
    run_catalog(&store, Arc::new(RealFs::new()), resume, &CancelToken::new()).unwrap();
    let got = snapshot(&store);
    assert_eq!(got.files.len(), expected.files.len());
    let got_hashes: Vec<_> = got
        .files
        .iter()
        .map(|file| (file.path.clone(), file.sha256.clone(), file.size))
        .collect();
    let expected_hashes: Vec<_> = expected
        .files
        .iter()
        .map(|file| (file.path.clone(), file.sha256.clone(), file.size))
        .collect();
    assert_eq!(got_hashes, expected_hashes);
}

#[test]
fn cloud_placeholder_is_never_read() {
    let data = temp_dir("cloud-data");
    let tree = temp_dir("cloud-tree");
    fs::write(tree.join("local.txt"), b"local").unwrap();
    let cloud = tree.join("online.txt");
    fs::write(&cloud, b"secret-bytes-that-must-not-be-read").unwrap();
    let store = open_store(&data);
    let reads = Arc::new(AtomicU64::new(0));
    let fs = Arc::new(CloudFs {
        inner: RealFs::new(),
        placeholder: cloud.clone(),
        reads: Arc::clone(&reads),
    });
    run_catalog(&store, fs, request(&tree), &CancelToken::new()).unwrap();
    assert_eq!(reads.load(Ordering::SeqCst), 0, "cloud file was opened");
    let snap = snapshot(&store);
    let online = snap
        .files
        .iter()
        .find(|file| file.path.ends_with("online.txt"))
        .expect("placeholder is cataloged");
    assert!(online.sha256.is_none());
    assert_ne!(online.flags & (1 << 3), 0);
    let local = snap
        .files
        .iter()
        .find(|file| file.path.ends_with("local.txt"))
        .expect("local file is cataloged");
    assert!(local.sha256.is_some());
}

#[test]
fn symlink_is_recorded_and_not_followed() {
    let data = temp_dir("link-data");
    let tree = temp_dir("link-tree");
    let outside = temp_dir("link-outside");
    fs::write(outside.join("hidden.txt"), b"nope").unwrap();
    fs::write(tree.join("keep.txt"), b"keep").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, tree.join("jump")).unwrap();
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_dir(&outside, tree.join("jump")).is_err() {
            return;
        }
    }
    let store = open_store(&data);
    run_catalog(
        &store,
        Arc::new(RealFs::new()),
        request(&tree),
        &CancelToken::new(),
    )
    .unwrap();
    let snap = snapshot(&store);
    assert!(
        snap.files
            .iter()
            .any(|file| file.path.ends_with("keep.txt"))
    );
    assert!(
        snap.files
            .iter()
            .all(|file| !file.path.ends_with("hidden.txt"))
    );
    assert!(
        snap.files
            .iter()
            .any(|file| file.path.ends_with("jump") && file.kind == 1)
    );
}

#[test]
fn hard_links_share_one_content_row() {
    let data = temp_dir("hard-data");
    let tree = temp_dir("hard-tree");
    fs::write(tree.join("one.txt"), b"same-bytes").unwrap();
    fs::hard_link(tree.join("one.txt"), tree.join("two.txt")).unwrap();
    let store = open_store(&data);
    run_catalog(
        &store,
        Arc::new(RealFs::new()),
        request(&tree),
        &CancelToken::new(),
    )
    .unwrap();
    let reader = store.catalog().unwrap().reader().unwrap();
    assert_eq!(reader.content_count().unwrap(), 1);
    let snap = reader.snapshot().unwrap();
    let hashes: Vec<_> = snap
        .files
        .iter()
        .filter(|file| file.path.ends_with("one.txt") || file.path.ends_with("two.txt"))
        .map(|file| file.sha256.clone())
        .collect();
    assert_eq!(hashes.len(), 2);
    assert_eq!(hashes[0], hashes[1]);
}

#[test]
fn data_folder_is_excluded_and_tree_is_unchanged() {
    let tree = temp_dir("excl-tree");
    write_tree(&tree);
    let data = tree.join("dataman-data");
    fs::create_dir_all(&data).unwrap();
    let before = tree_fingerprint(&tree);
    let store = open_store(&data);
    run_catalog(
        &store,
        Arc::new(RealFs::new()),
        request(&tree),
        &CancelToken::new(),
    )
    .unwrap();
    let after = tree_fingerprint(&tree);
    assert_eq!(before, after);
    let snap = snapshot(&store);
    assert!(
        snap.files
            .iter()
            .all(|file| !file.path.contains("catalog.db") && !file.path.contains("journal.db"))
    );
}

fn tree_fingerprint(root: &Path) -> Vec<(String, u64, Vec<u8>)> {
    let mut out = Vec::new();
    fingerprint_into(root, root, &mut out);
    out.sort();
    out
}

fn fingerprint_into(root: &Path, current: &Path, out: &mut Vec<(String, u64, Vec<u8>)>) {
    let Ok(entries) = fs::read_dir(current) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).unwrap();
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            fingerprint_into(root, &path, out);
        } else if meta.is_file() {
            let rel = path.strip_prefix(root).unwrap().display().to_string();
            if rel.contains("dataman-data") {
                continue;
            }
            out.push((rel, meta.len(), fs::read(&path).unwrap()));
        }
    }
}

struct CancelAfter {
    inner: RealFs,
    remaining: AtomicUsize,
    cancel: CancelToken,
}

impl FileSystem for CancelAfter {
    fn metadata(&self, path: &Path) -> Result<FileMeta, PlatformError> {
        self.inner.metadata(path)
    }
    fn read_dir(&self, path: &Path) -> Result<Vec<DirEntry>, PlatformError> {
        let left = self.remaining.fetch_sub(1, Ordering::SeqCst);
        if left <= 1 {
            self.cancel.cancel();
        }
        self.inner.read_dir(path)
    }
    fn read(&self, path: &Path, max_bytes: Option<u64>) -> Result<Vec<u8>, PlatformError> {
        self.inner.read(path, max_bytes)
    }
    fn open_read(&self, path: &Path) -> Result<Box<dyn FileReader>, PlatformError> {
        self.inner.open_read(path)
    }
    fn write_new(&self, path: &Path, bytes: &[u8]) -> Result<(), PlatformError> {
        self.inner.write_new(path, bytes)
    }
    fn create_dir(&self, path: &Path) -> Result<(), PlatformError> {
        self.inner.create_dir(path)
    }
    fn rename_noreplace(&self, from: &Path, to: &Path) -> Result<(), PlatformError> {
        self.inner.rename_noreplace(from, to)
    }
    fn hard_link(&self, original: &Path, link: &Path) -> Result<(), PlatformError> {
        self.inner.hard_link(original, link)
    }
    fn read_link(&self, path: &Path) -> Result<PathBuf, PlatformError> {
        self.inner.read_link(path)
    }
    fn remove_file(&self, path: &Path) -> Result<(), PlatformError> {
        self.inner.remove_file(path)
    }
    fn remove_dir(&self, path: &Path) -> Result<(), PlatformError> {
        self.inner.remove_dir(path)
    }
    fn sync_file(&self, path: &Path) -> Result<(), PlatformError> {
        self.inner.sync_file(path)
    }
    fn sync_dir(&self, path: &Path) -> Result<(), PlatformError> {
        self.inner.sync_dir(path)
    }
    fn trash(&self, path: &Path) -> Result<TrashReceipt, PlatformError> {
        self.inner.trash(path)
    }
    fn restore_from_trash(&self, receipt: &TrashReceipt) -> Result<(), PlatformError> {
        self.inner.restore_from_trash(receipt)
    }
    fn find_in_trash(
        &self,
        original: &Path,
        file_id: Option<&dataman_platform::FileId>,
    ) -> Result<Option<TrashReceipt>, PlatformError> {
        self.inner.find_in_trash(original, file_id)
    }
    fn list_devices(&self) -> Result<Vec<DeviceInfo>, PlatformError> {
        self.inner.list_devices()
    }
    fn device_for_path(&self, path: &Path) -> Result<DeviceInfo, PlatformError> {
        self.inner.device_for_path(path)
    }
}

struct CloudFs {
    inner: RealFs,
    placeholder: PathBuf,
    reads: Arc<AtomicU64>,
}

impl CloudFs {
    fn mark(&self, path: &Path, mut meta: FileMeta) -> FileMeta {
        if path == self.placeholder {
            meta.cloud_placeholder = true;
        }
        meta
    }
}

impl FileSystem for CloudFs {
    fn metadata(&self, path: &Path) -> Result<FileMeta, PlatformError> {
        Ok(self.mark(path, self.inner.metadata(path)?))
    }
    fn read_dir(&self, path: &Path) -> Result<Vec<DirEntry>, PlatformError> {
        let mut entries = self.inner.read_dir(path)?;
        for entry in &mut entries {
            entry.meta = self.mark(&entry.path, entry.meta.clone());
        }
        Ok(entries)
    }
    fn read(&self, path: &Path, max_bytes: Option<u64>) -> Result<Vec<u8>, PlatformError> {
        if path == self.placeholder {
            self.reads.fetch_add(1, Ordering::SeqCst);
            return Err(PlatformError::CloudPlaceholder {
                path: path.to_path_buf(),
            });
        }
        self.inner.read(path, max_bytes)
    }
    fn open_read(&self, path: &Path) -> Result<Box<dyn FileReader>, PlatformError> {
        if path == self.placeholder {
            self.reads.fetch_add(1, Ordering::SeqCst);
            return Err(PlatformError::CloudPlaceholder {
                path: path.to_path_buf(),
            });
        }
        self.inner.open_read(path)
    }
    fn write_new(&self, path: &Path, bytes: &[u8]) -> Result<(), PlatformError> {
        self.inner.write_new(path, bytes)
    }
    fn create_dir(&self, path: &Path) -> Result<(), PlatformError> {
        self.inner.create_dir(path)
    }
    fn rename_noreplace(&self, from: &Path, to: &Path) -> Result<(), PlatformError> {
        self.inner.rename_noreplace(from, to)
    }
    fn hard_link(&self, original: &Path, link: &Path) -> Result<(), PlatformError> {
        self.inner.hard_link(original, link)
    }
    fn read_link(&self, path: &Path) -> Result<PathBuf, PlatformError> {
        self.inner.read_link(path)
    }
    fn remove_file(&self, path: &Path) -> Result<(), PlatformError> {
        self.inner.remove_file(path)
    }
    fn remove_dir(&self, path: &Path) -> Result<(), PlatformError> {
        self.inner.remove_dir(path)
    }
    fn sync_file(&self, path: &Path) -> Result<(), PlatformError> {
        self.inner.sync_file(path)
    }
    fn sync_dir(&self, path: &Path) -> Result<(), PlatformError> {
        self.inner.sync_dir(path)
    }
    fn trash(&self, path: &Path) -> Result<TrashReceipt, PlatformError> {
        self.inner.trash(path)
    }
    fn restore_from_trash(&self, receipt: &TrashReceipt) -> Result<(), PlatformError> {
        self.inner.restore_from_trash(receipt)
    }
    fn find_in_trash(
        &self,
        original: &Path,
        file_id: Option<&dataman_platform::FileId>,
    ) -> Result<Option<TrashReceipt>, PlatformError> {
        self.inner.find_in_trash(original, file_id)
    }
    fn list_devices(&self) -> Result<Vec<DeviceInfo>, PlatformError> {
        self.inner.list_devices()
    }
    fn device_for_path(&self, path: &Path) -> Result<DeviceInfo, PlatformError> {
        self.inner.device_for_path(path)
    }
}
