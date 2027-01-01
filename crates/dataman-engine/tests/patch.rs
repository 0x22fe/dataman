//! Byte-exact patches: create, verify, restore, list, keeper protection.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dataman_engine::{
    CommitControl, CommitRequest, DedupeRemoval, PatchCreateRequest, PatchRestoreRequest,
    approve_plan, commit_plan, create_patch_plan, create_restore_plan, list_patches,
    verify_patches,
};
use dataman_model::{ApprovalChannel, OperationSource};
use dataman_platform::RealFs;
use dataman_store::{DataDir, Store};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("dataman-patch-{label}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn open_store(dir: &Path) -> Store {
    Store::open(DataDir::open_at(dir).unwrap()).unwrap()
}

fn similar_pair(tree: &Path) -> (PathBuf, PathBuf, Vec<u8>) {
    let keeper = tree.join("keep.txt");
    let original = tree.join("edit.txt");
    let body = b"alpha beta gamma delta epsilon zeta eta theta iota kappa lambda\n".repeat(80);
    fs::write(&keeper, &body).unwrap();
    let mut edited = body;
    edited.extend_from_slice(b"extra line that was edited\n");
    fs::write(&original, &edited).unwrap();
    (original, keeper, edited)
}

fn commit_id(store: &Store, id: &str, digest: &str) {
    let approved = approve_plan(
        store,
        Some(id),
        ApprovalChannel::Cli,
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    assert_eq!(approved.digest, digest);
    commit_plan(
        store,
        Arc::new(RealFs::with_trash_root(
            store.data_dir().root().join("trash"),
        )),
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
    .unwrap();
}

#[test]
fn create_commit_restore_round_trip() {
    let data = temp_dir("round-data");
    let tree = temp_dir("round-tree");
    let (original, keeper, bytes) = similar_pair(&tree);
    let store = open_store(&data);
    let report = create_patch_plan(
        &store,
        Arc::new(RealFs::new()),
        PatchCreateRequest {
            original: original.clone(),
            keeper: keeper.clone(),
            force: false,
            removal: DedupeRemoval::Trash,
            watch_folders: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    assert!(report.saving_bytes >= 4096);
    assert!(original.exists(), "plan creation must not touch disk files");
    commit_id(&store, &report.plan.id, &report.plan.digest);
    assert!(!original.exists());
    let patch = PathBuf::from(&report.patch);
    assert!(patch.exists());
    let listed = list_patches(&store, OperationSource::Cli, "0.1.0").unwrap();
    assert_eq!(listed.patches.len(), 1);
    let verified = verify_patches(
        &store,
        &RealFs::new(),
        Some(&patch),
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    assert!(verified.failed.is_empty(), "{verified:?}");
    if !report.clone {
        assert!(
            verified
                .warnings
                .iter()
                .any(|line| line.contains("can't be restored")),
            "{verified:?}"
        );
    }
    let restore = create_restore_plan(
        &store,
        Arc::new(RealFs::new()),
        PatchRestoreRequest {
            patch: patch.clone(),
            watch_folders: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    commit_id(&store, &restore.plan.id, &restore.plan.digest);
    assert_eq!(fs::read(&original).unwrap(), bytes);
    assert!(!patch.exists());
}

#[test]
fn small_saving_is_refused_without_force() {
    let data = temp_dir("small-data");
    let tree = temp_dir("small-tree");
    fs::write(tree.join("keep.txt"), b"hello world hello world").unwrap();
    fs::write(tree.join("edit.txt"), b"hello world hello there").unwrap();
    let store = open_store(&data);
    let error = create_patch_plan(
        &store,
        Arc::new(RealFs::new()),
        PatchCreateRequest {
            original: tree.join("edit.txt"),
            keeper: tree.join("keep.txt"),
            force: false,
            removal: DedupeRemoval::Trash,
            watch_folders: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap_err();
    assert!(error.to_string().contains("saves") || error.to_string().contains("overlap"));
}

#[test]
fn sensitive_files_are_never_patched() {
    let data = temp_dir("sens-data");
    let tree = temp_dir("sens-tree");
    let body = b"alpha beta gamma delta epsilon zeta eta theta iota kappa lambda\n".repeat(80);
    fs::write(tree.join("id_rsa"), &body).unwrap();
    fs::write(tree.join("keep.txt"), &body).unwrap();
    let store = open_store(&data);
    let error = create_patch_plan(
        &store,
        Arc::new(RealFs::new()),
        PatchCreateRequest {
            original: tree.join("id_rsa"),
            keeper: tree.join("keep.txt"),
            force: true,
            removal: DedupeRemoval::Trash,
            watch_folders: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap_err();
    assert!(error.to_string().contains("sensitive"));
}

#[test]
fn keeper_with_dependent_patch_is_not_removed() {
    let data = temp_dir("keep-data");
    let tree = temp_dir("keep-tree");
    let (original, keeper, _) = similar_pair(&tree);
    let store = open_store(&data);
    let report = create_patch_plan(
        &store,
        Arc::new(RealFs::new()),
        PatchCreateRequest {
            original,
            keeper: keeper.clone(),
            force: false,
            removal: DedupeRemoval::Trash,
            watch_folders: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    commit_id(&store, &report.plan.id, &report.plan.digest);
    let shown = dataman_engine::create_plan(
        &store,
        &RealFs::new(),
        dataman_engine::CreatePlanRequest {
            kind: dataman_model::PlanKind::Deduplicate,
            groups: Vec::new(),
            changes: vec![dataman_engine::PlanChangeDraft {
                group: None,
                depends_on_sequence: None,
                kind: dataman_model::ChangeKind::DeletePermanently,
                old_path: Some(keeper.clone()),
                new_path: None,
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
    commit_id(&store, &shown.id, &shown.digest);
    assert!(keeper.exists(), "keeper with a dependent patch must stay");
}

#[test]
fn restore_works_without_the_database_header() {
    let data = temp_dir("nodb-data");
    let tree = temp_dir("nodb-tree");
    let (original, keeper, bytes) = similar_pair(&tree);
    let store = open_store(&data);
    let report = create_patch_plan(
        &store,
        Arc::new(RealFs::new()),
        PatchCreateRequest {
            original: original.clone(),
            keeper: keeper.clone(),
            force: false,
            removal: DedupeRemoval::Trash,
            watch_folders: false,
            source: OperationSource::Cli,
            app_version: "0.1.0".to_string(),
        },
    )
    .unwrap();
    commit_id(&store, &report.plan.id, &report.plan.digest);
    let patch = fs::read(&report.patch).unwrap();
    let header = dataman_analyze::parse_header(&patch).unwrap();
    let restored = dataman_analyze::restore_bytes(&fs::read(&keeper).unwrap(), &patch).unwrap();
    assert_eq!(restored, bytes);
    assert_eq!(header.original_name, "edit.txt");
}

#[test]
fn damaged_patch_fails_verify() {
    let data = temp_dir("bad-data");
    let tree = temp_dir("bad-tree");
    let patch = tree.join("broken.patch");
    fs::write(&patch, b"DATAMAN-PATCH 1\noriginal-name: x\n").unwrap();
    let store = open_store(&data);
    let report = verify_patches(
        &store,
        &RealFs::new(),
        Some(&patch),
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    assert_eq!(report.failed.len(), 1);
}
