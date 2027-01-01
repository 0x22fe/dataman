//! Plan engine: approval, commit, kill-at-every-step and folder watching.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use dataman_engine::{
    CommitControl, CommitRequest, CrashWhen, CreatePlanRequest, EngineError, PlanChangeDraft,
    PlanEditRequest, PlanGroupDraft, PlanShowRequest, RelocateCopiedPlanRequest, approve_plan,
    commit_plan, create_plan, edit_plan, relocate_copied_plan, resume_plan, show_plan,
};
use dataman_model::{ApprovalChannel, ChangeKind, OperationSource, PlanKind};
use dataman_platform::{FolderWatch, RealFs};
use dataman_store::{DataDir, Store};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("dataman-plan-{label}-{}-{n}", std::process::id()));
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
        no_watch: false,
        resume: false,
        source: OperationSource::Cli,
        app_version: "0.1.0".to_string(),
    }
}

fn make_rename_plan(store: &Store, tree: &Path) -> (String, String, PathBuf, PathBuf) {
    let from = tree.join("old.txt");
    let to = tree.join("new.txt");
    fs::write(&from, b"hello-plan").unwrap();
    let shown = create_plan(
        store,
        &RealFs::new(),
        CreatePlanRequest {
            kind: PlanKind::Organize,
            groups: vec![PlanGroupDraft {
                title: "rename".to_string(),
                reason: "test".to_string(),
            }],
            changes: vec![PlanChangeDraft {
                group: Some(0),
                depends_on_sequence: None,
                kind: ChangeKind::Rename,
                old_path: Some(from.clone()),
                new_path: Some(to.clone()),
                keeper_path: None,
                meta_json: None,

                clash_style: None,
            }],
            allow_application: false,
            watch_folders: true,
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
    (shown.id, approved.digest, from, to)
}

#[test]
fn commit_without_approval_is_refused() {
    let data = temp_dir("no-approve-data");
    let tree = temp_dir("no-approve-tree");
    let store = open_store(&data);
    let from = tree.join("a.txt");
    fs::write(&from, b"a").unwrap();
    let shown = create_plan(
        &store,
        &RealFs::new(),
        CreatePlanRequest {
            kind: PlanKind::Organize,
            groups: Vec::new(),
            changes: vec![PlanChangeDraft {
                group: None,
                depends_on_sequence: None,
                kind: ChangeKind::Rename,
                old_path: Some(from.clone()),
                new_path: Some(tree.join("b.txt")),
                keeper_path: None,
                meta_json: None,

                clash_style: None,
            }],
            allow_application: false,
            watch_folders: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
            extra_config: None,
            command: None,
        },
    )
    .unwrap();
    let error = commit_plan(
        &store,
        Arc::new(RealFs::new()),
        CommitRequest {
            id: Some(shown.id),
            approve_digest: None,
            no_watch: true,
            resume: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
        &CommitControl::new(),
    )
    .unwrap_err();
    assert!(matches!(error, EngineError::NeedsApproval { .. }));
    assert!(from.exists());
}

#[test]
fn edit_cancels_approval() {
    let data = temp_dir("edit-data");
    let tree = temp_dir("edit-tree");
    let store = open_store(&data);
    let (id, digest, from, to) = make_rename_plan(&store, &tree);
    edit_plan(
        &store,
        PlanEditRequest {
            id: Some(id.clone()),
            reject: vec![1],
            reopen: Vec::new(),
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    let error = commit_plan(
        &store,
        Arc::new(RealFs::new()),
        request_commit(&id, &digest),
        &CommitControl::new(),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        EngineError::NeedsApproval { .. } | EngineError::DigestMismatch
    ));
    assert!(from.exists());
    assert!(!to.exists());
}

#[test]
fn copied_plan_relocates_and_commits() {
    let from_home = temp_dir("relocate-from");
    let to_home = temp_dir("relocate-to");
    let from_tree = from_home.join("files");
    fs::create_dir_all(&from_tree).unwrap();
    let store = open_store(&from_home.join("data"));
    let (id, _digest, from, to) = make_rename_plan(&store, &from_tree);
    drop(store);
    fs::create_dir_all(to_home.join("files")).unwrap();
    fs::copy(
        from_tree.join("old.txt"),
        to_home.join("files").join("old.txt"),
    )
    .unwrap();
    copy_dir_all(&from_home.join("data"), &to_home.join("data"));
    let store = open_store(&to_home.join("data"));
    let relocated = relocate_copied_plan(
        &store,
        &RealFs::new(),
        RelocateCopiedPlanRequest {
            plan_id: id.clone(),
            from_home: from_home.clone(),
            to_home: to_home.clone(),
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    commit_plan(
        &store,
        Arc::new(RealFs::new()),
        request_commit(&id, &relocated.digest),
        &CommitControl::new(),
    )
    .unwrap();
    assert!(!to_home.join("files").join("old.txt").exists());
    assert_eq!(
        fs::read(to_home.join("files").join("new.txt")).unwrap(),
        b"hello-plan"
    );
    assert_eq!(fs::read(&from).unwrap(), b"hello-plan");
    assert!(!to.exists());
}

#[test]
fn copied_plan_outside_home_is_refused() {
    let from_home = temp_dir("relocate-outside-from");
    let to_home = temp_dir("relocate-outside-to");
    let tree = temp_dir("relocate-outside-tree");
    let store = open_store(&from_home.join("data"));
    let (id, _digest, _from, _to) = make_rename_plan(&store, &tree);
    let error = relocate_copied_plan(
        &store,
        &RealFs::new(),
        RelocateCopiedPlanRequest {
            plan_id: id,
            from_home,
            to_home,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap_err();
    assert!(
        matches!(error, EngineError::Safety { .. }),
        "expected safety error, got {error:?}"
    );
}

fn copy_dir_all(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let source = entry.path();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir_all(&source, &dest);
        } else {
            fs::copy(&source, &dest).unwrap();
        }
    }
}

#[test]
fn rename_commit_never_overwrites() {
    let data = temp_dir("overwrite-data");
    let tree = temp_dir("overwrite-tree");
    let store = open_store(&data);
    let (id, digest, from, to) = make_rename_plan(&store, &tree);
    fs::write(&to, b"already-there").unwrap();
    let report = commit_plan(
        &store,
        Arc::new(RealFs::new()),
        request_commit(&id, &digest),
        &CommitControl::new(),
    );
    assert!(from.exists() || report.is_err());
    assert_eq!(fs::read(&to).unwrap(), b"already-there");
}

#[test]
fn kill_at_every_step_resumes_to_the_same_result() {
    let kinds = [
        ChangeKind::Rename,
        ChangeKind::AddHardLink,
        ChangeKind::CopyToVolume,
        ChangeKind::MoveToTrash,
        ChangeKind::DeletePermanently,
        ChangeKind::CreateFolder,
        ChangeKind::RemoveEmptyFolder,
        ChangeKind::WritePatch,
    ];
    for kind in kinds {
        for when in [
            CrashWhen::AfterStarted,
            CrashWhen::AfterChange,
            CrashWhen::AfterDone,
        ] {
            run_kill_case(kind, when);
        }
    }
}

fn run_kill_case(kind: ChangeKind, when: CrashWhen) {
    let data = temp_dir("kill-data");
    let tree = temp_dir("kill-tree");
    let trash = temp_dir("kill-trash");
    let fs = RealFs::with_trash_root(&trash);
    let store = open_store(&data);
    let (id, digest, check) = build_kind_plan(&store, &tree, kind, &fs);
    let control = CommitControl::new();
    control.crash_at(1, when);
    let crashed = commit_plan(
        &store,
        Arc::new(RealFs::with_trash_root(&trash)),
        request_commit(&id, &digest),
        &control,
    );
    assert!(
        matches!(crashed, Err(EngineError::SimulatedCrash)),
        "expected crash for {kind:?} {when:?}, got {crashed:?}"
    );
    drop(store);
    let store = open_store(&data);
    let resumed = resume_plan(
        &store,
        Arc::new(RealFs::with_trash_root(&trash)),
        CommitRequest {
            id: Some(id.clone()),
            approve_digest: Some(digest),
            no_watch: true,
            resume: true,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
        &CommitControl::new(),
    )
    .unwrap();
    assert_eq!(resumed.needs_attention, 0, "{kind:?} {when:?}");
    check();
}

fn build_kind_plan(
    store: &Store,
    tree: &Path,
    kind: ChangeKind,
    fs: &RealFs,
) -> (String, String, Box<dyn Fn()>) {
    let changes = match kind {
        ChangeKind::Rename => {
            let from = tree.join("old.txt");
            let to = tree.join("new.txt");
            fs::write(&from, b"rename-me").unwrap();
            let to_check = to.clone();
            let from_check = from.clone();
            (
                vec![PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind,
                    old_path: Some(from),
                    new_path: Some(to),
                    keeper_path: None,
                    meta_json: None,

                    clash_style: None,
                }],
                Box::new(move || {
                    assert!(!from_check.exists());
                    assert_eq!(fs::read(&to_check).unwrap(), b"rename-me");
                }) as Box<dyn Fn()>,
            )
        }
        ChangeKind::AddHardLink => {
            let from = tree.join("orig.txt");
            let to = tree.join("link.txt");
            fs::write(&from, b"link-me").unwrap();
            let from_check = from.clone();
            let to_check = to.clone();
            (
                vec![PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind,
                    old_path: Some(from),
                    new_path: Some(to),
                    keeper_path: None,
                    meta_json: None,

                    clash_style: None,
                }],
                Box::new(move || {
                    assert_eq!(fs::read(&from_check).unwrap(), b"link-me");
                    assert_eq!(fs::read(&to_check).unwrap(), b"link-me");
                }) as Box<dyn Fn()>,
            )
        }
        ChangeKind::CopyToVolume => {
            let from = tree.join("src.txt");
            let to = tree.join("dst.txt");
            fs::write(&from, b"copy-me").unwrap();
            let from_check = from.clone();
            let to_check = to.clone();
            (
                vec![PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind,
                    old_path: Some(from),
                    new_path: Some(to),
                    keeper_path: None,
                    meta_json: None,

                    clash_style: None,
                }],
                Box::new(move || {
                    assert!(!from_check.exists());
                    assert_eq!(fs::read(&to_check).unwrap(), b"copy-me");
                }) as Box<dyn Fn()>,
            )
        }
        ChangeKind::MoveToTrash => {
            let from = tree.join("trash-me.txt");
            fs::write(&from, b"trash-me").unwrap();
            let from_check = from.clone();
            (
                vec![PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind,
                    old_path: Some(from),
                    new_path: None,
                    keeper_path: None,
                    meta_json: None,

                    clash_style: None,
                }],
                Box::new(move || {
                    assert!(!from_check.exists());
                }) as Box<dyn Fn()>,
            )
        }
        ChangeKind::DeletePermanently => {
            let keeper = tree.join("keeper.txt");
            let extra = tree.join("extra.txt");
            fs::write(&keeper, b"same").unwrap();
            fs::write(&extra, b"same").unwrap();
            let keeper_check = keeper.clone();
            let extra_check = extra.clone();
            (
                vec![PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind,
                    old_path: Some(extra),
                    new_path: None,
                    keeper_path: Some(keeper),
                    meta_json: None,

                    clash_style: None,
                }],
                Box::new(move || {
                    assert!(keeper_check.exists());
                    assert!(!extra_check.exists());
                }) as Box<dyn Fn()>,
            )
        }
        ChangeKind::CreateFolder => {
            let folder = tree.join("created");
            let folder_check = folder.clone();
            (
                vec![PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind,
                    old_path: None,
                    new_path: Some(folder),
                    keeper_path: None,
                    meta_json: None,

                    clash_style: None,
                }],
                Box::new(move || {
                    assert!(folder_check.is_dir());
                }) as Box<dyn Fn()>,
            )
        }
        ChangeKind::RemoveEmptyFolder => {
            let folder = tree.join("empty");
            fs::create_dir(&folder).unwrap();
            let folder_check = folder.clone();
            (
                vec![PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind,
                    old_path: Some(folder),
                    new_path: None,
                    keeper_path: None,
                    meta_json: None,

                    clash_style: None,
                }],
                Box::new(move || {
                    assert!(!folder_check.exists());
                }) as Box<dyn Fn()>,
            )
        }
        ChangeKind::WritePatch => {
            let from = tree.join("orig.txt");
            let keeper = tree.join("keep.txt");
            let to = tree.join("orig.txt.patch");
            let body = b"alpha beta gamma delta epsilon zeta eta theta iota kappa\n".repeat(40);
            fs::write(&keeper, &body).unwrap();
            let mut original = body.clone();
            original.extend_from_slice(b"edited line\n");
            fs::write(&from, &original).unwrap();
            let from_check = from.clone();
            let to_check = to.clone();
            let keeper_check = keeper.clone();
            (
                vec![PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind,
                    old_path: Some(from),
                    new_path: Some(to),
                    keeper_path: Some(keeper),
                    meta_json: None,

                    clash_style: None,
                }],
                Box::new(move || {
                    assert!(from_check.exists());
                    let patch = fs::read(&to_check).unwrap();
                    let header = dataman_analyze::parse_header(&patch).unwrap();
                    let keeper_bytes = fs::read(&keeper_check).unwrap();
                    let restored = dataman_analyze::restore_bytes(&keeper_bytes, &patch).unwrap();
                    assert_eq!(
                        dataman_analyze::sha256_hex(&restored),
                        header.original_sha256
                    );
                    assert!(patch.starts_with(b"DATAMAN-PATCH 1\n"));
                }) as Box<dyn Fn()>,
            )
        }
        ChangeKind::RemoveOldName
        | ChangeKind::RestoreFromTrash
        | ChangeKind::RestoreCopy
        | ChangeKind::RestorePatch => {
            unreachable!()
        }
    };
    let shown = create_plan(
        store,
        fs,
        CreatePlanRequest {
            kind: PlanKind::Organize,
            groups: Vec::new(),
            changes: changes.0,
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
    (shown.id, approved.digest, changes.1)
}

#[test]
fn watch_holds_back_an_edited_file_and_runs_the_rest() {
    let data = temp_dir("watch-data");
    let tree = temp_dir("watch-tree");
    let store = open_store(&data);
    let a = tree.join("a.txt");
    let b = tree.join("b.txt");
    let a2 = tree.join("a2.txt");
    let b2 = tree.join("b2.txt");
    fs::write(&a, b"aaa").unwrap();
    fs::write(&b, b"bbb").unwrap();
    let shown = create_plan(
        &store,
        &RealFs::new(),
        CreatePlanRequest {
            kind: PlanKind::Organize,
            groups: Vec::new(),
            changes: vec![
                PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind: ChangeKind::Rename,
                    old_path: Some(a.clone()),
                    new_path: Some(a2.clone()),
                    keeper_path: None,
                    meta_json: None,

                    clash_style: None,
                },
                PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind: ChangeKind::Rename,
                    old_path: Some(b.clone()),
                    new_path: Some(b2.clone()),
                    keeper_path: None,
                    meta_json: None,

                    clash_style: None,
                },
            ],
            allow_application: false,
            watch_folders: true,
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
    fs::write(&a, b"edited").unwrap();
    thread::sleep(Duration::from_millis(20));
    let report = commit_plan(
        &store,
        Arc::new(RealFs::new()),
        request_commit(&shown.id, &approved.digest),
        &CommitControl::new(),
    )
    .unwrap();
    assert!(a.exists());
    assert!(!a2.exists());
    assert!(!b.exists());
    assert_eq!(fs::read(&b2).unwrap(), b"bbb");
    assert!(report.files_skipped >= 1);
}

#[test]
fn watch_holds_back_a_moved_file_and_runs_the_rest() {
    let data = temp_dir("watch-moved-data");
    let tree = temp_dir("watch-moved-tree");
    let store = open_store(&data);
    let a = tree.join("a.txt");
    let b = tree.join("b.txt");
    let a2 = tree.join("a2.txt");
    let b2 = tree.join("b2.txt");
    let moved = tree.join("a-moved.txt");
    fs::write(&a, b"aaa").unwrap();
    fs::write(&b, b"bbb").unwrap();
    let shown = create_plan(
        &store,
        &RealFs::new(),
        CreatePlanRequest {
            kind: PlanKind::Organize,
            groups: Vec::new(),
            changes: vec![
                PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind: ChangeKind::Rename,
                    old_path: Some(a.clone()),
                    new_path: Some(a2.clone()),
                    keeper_path: None,
                    meta_json: None,

                    clash_style: None,
                },
                PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind: ChangeKind::Rename,
                    old_path: Some(b.clone()),
                    new_path: Some(b2.clone()),
                    keeper_path: None,
                    meta_json: None,

                    clash_style: None,
                },
            ],
            allow_application: false,
            watch_folders: true,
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
    fs::rename(&a, &moved).unwrap();
    thread::sleep(Duration::from_millis(20));
    let report = commit_plan(
        &store,
        Arc::new(RealFs::new()),
        request_commit(&shown.id, &approved.digest),
        &CommitControl::new(),
    )
    .unwrap();
    assert!(!a.exists());
    assert!(moved.exists());
    assert_eq!(fs::read(&moved).unwrap(), b"aaa");
    assert!(!a2.exists());
    assert!(!b.exists());
    assert_eq!(fs::read(&b2).unwrap(), b"bbb");
    assert!(report.files_skipped >= 1);
}

#[test]
fn watch_holds_back_a_deleted_file_and_runs_the_rest() {
    let data = temp_dir("watch-deleted-data");
    let tree = temp_dir("watch-deleted-tree");
    let store = open_store(&data);
    let a = tree.join("a.txt");
    let b = tree.join("b.txt");
    let a2 = tree.join("a2.txt");
    let b2 = tree.join("b2.txt");
    fs::write(&a, b"aaa").unwrap();
    fs::write(&b, b"bbb").unwrap();
    let shown = create_plan(
        &store,
        &RealFs::new(),
        CreatePlanRequest {
            kind: PlanKind::Organize,
            groups: Vec::new(),
            changes: vec![
                PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind: ChangeKind::Rename,
                    old_path: Some(a.clone()),
                    new_path: Some(a2.clone()),
                    keeper_path: None,
                    meta_json: None,

                    clash_style: None,
                },
                PlanChangeDraft {
                    group: None,
                    depends_on_sequence: None,
                    kind: ChangeKind::Rename,
                    old_path: Some(b.clone()),
                    new_path: Some(b2.clone()),
                    keeper_path: None,
                    meta_json: None,

                    clash_style: None,
                },
            ],
            allow_application: false,
            watch_folders: true,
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
    fs::remove_file(&a).unwrap();
    thread::sleep(Duration::from_millis(20));
    let report = commit_plan(
        &store,
        Arc::new(RealFs::new()),
        request_commit(&shown.id, &approved.digest),
        &CommitControl::new(),
    )
    .unwrap();
    assert!(!a.exists());
    assert!(!a2.exists());
    assert!(!b.exists());
    assert_eq!(fs::read(&b2).unwrap(), b"bbb");
    assert!(report.files_skipped >= 1);
}

#[test]
fn dropped_watch_events_still_caught_by_recheck() {
    let data = temp_dir("drop-watch-data");
    let tree = temp_dir("drop-watch-tree");
    let store = open_store(&data);
    let (id, digest, from, to) = make_rename_plan(&store, &tree);
    fs::write(&from, b"changed-after-approve").unwrap();
    let control = CommitControl::new();
    control.drop_watch_events();
    let report = commit_plan(
        &store,
        Arc::new(RealFs::new()),
        request_commit(&id, &digest),
        &control,
    )
    .unwrap();
    assert!(from.exists());
    assert!(!to.exists());
    assert!(report.files_skipped >= 1);
}

#[test]
fn dropped_events_still_caught_by_recheck() {
    let data = temp_dir("drop-data");
    let tree = temp_dir("drop-tree");
    let store = open_store(&data);
    let (id, digest, from, to) = make_rename_plan(&store, &tree);
    fs::write(&from, b"changed-after-approve").unwrap();
    let report = commit_plan(
        &store,
        Arc::new(RealFs::new()),
        CommitRequest {
            id: Some(id),
            approve_digest: Some(digest),
            no_watch: true,
            resume: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
        &CommitControl::new(),
    )
    .unwrap();
    assert!(from.exists());
    assert!(!to.exists());
    assert!(report.files_skipped >= 1);
}

#[test]
fn own_rename_is_not_treated_as_an_outside_edit() {
    let data = temp_dir("own-data");
    let tree = temp_dir("own-tree");
    let store = open_store(&data);
    let (id, digest, from, to) = make_rename_plan(&store, &tree);
    let report = commit_plan(
        &store,
        Arc::new(RealFs::new()),
        request_commit(&id, &digest),
        &CommitControl::new(),
    )
    .unwrap();
    assert!(!from.exists());
    assert!(to.exists());
    assert_eq!(report.files_changed, 1);
    let shown = show_plan(
        &store,
        PlanShowRequest {
            id: Some(id),
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
            record: false,
        },
    )
    .unwrap();
    assert_eq!(shown.state, "committed");
}

#[test]
fn new_files_are_left_alone() {
    let data = temp_dir("new-data");
    let tree = temp_dir("new-tree");
    let store = open_store(&data);
    let (id, digest, from, to) = make_rename_plan(&store, &tree);
    let extra = tree.join("fresh.txt");
    fs::write(&extra, b"new").unwrap();
    commit_plan(
        &store,
        Arc::new(RealFs::new()),
        request_commit(&id, &digest),
        &CommitControl::new(),
    )
    .unwrap();
    assert!(extra.exists());
    assert!(!from.exists());
    assert!(to.exists());
}

#[test]
fn keeper_must_be_confirmed_before_delete() {
    let data = temp_dir("keeper-data");
    let tree = temp_dir("keeper-tree");
    let store = open_store(&data);
    let keeper = tree.join("keep.txt");
    let extra = tree.join("dup.txt");
    fs::write(&keeper, b"same").unwrap();
    fs::write(&extra, b"same").unwrap();
    let shown = create_plan(
        &store,
        &RealFs::new(),
        CreatePlanRequest {
            kind: PlanKind::Deduplicate,
            groups: Vec::new(),
            changes: vec![PlanChangeDraft {
                group: None,
                depends_on_sequence: None,
                kind: ChangeKind::DeletePermanently,
                old_path: Some(extra.clone()),
                new_path: None,
                keeper_path: Some(keeper.clone()),
                meta_json: None,

                clash_style: None,
            }],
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
    fs::remove_file(&keeper).unwrap();
    let report = commit_plan(
        &store,
        Arc::new(RealFs::new()),
        request_commit(&shown.id, &approved.digest),
        &CommitControl::new(),
    )
    .unwrap();
    assert!(extra.exists());
    assert!(report.files_skipped >= 1);
}

#[test]
fn system_files_are_never_changed() {
    let data = temp_dir("system-data");
    let store = open_store(&data);
    let error = create_plan(
        &store,
        &RealFs::new(),
        CreatePlanRequest {
            kind: PlanKind::Organize,
            groups: Vec::new(),
            changes: vec![PlanChangeDraft {
                group: None,
                depends_on_sequence: None,
                kind: ChangeKind::Rename,
                old_path: Some(PathBuf::from("/etc/passwd")),
                new_path: Some(PathBuf::from("/tmp/passwd")),
                keeper_path: None,
                meta_json: None,

                clash_style: None,
            }],
            allow_application: false,
            watch_folders: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
            extra_config: None,
            command: None,
        },
    )
    .unwrap_err();
    assert!(matches!(error, EngineError::Safety { .. }));
}

#[test]
fn folder_watch_sees_an_edit() {
    let tree = temp_dir("watch-fs");
    let file = tree.join("a.txt");
    fs::write(&file, b"one").unwrap();
    let fs = RealFs::new();
    let watch = FolderWatch::start(&fs, std::slice::from_ref(&tree)).unwrap();
    fs::write(&file, b"two-two").unwrap();
    let poll = watch.poll(&fs).unwrap();
    assert!(
        poll.events.iter().any(|event| event.path == file),
        "{poll:?}"
    );
}

#[test]
fn remove_old_name_requires_the_new_name() {
    let data = temp_dir("oldname-data");
    let tree = temp_dir("oldname-tree");
    let store = open_store(&data);
    let from = tree.join("old.txt");
    let to = tree.join("new.txt");
    fs::write(&from, b"same-file").unwrap();
    fs::hard_link(&from, &to).unwrap();
    let shown = create_plan(
        &store,
        &RealFs::new(),
        CreatePlanRequest {
            kind: PlanKind::Organize,
            groups: Vec::new(),
            changes: vec![PlanChangeDraft {
                group: None,
                depends_on_sequence: None,
                kind: ChangeKind::RemoveOldName,
                old_path: Some(from.clone()),
                new_path: Some(to.clone()),
                keeper_path: None,
                meta_json: None,

                clash_style: None,
            }],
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
    commit_plan(
        &store,
        Arc::new(RealFs::new()),
        request_commit(&shown.id, &approved.digest),
        &CommitControl::new(),
    )
    .unwrap();
    assert!(!from.exists());
    assert!(to.exists());
}

#[test]
fn plan_operations_are_recorded() {
    let data = temp_dir("record-data");
    let tree = temp_dir("record-tree");
    let store = open_store(&data);
    let (id, digest, _, _) = make_rename_plan(&store, &tree);
    commit_plan(
        &store,
        Arc::new(RealFs::new()),
        request_commit(&id, &digest),
        &CommitControl::new(),
    )
    .unwrap();
    let count = store.journal().reader().unwrap().operation_count().unwrap();
    assert!(count >= 3, "create, approve and commit, got {count}");
}
