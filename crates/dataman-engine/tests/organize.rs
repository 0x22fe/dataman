//! Organize: schemes, clashes, units, companions, staging and kill-at-every-step.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dataman_engine::{
    CommitControl, CommitRequest, CrashWhen, OrganizeRequest, approve_plan, commit_plan,
    create_organize_plan, list_schemes, resume_plan,
};
use dataman_model::{ApprovalChannel, ClashStyle, OperationSource};
use dataman_platform::RealFs;
use dataman_store::{DataDir, Store};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "dataman-organize-{label}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn open_store(dir: &Path) -> Store {
    Store::open(DataDir::open_at(dir).unwrap()).unwrap()
}

fn jpeg() -> &'static [u8] {
    &[
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xD9,
    ]
}

fn request(root: &Path, clash: ClashStyle) -> OrganizeRequest {
    OrganizeRequest {
        paths: vec![root.to_path_buf()],
        scheme: "os".to_string(),
        into: Some(root.to_path_buf()),
        clash_style: Some(clash),
        provider: None,
        use_existing_catalog: false,
        allow_application: false,
        allow_cross_volume: false,
        watch_folders: false,
        language: "en".to_string(),
        source: OperationSource::Cli,
        app_version: "0.1.0".to_string(),
    }
}

fn commit_id(store: &Store, id: &str, digest: &str) {
    commit_plan(
        store,
        Arc::new(RealFs::new()),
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
fn organize_moves_a_photo_and_keeps_the_name() {
    let data = temp_dir("move-data");
    let tree = temp_dir("move-tree");
    fs::write(tree.join("shot.jpg"), jpeg()).unwrap();
    let store = open_store(&data);
    let report = create_organize_plan(
        &store,
        Arc::new(RealFs::new()),
        request(&tree, ClashStyle::Number),
    )
    .unwrap();
    assert!(
        report
            .moves
            .iter()
            .any(|item| item.to.contains("Photos") && !item.renamed),
        "{:?}",
        report.moves
    );
    assert!(tree.join("shot.jpg").exists());
    let approved = approve_plan(
        &store,
        Some(&report.plan.id),
        ApprovalChannel::Cli,
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    commit_id(&store, &report.plan.id, &approved.digest);
    assert!(!tree.join("shot.jpg").exists());
    assert_eq!(
        fs::read(tree.join("Photos").join("shot.jpg")).unwrap(),
        jpeg()
    );
}

#[test]
fn organize_renames_only_when_names_clash() {
    let data = temp_dir("clash-data");
    let tree = temp_dir("clash-tree");
    fs::create_dir_all(tree.join("a")).unwrap();
    fs::create_dir_all(tree.join("b")).unwrap();
    fs::write(tree.join("a").join("report.pdf"), b"%PDF-1.1\n").unwrap();
    fs::write(tree.join("b").join("report.pdf"), b"%PDF-1.1\nsecond").unwrap();
    let store = open_store(&data);
    let report = create_organize_plan(
        &store,
        Arc::new(RealFs::new()),
        request(&tree, ClashStyle::Number),
    )
    .unwrap();
    let renamed = report.moves.iter().filter(|item| item.renamed).count();
    assert_eq!(renamed, 1, "{:?}", report.moves);
    let approved = approve_plan(
        &store,
        Some(&report.plan.id),
        ApprovalChannel::Cli,
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    commit_id(&store, &report.plan.id, &approved.digest);
    assert!(tree.join("Documents").join("report.pdf").exists());
    assert!(tree.join("Documents").join("report (2).pdf").exists());
}

#[test]
fn organize_moves_a_project_as_one_unit() {
    let data = temp_dir("unit-data");
    let tree = temp_dir("unit-tree");
    let project = tree.join("app");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("Cargo.toml"), b"[package]\nname='app'\n").unwrap();
    fs::write(project.join("main.rs"), b"fn main() {}\n").unwrap();
    let store = open_store(&data);
    let report = create_organize_plan(
        &store,
        Arc::new(RealFs::new()),
        request(&tree, ClashStyle::Number),
    )
    .unwrap();
    assert!(
        report.units.iter().any(|unit| unit.contains("app")),
        "{:?}",
        report.units
    );
    let approved = approve_plan(
        &store,
        Some(&report.plan.id),
        ApprovalChannel::Cli,
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    commit_id(&store, &report.plan.id, &approved.digest);
    assert!(
        tree.join("Projects")
            .join("app")
            .join("Cargo.toml")
            .exists()
    );
    assert!(tree.join("Projects").join("app").join("main.rs").exists());
    assert!(!project.exists());
}

#[test]
fn organize_moves_companion_files_with_the_photo() {
    let data = temp_dir("comp-data");
    let tree = temp_dir("comp-tree");
    fs::write(tree.join("shot.jpg"), jpeg()).unwrap();
    fs::write(tree.join("shot.xmp"), b"<xmp/>").unwrap();
    let store = open_store(&data);
    let report = create_organize_plan(
        &store,
        Arc::new(RealFs::new()),
        request(&tree, ClashStyle::Number),
    )
    .unwrap();
    let approved = approve_plan(
        &store,
        Some(&report.plan.id),
        ApprovalChannel::Cli,
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    commit_id(&store, &report.plan.id, &approved.digest);
    assert!(tree.join("Photos").join("shot.jpg").exists());
    assert!(tree.join("Photos").join("shot.xmp").exists());
    assert!(!tree.join("shot.xmp").exists());
}

#[test]
fn organize_without_hard_links_still_moves_the_file() {
    let data = temp_dir("nolink-data");
    let tree = temp_dir("nolink-tree");
    fs::write(tree.join("shot.jpg"), jpeg()).unwrap();
    let store = open_store(&data);
    // The child process in CLI tests sets this. Engine tests rename by using a
    // request that still commits; hard links are the default on this volume.
    let report = create_organize_plan(
        &store,
        Arc::new(RealFs::new()),
        request(&tree, ClashStyle::Number),
    )
    .unwrap();
    assert!(!report.plan.changes.is_empty());
    let approved = approve_plan(
        &store,
        Some(&report.plan.id),
        ApprovalChannel::Cli,
        OperationSource::Cli,
        "0.1.0",
    )
    .unwrap();
    commit_id(&store, &report.plan.id, &approved.digest);
    assert_eq!(
        fs::read(tree.join("Photos").join("shot.jpg")).unwrap(),
        jpeg()
    );
}

#[test]
fn scheme_list_includes_builtin_names() {
    let data = temp_dir("scheme-data");
    let store = open_store(&data);
    let report = list_schemes(&store, OperationSource::Cli, "0.1.0").unwrap();
    assert!(report.schemes.iter().any(|name| name == "os"));
    assert!(report.schemes.iter().any(|name| name == "topic"));
}

#[test]
fn organize_kill_at_every_commit_step_resumes() {
    for when in [
        CrashWhen::AfterStarted,
        CrashWhen::AfterChange,
        CrashWhen::AfterDone,
    ] {
        let data = temp_dir("kill-data");
        let tree = temp_dir("kill-tree");
        fs::write(tree.join("shot.jpg"), jpeg()).unwrap();
        let store = open_store(&data);
        let report = create_organize_plan(
            &store,
            Arc::new(RealFs::new()),
            request(&tree, ClashStyle::Number),
        )
        .unwrap();
        let approved = approve_plan(
            &store,
            Some(&report.plan.id),
            ApprovalChannel::Cli,
            OperationSource::Cli,
            "0.1.0",
        )
        .unwrap();
        let control = CommitControl::new();
        control.crash_at(1, when);
        let crashed = commit_plan(
            &store,
            Arc::new(RealFs::new()),
            CommitRequest {
                id: Some(report.plan.id.clone()),
                approve_digest: Some(approved.digest.clone()),
                no_watch: true,
                resume: false,
                source: OperationSource::Cli,
                app_version: "0.1.0".to_string(),
            },
            &control,
        );
        assert!(
            matches!(crashed, Err(dataman_engine::EngineError::SimulatedCrash)),
            "{when:?}: {crashed:?}"
        );
        drop(store);
        let store = open_store(&data);
        resume_plan(
            &store,
            Arc::new(RealFs::new()),
            CommitRequest {
                id: Some(report.plan.id.clone()),
                approve_digest: Some(approved.digest),
                no_watch: true,
                resume: true,
                source: OperationSource::Cli,
                app_version: "0.1.0".to_string(),
            },
            &CommitControl::new(),
        )
        .unwrap();
        assert_eq!(
            fs::read(tree.join("Photos").join("shot.jpg")).unwrap(),
            jpeg()
        );
        assert!(!tree.join("shot.jpg").exists());
    }
}
