//! Exact dedupe: plans, hard links, last copy, undo and kill-at-every-step.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dataman_engine::{
    CommitControl, CommitRequest, CrashWhen, DedupeRemoval, DedupeRequest, EngineError,
    UndoRequest, approve_plan, commit_plan, create_dedupe_plan, create_undo_plan, resume_plan,
};
use dataman_model::{ApprovalChannel, OperationSource};
use dataman_platform::{
    DeviceInfo, DirEntry, FileMeta, FileReader, FileSystem, PlatformError, RealFs, TrashReceipt,
};
use dataman_store::{DataDir, Store};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("dataman-dedupe-{label}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn open_store(dir: &Path) -> Store {
    Store::open(DataDir::open_at(dir).unwrap()).unwrap()
}

/// Write two identical files and pin mtimes so the keeper is stable.
///
/// Crash tests compare two independent trees. Oldest-mtime keeper choice
/// must not flip when the filesystem clock cannot tell the writes apart.
fn write_crash_pair(tree: &Path) {
    let keep = tree.join("keep.txt");
    let extra = tree.join("extra.txt");
    fs::write(&keep, b"same").unwrap();
    fs::write(&extra, b"same").unwrap();
    set_mtime(&keep, 1_700_000_000);
    set_mtime(&extra, 1_700_000_100);
}

fn set_mtime(path: &Path, secs: u64) {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
        .unwrap();
}

fn request(root: &Path) -> DedupeRequest {
    DedupeRequest {
        paths: vec![root.to_path_buf()],
        near: false,
        types: Vec::new(),
        removal: DedupeRemoval::Trash,
        use_existing_catalog: false,
        allow_application: false,
        delete_all: false,
        confirm_delete_all: false,
        watch_folders: false,
        source: OperationSource::Cli,
        app_version: "0.1.0".to_string(),
    }
}

fn commit_plan_id(store: &Store, fs: Arc<dyn FileSystem>, id: &str, digest: &str) -> i64 {
    commit_plan(
        store,
        fs,
        CommitRequest {
            id: Some(id.to_string()),
            approve_digest: Some(digest.to_string()),
            no_watch: true,
            resume: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
        &CommitControl::new(),
    )
    .unwrap()
    .operation_id
    .expect("commit operation")
}

fn approve(store: &Store, id: &str) -> String {
    approve_plan(
        store,
        Some(id),
        ApprovalChannel::Cli,
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap()
    .digest
}

#[test]
fn plan_does_not_change_files_until_commit() {
    let data = temp_dir("plan-data");
    let tree = temp_dir("plan-tree");
    let trash = temp_dir("plan-trash");
    fs::write(tree.join("keep.txt"), b"same").unwrap();
    fs::write(tree.join("extra.txt"), b"same").unwrap();
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::with_trash_root(&trash));
    let report = create_dedupe_plan(&store, Arc::clone(&fs), request(&tree)).unwrap();
    assert!(tree.join("keep.txt").exists());
    assert!(tree.join("extra.txt").exists());
    assert_eq!(report.removals, 1);
    assert_eq!(report.plan.kind, "deduplicate");
    assert!(!report.plan.changes.is_empty());
}

#[test]
fn hard_links_are_not_duplicates() {
    let data = temp_dir("hard-data");
    let tree = temp_dir("hard-tree");
    fs::write(tree.join("one.txt"), b"linked").unwrap();
    fs::hard_link(tree.join("one.txt"), tree.join("two.txt")).unwrap();
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let report = create_dedupe_plan(&store, fs, request(&tree)).unwrap();
    assert_eq!(report.removals, 0);
    assert!(report.sets.is_empty());
    assert!(tree.join("one.txt").exists());
    assert!(tree.join("two.txt").exists());
}

#[test]
fn commit_never_removes_the_last_copy_including_links() {
    let data = temp_dir("last-data");
    let tree = temp_dir("last-tree");
    let trash = temp_dir("last-trash");
    fs::write(tree.join("one.txt"), b"payload").unwrap();
    fs::hard_link(tree.join("one.txt"), tree.join("two.txt")).unwrap();
    fs::write(tree.join("copy.txt"), b"payload").unwrap();
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::with_trash_root(&trash));
    let report = create_dedupe_plan(&store, Arc::clone(&fs), request(&tree)).unwrap();
    assert_eq!(report.removals, 1);
    let digest = approve(&store, &report.plan.id);
    commit_plan_id(&store, Arc::clone(&fs), &report.plan.id, &digest);
    let remaining = ["one.txt", "two.txt", "copy.txt"]
        .into_iter()
        .filter(|name| tree.join(name).exists())
        .count();
    assert!(remaining >= 1, "last copy was removed");
    assert!(
        tree.join("one.txt").exists() && tree.join("two.txt").exists(),
        "hard links of the kept file must stay"
    );
    assert!(!tree.join("copy.txt").exists());
}

#[test]
fn symlink_is_never_followed() {
    let data = temp_dir("sym-data");
    let tree = temp_dir("sym-tree");
    let outside = temp_dir("sym-out");
    fs::write(tree.join("real.txt"), b"bytes").unwrap();
    fs::write(outside.join("hidden.txt"), b"bytes").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.join("hidden.txt"), tree.join("alias.txt")).unwrap();
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_file(outside.join("hidden.txt"), tree.join("alias.txt"))
            .is_err()
        {
            return;
        }
    }
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let report = create_dedupe_plan(&store, fs, request(&tree)).unwrap();
    assert_eq!(report.removals, 0);
    assert!(tree.join("alias.txt").exists());
    assert!(outside.join("hidden.txt").exists());
}

#[test]
fn empty_files_are_listed_and_not_duplicates() {
    let data = temp_dir("empty-data");
    let tree = temp_dir("empty-tree");
    fs::write(tree.join("a.txt"), b"").unwrap();
    fs::write(tree.join("b.txt"), b"").unwrap();
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let report = create_dedupe_plan(&store, fs, request(&tree)).unwrap();
    assert_eq!(report.removals, 0);
    assert_eq!(report.empty_files.len(), 2);
}

#[test]
fn sensitive_copies_are_kept() {
    let data = temp_dir("sens-data");
    let tree = temp_dir("sens-tree");
    fs::write(tree.join("id_rsa"), b"secret-bytes").unwrap();
    fs::write(tree.join("id_rsa.bak"), b"secret-bytes").unwrap();
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let report = create_dedupe_plan(&store, fs, request(&tree)).unwrap();
    assert_eq!(report.removals, 0);
    assert!(report.sets.iter().any(|set| set.keep_all));
}

#[test]
fn copies_inside_a_project_are_kept() {
    let data = temp_dir("proj-data");
    let tree = temp_dir("proj-tree");
    fs::create_dir_all(tree.join("repo").join(".git")).unwrap();
    fs::write(tree.join("repo").join("a.txt"), b"unit").unwrap();
    fs::write(tree.join("repo").join("b.txt"), b"unit").unwrap();
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let report = create_dedupe_plan(&store, fs, request(&tree)).unwrap();
    assert_eq!(report.removals, 0);
    assert!(report.sets.iter().any(|set| set.keep_all));
}

#[test]
fn missing_keeper_skips_the_removal() {
    let data = temp_dir("keeper-data");
    let tree = temp_dir("keeper-tree");
    let trash = temp_dir("keeper-trash");
    fs::write(tree.join("keep.txt"), b"same").unwrap();
    fs::write(tree.join("extra.txt"), b"same").unwrap();
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::with_trash_root(&trash));
    let report = create_dedupe_plan(&store, Arc::clone(&fs), request(&tree)).unwrap();
    let digest = approve(&store, &report.plan.id);
    let keeper = report
        .sets
        .iter()
        .flat_map(|set| set.names.iter())
        .find(|name| name.keep)
        .unwrap()
        .path
        .clone();
    fs::remove_file(&keeper).unwrap();
    let committed = commit_plan(
        &store,
        Arc::clone(&fs),
        CommitRequest {
            id: Some(report.plan.id.clone()),
            approve_digest: Some(digest),
            no_watch: true,
            resume: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
        &CommitControl::new(),
    )
    .unwrap();
    assert!(committed.files_skipped >= 1);
    let extra_left = tree.join("keep.txt").exists() || tree.join("extra.txt").exists();
    assert!(
        extra_left,
        "the remaining copy must stay when the keeper is gone"
    );
}

#[test]
fn undo_restores_a_trashed_duplicate() {
    let data = temp_dir("undo-data");
    let tree = temp_dir("undo-tree");
    let trash = temp_dir("undo-trash");
    fs::write(tree.join("keep.txt"), b"same").unwrap();
    fs::write(tree.join("extra.txt"), b"same").unwrap();
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::with_trash_root(&trash));
    let report = create_dedupe_plan(&store, Arc::clone(&fs), request(&tree)).unwrap();
    let digest = approve(&store, &report.plan.id);
    let operation_id = commit_plan_id(&store, Arc::clone(&fs), &report.plan.id, &digest);
    assert!(tree.join("keep.txt").exists() ^ tree.join("extra.txt").exists());
    let undo = create_undo_plan(
        &store,
        fs.as_ref(),
        UndoRequest {
            id: operation_id,
            groups: Vec::new(),
            files: Vec::new(),
            on_clash: dataman_engine::ClashChoice::Skip,
            include_later: true,
            watch_folders: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    let undo_digest = approve(&store, &undo.plan.id);
    commit_plan_id(&store, fs, &undo.plan.id, &undo_digest);
    assert_eq!(fs::read(tree.join("keep.txt")).unwrap(), b"same");
    assert_eq!(fs::read(tree.join("extra.txt")).unwrap(), b"same");
}

#[test]
fn near_text_sets_keep_every_copy_and_are_not_transitive() {
    let data = temp_dir("near-data");
    let tree = temp_dir("near-tree");
    fs::write(
        tree.join("note.txt"),
        b"alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu",
    )
    .unwrap();
    fs::write(
        tree.join("note-edit.txt"),
        b"alpha beta gamma delta epsilon zeta eta theta iota kappa lambda nu",
    )
    .unwrap();
    fs::write(
        tree.join("other.txt"),
        b"invoice total amount due payment received thank you for your business order",
    )
    .unwrap();
    let store = open_store(&data);
    let mut req = request(&tree);
    req.near = true;
    let report = create_dedupe_plan(&store, Arc::new(RealFs::new()), req).unwrap();
    let near: Vec<_> = report
        .sets
        .iter()
        .filter(|set| set.reason == "dedupe-keep-near")
        .collect();
    assert_eq!(near.len(), 1, "{:?}", report.sets);
    assert!(near[0].keep_all);
    assert_eq!(near[0].copies, 2);
    assert!(!near[0].preview.is_empty());
    assert_eq!(report.removals, 0);
}

#[test]
fn near_text_suggests_a_patch_when_it_saves_enough() {
    let data = temp_dir("near-patch-data");
    let tree = temp_dir("near-patch-tree");
    let mut body = Vec::new();
    for index in 0..120 {
        body.extend_from_slice(
            format!(
                "note {index} alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu\n"
            )
            .as_bytes(),
        );
    }
    fs::write(tree.join("note.txt"), &body).unwrap();
    let mut edited = body;
    edited.extend_from_slice(b"extra edited line with more words for the patch\n");
    fs::write(tree.join("note-edit.txt"), &edited).unwrap();
    let store = open_store(&data);
    let mut req = request(&tree);
    req.near = true;
    let report = create_dedupe_plan(&store, Arc::new(RealFs::new()), req).unwrap();
    let near: Vec<_> = report
        .sets
        .iter()
        .filter(|set| set.reason == "dedupe-patch-near")
        .collect();
    assert_eq!(near.len(), 1, "{:?}", report.sets);
    assert!(!near[0].keep_all);
    assert!(near[0].patch_saving_bytes.unwrap_or(0) >= 4096);
    assert!(report.removals >= 1);
}

#[test]
fn near_chain_does_not_join_ends_that_do_not_match() {
    let data = temp_dir("chain-data");
    let tree = temp_dir("chain-tree");
    fs::write(
        tree.join("a.txt"),
        b"alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi",
    )
    .unwrap();
    fs::write(
        tree.join("b.txt"),
        b"alpha beta gamma delta epsilon zeta eta theta iota kappa lambda XX YY ZZ",
    )
    .unwrap();
    fs::write(
        tree.join("c.txt"),
        b"QQ WW EE RR TT YY UU II OO PP AA SS DD FF GG HH JJ KK LL ZZ XX YY",
    )
    .unwrap();
    let store = open_store(&data);
    let mut req = request(&tree);
    req.near = true;
    let report = create_dedupe_plan(&store, Arc::new(RealFs::new()), req).unwrap();
    for set in report
        .sets
        .iter()
        .filter(|set| set.reason == "dedupe-keep-near")
    {
        let paths: Vec<_> = set.names.iter().map(|name| name.path.as_str()).collect();
        let has_a = paths.iter().any(|path| path.ends_with("a.txt"));
        let has_c = paths.iter().any(|path| path.ends_with("c.txt"));
        assert!(!(has_a && has_c), "A and C joined through B: {paths:?}");
    }
}

#[test]
fn delete_all_needs_confirmation() {
    let data = temp_dir("all-data");
    let tree = temp_dir("all-tree");
    fs::write(tree.join("a.txt"), b"same").unwrap();
    fs::write(tree.join("b.txt"), b"same").unwrap();
    let store = open_store(&data);
    let mut req = request(&tree);
    req.delete_all = true;
    let error = create_dedupe_plan(&store, Arc::new(RealFs::new()), req).unwrap_err();
    assert!(matches!(error, EngineError::DeleteAllNeedsConfirm));
}

#[test]
fn cloud_placeholder_is_never_opened_for_dedupe() {
    let data = temp_dir("cloud-data");
    let tree = temp_dir("cloud-tree");
    fs::write(tree.join("local.txt"), b"same").unwrap();
    let cloud = tree.join("online.txt");
    fs::write(&cloud, b"same").unwrap();
    let store = open_store(&data);
    let reads = Arc::new(AtomicU64::new(0));
    let fs: Arc<dyn FileSystem> = Arc::new(CloudFs {
        inner: RealFs::new(),
        placeholder: cloud,
        reads: Arc::clone(&reads),
    });
    let report = create_dedupe_plan(&store, fs, request(&tree)).unwrap();
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    assert_eq!(report.removals, 0);
}

#[test]
fn kill_at_every_step_resumes_to_the_same_tree() {
    for when in [
        CrashWhen::AfterStarted,
        CrashWhen::AfterChange,
        CrashWhen::AfterDone,
    ] {
        let data = temp_dir("kill-data");
        let tree = temp_dir("kill-tree");
        let trash = temp_dir("kill-trash");
        write_crash_pair(&tree);
        let store = open_store(&data);
        let fs: Arc<dyn FileSystem> = Arc::new(RealFs::with_trash_root(&trash));
        let report = create_dedupe_plan(&store, Arc::clone(&fs), request(&tree)).unwrap();
        let digest = approve(&store, &report.plan.id);
        let expected = uninterrupted_tree(&tree, &trash);
        let control = CommitControl::new();
        control.crash_at(1, when);
        let crashed = commit_plan(
            &store,
            Arc::new(RealFs::with_trash_root(&trash)),
            CommitRequest {
                id: Some(report.plan.id.clone()),
                approve_digest: Some(digest.clone()),
                no_watch: true,
                resume: false,
                source: OperationSource::Cli,
                app_version: "0.1.0".to_string(),
            },
            &control,
        );
        assert!(matches!(crashed, Err(EngineError::SimulatedCrash)));
        drop(store);
        let store = open_store(&data);
        resume_plan(
            &store,
            Arc::new(RealFs::with_trash_root(&trash)),
            CommitRequest {
                id: Some(report.plan.id),
                approve_digest: Some(digest),
                no_watch: true,
                resume: true,
                source: OperationSource::Cli,
                app_version: "0.1.0".to_string(),
            },
            &CommitControl::new(),
        )
        .unwrap();
        assert_eq!(snapshot(&tree), expected, "{when:?}");
        let left = tree.join("keep.txt").exists() || tree.join("extra.txt").exists();
        assert!(left, "crash resume removed the last copy");
    }
}

fn uninterrupted_tree(tree: &Path, trash: &Path) -> Vec<(String, Vec<u8>)> {
    let data = temp_dir("expect-data");
    let copy = temp_dir("expect-tree");
    write_crash_pair(&copy);
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::with_trash_root(trash));
    let report = create_dedupe_plan(&store, Arc::clone(&fs), request(&copy)).unwrap();
    let digest = approve(&store, &report.plan.id);
    commit_plan_id(&store, fs, &report.plan.id, &digest);
    let _ = tree;
    snapshot(&copy)
}

fn snapshot(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for name in ["keep.txt", "extra.txt"] {
        let path = root.join(name);
        if path.exists() {
            out.push((name.to_string(), fs::read(path).unwrap()));
        }
    }
    out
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
