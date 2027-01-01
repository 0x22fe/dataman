//! Integration stall test: hanging files, slow home load, keys still respond.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dataman::tui_host::TuiHost;
use dataman_locale::{Language, Locale};
use dataman_platform::{Fault, FaultFs, FaultKind, FsOp, RealFs};
use dataman_store::{DataDir, Store};
use dataman_tui::{
    App, Screen, UiBackend, UiCatalogRequest, UiCommand, UiDedupePlan, UiDedupeSet, draw_test,
    step_test, test_theme,
};

fn temp_dir(label: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "dataman-stall-{label}-{}-{nanos}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn hanging_catalog_does_not_stall_the_ui() {
    let data = temp_dir("data");
    let tree = temp_dir("tree");
    fs::write(tree.join("a.txt"), b"hello").unwrap();
    let store = Store::open(DataDir::open_at(&data).unwrap()).unwrap();
    let fs = FaultFs::new(RealFs::new());
    fs.push(Fault {
        op: Some(FsOp::ReadDir),
        kind: FaultKind::Hang,
    });
    fs.push(Fault {
        op: Some(FsOp::Metadata),
        kind: FaultKind::Hang,
    });
    let host = TuiHost::start(store, Arc::new(fs), "0.1.0".to_string());
    host.try_command(UiCommand::StartCatalog(UiCatalogRequest {
        roots: vec![tree.display().to_string()],
        exclude_classes: Vec::new(),
        archives: "off".to_string(),
        metadata_only: false,
        include_system: true,
        include_application: true,
        resume: false,
    }))
    .unwrap();

    let mut app = App::new(Locale::load(Language::En).unwrap());
    app.screen = Screen::Progress;
    app.status = "resume-seen".to_string();
    let theme = test_theme();
    app.poll(&host);
    draw_test(&app, &theme, 80, 24).unwrap();
    for key in ["p", "?", "esc"] {
        let started = Instant::now();
        let _ = step_test(&mut app, &host, key, &theme).unwrap();
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "key {key} took {:?}",
            started.elapsed()
        );
    }
    app.screen = Screen::DedupeReview;
    app.snapshot.dedupe = Some(UiDedupePlan {
        id: "plan".to_string(),
        digest: "digest".to_string(),
        approved: false,
        sets: vec![UiDedupeSet {
            title: "near".to_string(),
            reason: "near".to_string(),
            copies: 2,
            size: 8192,
            names: vec![
                tree.join("a.txt").display().to_string(),
                tree.join("b.txt").display().to_string(),
            ],
            kept: vec![true, false],
            keep_all: false,
            preview: Vec::new(),
        }],
        removals: 1,
        empty_files: 0,
    });
    let started = Instant::now();
    let _ = step_test(&mut app, &host, "p", &theme).unwrap();
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "review p took {:?}",
        started.elapsed()
    );
    app.screen = Screen::Home;
    let started = Instant::now();
    host.cancel_now();
    app.on_key("q", &host);
    assert!(app.quit);
    assert!(started.elapsed() < Duration::from_secs(2));
}
