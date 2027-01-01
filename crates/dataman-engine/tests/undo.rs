//! Undo plans: reverse, partial undo, clashes, trash and kill-at-every-step.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dataman_engine::{
    ClashChoice, CommitControl, CommitRequest, CrashWhen, CreatePlanRequest, EngineError,
    PlanChangeDraft, PlanGroupDraft, UndoRequest, approve_plan, commit_plan, create_plan,
    create_undo_plan, preview_undo, resume_plan,
};
use dataman_model::{ApprovalChannel, ChangeKind, OperationSource, PlanKind};
use dataman_platform::{FileSystem, RealFs};
use dataman_store::{DataDir, Store};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("dataman-undo-{label}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn open_store(dir: &Path) -> Store {
    Store::open(DataDir::open_at(dir).unwrap()).unwrap()
}

fn request_commit(id: &str, digest: &str) -> CommitRequest {
    CommitRequest {
        id: Some(id.to_string()),
        approve_digest: Some(digest.to_string()),
        no_watch: true,
        resume: false,
        source: OperationSource::Cli,
        app_version: "0.1.0".to_string(),
    }
}

fn undo_request(id: i64) -> UndoRequest {
    UndoRequest {
        id,
        groups: Vec::new(),
        files: Vec::new(),
        on_clash: ClashChoice::Skip,
        include_later: true,
        watch_folders: false,
        source: OperationSource::Cli,
        app_version: "0.1.0".to_string(),
    }
}

fn commit_with(
    store: &Store,
    fs: Arc<dyn FileSystem>,
    groups: Vec<PlanGroupDraft>,
    changes: Vec<PlanChangeDraft>,
) -> i64 {
    let shown = create_plan(
        store,
        fs.as_ref(),
        CreatePlanRequest {
            kind: PlanKind::Organize,
            groups,
            changes,
            allow_application: false,
            watch_folders: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
            extra_config: None,
            command: None,
        },
    )
    .unwrap();
    let approved = approve_plan(
        store,
        Some(&shown.id),
        ApprovalChannel::Cli,
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    commit_plan(
        store,
        fs,
        request_commit(&shown.id, &approved.digest),
        &CommitControl::new(),
    )
    .unwrap()
    .operation_id
    .expect("commit operation")
}

fn draft(kind: ChangeKind, old: Option<PathBuf>, new: Option<PathBuf>) -> PlanChangeDraft {
    PlanChangeDraft {
        group: None,
        depends_on_sequence: None,
        kind,
        old_path: old,
        new_path: new,
        keeper_path: None,
        meta_json: None,
        clash_style: None,
    }
}

fn apply_undo(store: &Store, fs: Arc<dyn FileSystem>, operation_id: i64) {
    let report = create_undo_plan(store, fs.as_ref(), undo_request(operation_id)).unwrap();
    let approved = approve_plan(
        store,
        Some(&report.plan.id),
        ApprovalChannel::Cli,
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    commit_plan(
        store,
        fs,
        request_commit(&report.plan.id, &approved.digest),
        &CommitControl::new(),
    )
    .unwrap();
}

#[test]
fn undo_rename_restores_the_original_path() {
    let data = temp_dir("rename-data");
    let tree = temp_dir("rename-tree");
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let from = tree.join("old.txt");
    let to = tree.join("new.txt");
    fs::write(&from, b"hello-undo").unwrap();
    let operation_id = commit_with(
        &store,
        Arc::clone(&fs),
        Vec::new(),
        vec![draft(
            ChangeKind::Rename,
            Some(from.clone()),
            Some(to.clone()),
        )],
    );
    assert!(!from.exists());
    apply_undo(&store, fs, operation_id);
    assert_eq!(fs::read(&from).unwrap(), b"hello-undo");
    assert!(!to.exists());
}

#[test]
fn undo_by_file_leaves_the_other_file() {
    let data = temp_dir("file-data");
    let tree = temp_dir("file-tree");
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let a_from = tree.join("a-old.txt");
    let a_to = tree.join("a-new.txt");
    let b_from = tree.join("b-old.txt");
    let b_to = tree.join("b-new.txt");
    fs::write(&a_from, b"a").unwrap();
    fs::write(&b_from, b"b").unwrap();
    let operation_id = commit_with(
        &store,
        Arc::clone(&fs),
        Vec::new(),
        vec![
            draft(ChangeKind::Rename, Some(a_from.clone()), Some(a_to.clone())),
            draft(ChangeKind::Rename, Some(b_from.clone()), Some(b_to.clone())),
        ],
    );
    let mut request = undo_request(operation_id);
    request.files = vec![a_to.clone()];
    let report = create_undo_plan(&store, fs.as_ref(), request).unwrap();
    let approved = approve_plan(
        &store,
        Some(&report.plan.id),
        ApprovalChannel::Cli,
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    commit_plan(
        &store,
        fs,
        request_commit(&report.plan.id, &approved.digest),
        &CommitControl::new(),
    )
    .unwrap();
    assert_eq!(fs::read(&a_from).unwrap(), b"a");
    assert!(!a_to.exists());
    assert!(!b_from.exists());
    assert_eq!(fs::read(&b_to).unwrap(), b"b");
}

#[test]
fn undo_by_group_restores_only_that_group() {
    let data = temp_dir("group-data");
    let tree = temp_dir("group-tree");
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let a_from = tree.join("g1-old.txt");
    let a_to = tree.join("g1-new.txt");
    let b_from = tree.join("g2-old.txt");
    let b_to = tree.join("g2-new.txt");
    fs::write(&a_from, b"one").unwrap();
    fs::write(&b_from, b"two").unwrap();
    let shown = create_plan(
        &store,
        fs.as_ref(),
        CreatePlanRequest {
            kind: PlanKind::Organize,
            groups: vec![
                PlanGroupDraft {
                    title: "one".to_string(),
                    reason: "test".to_string(),
                },
                PlanGroupDraft {
                    title: "two".to_string(),
                    reason: "test".to_string(),
                },
            ],
            changes: vec![
                PlanChangeDraft {
                    group: Some(0),
                    depends_on_sequence: None,
                    kind: ChangeKind::Rename,
                    old_path: Some(a_from.clone()),
                    new_path: Some(a_to.clone()),
                    keeper_path: None,
                    meta_json: None,

                    clash_style: None,
                },
                PlanChangeDraft {
                    group: Some(1),
                    depends_on_sequence: None,
                    kind: ChangeKind::Rename,
                    old_path: Some(b_from.clone()),
                    new_path: Some(b_to.clone()),
                    keeper_path: None,
                    meta_json: None,

                    clash_style: None,
                },
            ],
            allow_application: false,
            watch_folders: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
            extra_config: None,
            command: None,
        },
    )
    .unwrap();
    let approved = approve_plan(
        &store,
        Some(&shown.id),
        ApprovalChannel::Cli,
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    let operation_id = commit_plan(
        &store,
        Arc::clone(&fs),
        request_commit(&shown.id, &approved.digest),
        &CommitControl::new(),
    )
    .unwrap()
    .operation_id
    .unwrap();
    let group_id = store
        .journal()
        .reader()
        .unwrap()
        .plan_file_changes(&dataman_store::parse_plan_id(&shown.id).unwrap())
        .unwrap()
        .into_iter()
        .find(|change| change.group_id.is_some())
        .and_then(|change| change.group_id)
        .unwrap();
    let mut request = undo_request(operation_id);
    request.groups = vec![group_id];
    let report = create_undo_plan(&store, fs.as_ref(), request).unwrap();
    let approved = approve_plan(
        &store,
        Some(&report.plan.id),
        ApprovalChannel::Cli,
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    commit_plan(
        &store,
        fs,
        request_commit(&report.plan.id, &approved.digest),
        &CommitControl::new(),
    )
    .unwrap();
    assert_eq!(fs::read(&a_from).unwrap(), b"one");
    assert!(!b_from.exists());
    assert_eq!(fs::read(&b_to).unwrap(), b"two");
}

#[test]
fn edited_file_is_moved_back_with_the_edits() {
    let data = temp_dir("edit-data");
    let tree = temp_dir("edit-tree");
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let from = tree.join("old.txt");
    let to = tree.join("new.txt");
    fs::write(&from, b"original").unwrap();
    let operation_id = commit_with(
        &store,
        Arc::clone(&fs),
        Vec::new(),
        vec![draft(
            ChangeKind::Rename,
            Some(from.clone()),
            Some(to.clone()),
        )],
    );
    fs::write(&to, b"edited-since").unwrap();
    apply_undo(&store, fs, operation_id);
    assert_eq!(fs::read(&from).unwrap(), b"edited-since");
    assert!(!to.exists());
}

#[test]
fn occupied_original_path_is_skipped_and_never_overwritten() {
    let data = temp_dir("clash-data");
    let tree = temp_dir("clash-tree");
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let from = tree.join("old.txt");
    let to = tree.join("new.txt");
    fs::write(&from, b"moved").unwrap();
    let operation_id = commit_with(
        &store,
        Arc::clone(&fs),
        Vec::new(),
        vec![draft(
            ChangeKind::Rename,
            Some(from.clone()),
            Some(to.clone()),
        )],
    );
    fs::write(&from, b"occupying").unwrap();
    let preview = preview_undo(&store, fs.as_ref(), &undo_request(operation_id)).unwrap();
    assert_eq!(preview[0].readiness, "needs_choice");
    let error = create_undo_plan(&store, fs.as_ref(), undo_request(operation_id)).unwrap_err();
    assert!(matches!(error, EngineError::NothingToUndo { .. }));
    assert_eq!(fs::read(&from).unwrap(), b"occupying");
    assert_eq!(fs::read(&to).unwrap(), b"moved");
}

#[test]
fn clash_rename_restores_beside_the_occupying_file() {
    let data = temp_dir("rename-clash-data");
    let tree = temp_dir("rename-clash-tree");
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let from = tree.join("old.txt");
    let to = tree.join("new.txt");
    fs::write(&from, b"moved").unwrap();
    let operation_id = commit_with(
        &store,
        Arc::clone(&fs),
        Vec::new(),
        vec![draft(
            ChangeKind::Rename,
            Some(from.clone()),
            Some(to.clone()),
        )],
    );
    fs::write(&from, b"occupying").unwrap();
    let mut request = undo_request(operation_id);
    request.on_clash = ClashChoice::Rename;
    let report = create_undo_plan(&store, fs.as_ref(), request).unwrap();
    let approved = approve_plan(
        &store,
        Some(&report.plan.id),
        ApprovalChannel::Cli,
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    commit_plan(
        &store,
        fs,
        request_commit(&report.plan.id, &approved.digest),
        &CommitControl::new(),
    )
    .unwrap();
    assert_eq!(fs::read(&from).unwrap(), b"occupying");
    assert_eq!(fs::read(tree.join("old (2).txt")).unwrap(), b"moved");
    assert!(!to.exists());
}

#[test]
fn trash_restore_brings_the_file_back() {
    let data = temp_dir("trash-data");
    let tree = temp_dir("trash-tree");
    let trash = temp_dir("trash-root");
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::with_trash_root(&trash));
    let path = tree.join("gone.txt");
    fs::write(&path, b"trash-me").unwrap();
    let operation_id = commit_with(
        &store,
        Arc::clone(&fs),
        Vec::new(),
        vec![draft(ChangeKind::MoveToTrash, Some(path.clone()), None)],
    );
    assert!(!path.exists());
    apply_undo(&store, fs, operation_id);
    assert_eq!(fs::read(&path).unwrap(), b"trash-me");
}

#[test]
fn emptied_trash_without_a_copy_cannot_be_undone() {
    let data = temp_dir("empty-trash-data");
    let tree = temp_dir("empty-trash-tree");
    let trash = temp_dir("empty-trash-root");
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::with_trash_root(&trash));
    let path = tree.join("gone.txt");
    fs::write(&path, b"unique").unwrap();
    let operation_id = commit_with(
        &store,
        Arc::clone(&fs),
        Vec::new(),
        vec![draft(ChangeKind::MoveToTrash, Some(path.clone()), None)],
    );
    for entry in walk(&trash) {
        let _ = fs::remove_file(entry);
    }
    let preview = preview_undo(&store, fs.as_ref(), &undo_request(operation_id)).unwrap();
    assert_eq!(preview[0].readiness, "not_possible");
    let error = create_undo_plan(&store, fs.as_ref(), undo_request(operation_id)).unwrap_err();
    assert!(matches!(error, EngineError::NothingToUndo { .. }));
}

#[test]
fn permanent_delete_restores_from_an_identical_copy() {
    let data = temp_dir("delete-data");
    let tree = temp_dir("delete-tree");
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let keeper = tree.join("keeper.txt");
    let extra = tree.join("extra.txt");
    fs::write(&keeper, b"same").unwrap();
    fs::write(&extra, b"same").unwrap();
    let operation_id = commit_with(
        &store,
        Arc::clone(&fs),
        Vec::new(),
        vec![PlanChangeDraft {
            group: None,
            depends_on_sequence: None,
            kind: ChangeKind::DeletePermanently,
            old_path: Some(extra.clone()),
            new_path: None,
            keeper_path: Some(keeper.clone()),
            meta_json: None,

            clash_style: None,
        }],
    );
    assert!(!extra.exists());
    apply_undo(&store, fs, operation_id);
    assert_eq!(fs::read(&extra).unwrap(), b"same");
    assert_eq!(fs::read(&keeper).unwrap(), b"same");
}

#[test]
fn permanent_delete_without_a_copy_cannot_be_undone() {
    let data = temp_dir("lost-data");
    let tree = temp_dir("lost-tree");
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let path = tree.join("only.txt");
    fs::write(&path, b"only-copy").unwrap();
    let operation_id = commit_with(
        &store,
        Arc::clone(&fs),
        Vec::new(),
        vec![draft(
            ChangeKind::DeletePermanently,
            Some(path.clone()),
            None,
        )],
    );
    let preview = preview_undo(&store, fs.as_ref(), &undo_request(operation_id)).unwrap();
    assert_eq!(preview[0].readiness, "not_possible");
}

#[test]
fn later_rename_is_undone_first() {
    let data = temp_dir("later-data");
    let tree = temp_dir("later-tree");
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let a = tree.join("a.txt");
    let b = tree.join("b.txt");
    let c = tree.join("c.txt");
    fs::write(&a, b"chain").unwrap();
    let first = commit_with(
        &store,
        Arc::clone(&fs),
        Vec::new(),
        vec![draft(ChangeKind::Rename, Some(a.clone()), Some(b.clone()))],
    );
    commit_with(
        &store,
        Arc::clone(&fs),
        Vec::new(),
        vec![draft(ChangeKind::Rename, Some(b.clone()), Some(c.clone()))],
    );
    apply_undo(&store, fs, first);
    assert_eq!(fs::read(&a).unwrap(), b"chain");
    assert!(!b.exists());
    assert!(!c.exists());
}

#[test]
fn undo_of_undo_puts_the_change_back() {
    let data = temp_dir("again-data");
    let tree = temp_dir("again-tree");
    let store = open_store(&data);
    let fs: Arc<dyn FileSystem> = Arc::new(RealFs::new());
    let from = tree.join("old.txt");
    let to = tree.join("new.txt");
    fs::write(&from, b"again").unwrap();
    let operation_id = commit_with(
        &store,
        Arc::clone(&fs),
        Vec::new(),
        vec![draft(
            ChangeKind::Rename,
            Some(from.clone()),
            Some(to.clone()),
        )],
    );
    let undo = create_undo_plan(&store, fs.as_ref(), undo_request(operation_id)).unwrap();
    let approved = approve_plan(
        &store,
        Some(&undo.plan.id),
        ApprovalChannel::Cli,
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    let undo_op = commit_plan(
        &store,
        Arc::clone(&fs),
        request_commit(&undo.plan.id, &approved.digest),
        &CommitControl::new(),
    )
    .unwrap()
    .operation_id
    .unwrap();
    apply_undo(&store, fs, undo_op);
    assert!(!from.exists());
    assert_eq!(fs::read(&to).unwrap(), b"again");
}

#[test]
fn undo_kill_at_every_step_resumes_to_the_same_tree() {
    for when in [
        CrashWhen::AfterStarted,
        CrashWhen::AfterChange,
        CrashWhen::AfterDone,
    ] {
        let data = temp_dir("kill-data");
        let tree = temp_dir("kill-tree");
        let trash = temp_dir("kill-trash");
        let store = open_store(&data);
        let fs: Arc<dyn FileSystem> = Arc::new(RealFs::with_trash_root(&trash));
        let from = tree.join("old.txt");
        let to = tree.join("new.txt");
        let gone = tree.join("gone.txt");
        fs::write(&from, b"rename-me").unwrap();
        fs::write(&gone, b"trash-me").unwrap();
        let operation_id = commit_with(
            &store,
            Arc::clone(&fs),
            Vec::new(),
            vec![
                draft(ChangeKind::Rename, Some(from.clone()), Some(to.clone())),
                draft(ChangeKind::MoveToTrash, Some(gone.clone()), None),
            ],
        );
        let undo = create_undo_plan(&store, fs.as_ref(), undo_request(operation_id)).unwrap();
        let approved = approve_plan(
            &store,
            Some(&undo.plan.id),
            ApprovalChannel::Cli,
            OperationSource::Cli,
            "0.1.0",
        )
        .unwrap();
        let control = CommitControl::new();
        control.crash_at(1, when);
        let crashed = commit_plan(
            &store,
            Arc::clone(&fs),
            request_commit(&undo.plan.id, &approved.digest),
            &control,
        );
        assert!(matches!(crashed, Err(EngineError::SimulatedCrash)));
        resume_plan(
            &store,
            fs,
            CommitRequest {
                id: Some(undo.plan.id),
                approve_digest: Some(approved.digest),
                no_watch: true,
                resume: true,
                source: OperationSource::Cli,
                app_version: "0.1.0".to_string(),
            },
            &CommitControl::new(),
        )
        .unwrap();
        assert_eq!(fs::read(&from).unwrap(), b"rename-me");
        assert!(!to.exists());
        assert_eq!(fs::read(&gone).unwrap(), b"trash-me");
    }
}

fn walk(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(root) else {
        return files;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}
