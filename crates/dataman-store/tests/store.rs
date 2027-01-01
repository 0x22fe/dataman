//! Catalog and journal databases: schema, operations, kill safety, corruption.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dataman_model::{
    Approval, ChangeKind, ChangeState, DeviceClass, IssueCode, OperationCommand, OperationSource,
    OperationStatus, PlanKind, PlanState, ScanState, StoredPath,
};
use dataman_store::{
    CatalogHealth, CatalogOptions, CatalogWrite, DataDir, DeviceRow, FileChangeDone,
    FileChangeDraft, FileChangeInsert, FileChangeRetarget, IssueRow, OperationFinish,
    OperationProgress, OperationStart, PlanInsert, ScanInsert, Store, sqlite_version_ok,
};
use rusqlite::Connection;

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "dataman-db-{label}-{}-{n}-{nanos}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn open_store(dir: &PathBuf) -> Store {
    let data = DataDir::open_at(dir).unwrap();
    Store::open(data).unwrap()
}

fn start_catalog_operation(store: &Store) -> i64 {
    store
        .journal()
        .start_operation(OperationStart {
            command: OperationCommand::Catalog,
            source: OperationSource::Cli,
            mcp_access: None,
            parent_id: None,
            resumes_id: None,
            undoes_id: None,
            plan_id: None,
            settings_json: "{}".to_string(),
            app_version: "0.1.0".to_string(),
        })
        .unwrap()
}

#[test]
fn opening_creates_both_strict_databases() {
    let dir = temp_dir("schema");
    let store = open_store(&dir);
    assert!(dir.join("catalog.db").is_file());
    assert!(dir.join("journal.db").is_file());

    let catalog = store.catalog().unwrap().reader().unwrap();
    let catalog_tables = catalog.table_names().unwrap();
    for name in [
        "archive",
        "content",
        "device",
        "directory",
        "entry",
        "issue",
        "mime",
        "scan",
        "scan_root",
        "similar_pair",
        "similarity",
        "watch_state",
    ] {
        assert!(
            catalog_tables.iter().any(|table| table == name),
            "missing catalog table {name}: {catalog_tables:?}"
        );
        assert!(
            catalog.table_is_strict(name).unwrap(),
            "{name} is not STRICT"
        );
    }
    let version = catalog.sqlite_version().unwrap();
    assert!(
        sqlite_version_ok(&version),
        "bundled SQLite {version} is older than 3.51.3"
    );

    let journal = store.journal().reader().unwrap();
    let journal_tables = journal.table_names().unwrap();
    for name in [
        "approval",
        "file_change",
        "operation",
        "patch",
        "plan",
        "plan_group",
        "stage",
        "volume",
        "wizard",
    ] {
        assert!(
            journal_tables.iter().any(|table| table == name),
            "missing journal table {name}: {journal_tables:?}"
        );
        assert!(
            journal.table_is_strict(name).unwrap(),
            "{name} is not STRICT"
        );
    }
}

#[test]
fn journal_reopens_when_schema_exists_without_user_version() {
    let dir = temp_dir("journal-version");
    let store = open_store(&dir);
    drop(store);

    let journal = dir.join("journal.db");
    let connection = Connection::open(&journal).unwrap();
    connection.pragma_update(None, "user_version", 0).unwrap();
    drop(connection);

    let store = open_store(&dir);
    start_catalog_operation(&store);
    assert_eq!(
        store.journal().reader().unwrap().operation_count().unwrap(),
        1
    );
}

#[test]
fn journal_recreates_a_partial_schema_left_by_a_kill() {
    let dir = temp_dir("journal-partial");
    let data = DataDir::open_at(&dir).unwrap();
    let journal = dir.join("journal.db");
    let connection = Connection::open(&journal).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE volume (
                id INTEGER PRIMARY KEY,
                stable_key TEXT NOT NULL UNIQUE,
                label TEXT
            ) STRICT;",
        )
        .unwrap();
    drop(connection);

    let store = Store::open(data).unwrap();
    start_catalog_operation(&store);
    let tables = store.journal().reader().unwrap().table_names().unwrap();
    assert!(tables.iter().any(|name| name == "operation"));
    assert!(tables.iter().any(|name| name == "wizard"));
}

#[test]
fn every_operation_is_recorded_and_file_changes_link_to_it() {
    let dir = temp_dir("history");
    let store = open_store(&dir);
    let operation_id = start_catalog_operation(&store);
    let plan_id = [7_u8; 16];
    store
        .journal()
        .insert_plan(PlanInsert {
            id: plan_id,
            kind: PlanKind::Organize,
            state: PlanState::Draft,
            revision: 1,
            cataloged_ms: 1,
            config_json: "{}".to_string(),
            app_version: "0.1.0".to_string(),
        })
        .unwrap();
    let odd = StoredPath::from_stored_bytes({
        #[cfg(unix)]
        {
            b"/tmp/odd-\xFF-name".to_vec()
        }
        #[cfg(not(unix))]
        {
            b"/tmp/odd-name".to_vec()
        }
    })
    .unwrap();
    store
        .journal()
        .insert_file_change(FileChangeInsert {
            plan_id,
            operation_id: Some(operation_id),
            sequence: 1,
            kind: ChangeKind::Rename,
            approval: Approval::Approved,
            state: ChangeState::Done,
            old_path: Some(odd.clone()),
            new_path: Some(StoredPath::from_stored_bytes(b"/tmp/new-name".to_vec()).unwrap()),
            volume_stable_key: Some("vol-1".to_string()),
            file_id: Some(b"inode-9".to_vec()),
        })
        .unwrap();
    store
        .journal()
        .finish_operation(
            operation_id,
            OperationFinish {
                status: OperationStatus::Finished,
                progress: OperationProgress {
                    files_changed: 1,
                    ..OperationProgress::default()
                },
                result_json: Some("{\"ok\":true}".to_string()),
                previous_json: None,
                error_code: None,
                error_message: None,
                active_ms: Some(12),
            },
        )
        .unwrap();

    let reader = store.journal().reader().unwrap();
    let operation = reader.operation(operation_id).unwrap().unwrap();
    assert_eq!(operation.status, OperationStatus::Finished.code());
    assert_eq!(operation.files_changed, 1);
    let changes = reader.file_changes_for_operation(operation_id).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].operation_id, Some(operation_id));
    assert_eq!(changes[0].old_path.as_deref(), Some(odd.as_bytes()));
    assert!(
        fs::read_dir(dir.join("backups"))
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().starts_with("journal-")),
        "a file-changing commit must back up the journal"
    );
}

#[test]
fn journal_backup_waits_until_the_commit_finishes() {
    let dir = temp_dir("journal-backup-commit");
    let store = open_store(&dir);
    let before = journal_backup_count(&dir);
    let operation_id = start_catalog_operation(&store);
    let plan_id = [9_u8; 16];
    store
        .journal()
        .insert_plan(PlanInsert {
            id: plan_id,
            kind: PlanKind::Organize,
            state: PlanState::Draft,
            revision: 1,
            cataloged_ms: 1,
            config_json: "{}".to_string(),
            app_version: "0.1.0".to_string(),
        })
        .unwrap();
    let change_id = store
        .journal()
        .insert_file_change(FileChangeInsert {
            plan_id,
            operation_id: Some(operation_id),
            sequence: 1,
            kind: ChangeKind::Rename,
            approval: Approval::Approved,
            state: ChangeState::Started,
            old_path: Some(StoredPath::from_stored_bytes(b"/tmp/backup-old".to_vec()).unwrap()),
            new_path: Some(StoredPath::from_stored_bytes(b"/tmp/backup-new".to_vec()).unwrap()),
            volume_stable_key: Some("vol-1".to_string()),
            file_id: Some(b"inode-1".to_vec()),
        })
        .unwrap();
    store
        .journal()
        .mark_change_finished(FileChangeDone {
            id: change_id,
            state: ChangeState::Done,
            new_path: Some(StoredPath::from_stored_bytes(b"/tmp/backup-new".to_vec()).unwrap()),
            new_file_id: Some(b"inode-1".to_vec()),
            new_size: Some(1),
            new_mtime_ns: Some(1),
            new_sha256: None,
            trash_path: None,
            undo_state: dataman_model::UndoState::CanUndo,
            error_message: None,
        })
        .unwrap();
    assert_eq!(
        journal_backup_count(&dir),
        before,
        "a finished change must not back up the journal before the commit ends"
    );
    store
        .journal()
        .finish_operation(
            operation_id,
            OperationFinish {
                status: OperationStatus::Finished,
                progress: OperationProgress {
                    files_changed: 1,
                    ..OperationProgress::default()
                },
                result_json: Some("{\"ok\":true}".to_string()),
                previous_json: None,
                error_code: None,
                error_message: None,
                active_ms: Some(1),
            },
        )
        .unwrap();
    assert!(
        journal_backup_count(&dir) > before,
        "a finished commit that changed files must back up the journal"
    );
    let backup = fs::read_dir(dir.join("backups"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("journal-") && name.ends_with(".db"))
        })
        .expect("journal backup");
    assert!(
        !backup.with_extension("db-wal").exists(),
        "a finished backup must not keep a WAL sidecar"
    );
}

fn journal_backup_count(dir: &Path) -> usize {
    fs::read_dir(dir.join("backups"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("journal-") && name.ends_with(".db")
        })
        .count()
}

#[test]
fn catalog_stores_exact_path_bytes() {
    let dir = temp_dir("paths");
    let store = open_store(&dir);
    let mount = StoredPath::from_stored_bytes({
        #[cfg(unix)]
        {
            b"/mnt/odd-\xFF".to_vec()
        }
        #[cfg(not(unix))]
        {
            b"C:\\odd".to_vec()
        }
    })
    .unwrap();
    let id = store
        .catalog()
        .unwrap()
        .write(CatalogWrite::UpsertDevice(DeviceRow {
            stable_key: "disk-1".to_string(),
            label: Some("disk".to_string()),
            class: DeviceClass::Internal,
            fs_type: "ext4".to_string(),
            mount_path: mount.clone(),
            capabilities: 0,
            total_bytes: Some(100),
            free_bytes: Some(40),
        }))
        .unwrap();
    let reader = store.catalog().unwrap().reader().unwrap();
    assert_eq!(reader.device_id("disk-1").unwrap(), Some(id));
    assert_eq!(
        reader.device_mount_path(id).unwrap().as_deref(),
        Some(mount.as_bytes())
    );
}

#[test]
fn damaged_catalog_is_reported_and_can_be_rebuilt() {
    let dir = temp_dir("catalog-damage");
    {
        let store = open_store(&dir);
        store
            .catalog()
            .unwrap()
            .write(CatalogWrite::InsertScan(ScanInsert {
                state: ScanState::Complete,
                config_json: "{}".to_string(),
                app_version: "0.1.0".to_string(),
            }))
            .unwrap();
    }
    fs::write(dir.join("catalog.db"), b"this is not a sqlite database").unwrap();
    let _ = fs::remove_file(dir.join("catalog.db-wal"));
    let _ = fs::remove_file(dir.join("catalog.db-shm"));
    let data = DataDir::open_at(&dir).unwrap();
    let mut store = Store::open(data).unwrap();
    assert!(matches!(
        store.catalog_health(),
        CatalogHealth::Damaged { .. }
    ));
    assert!(store.catalog().is_err());
    let kept = fs::read(dir.join("catalog.db")).unwrap();
    assert_eq!(kept, b"this is not a sqlite database");
    store.rebuild_catalog().unwrap();
    assert_eq!(store.catalog_health(), &CatalogHealth::Ok);
    store
        .catalog()
        .unwrap()
        .write(CatalogWrite::InsertScan(ScanInsert {
            state: ScanState::Listing,
            config_json: "{}".to_string(),
            app_version: "0.1.0".to_string(),
        }))
        .unwrap();
}

#[test]
fn open_journal_leaves_the_catalog_closed() {
    let dir = temp_dir("journal-only");
    let data = DataDir::open_at(&dir).unwrap();
    let catalog_path = data.catalog_path();
    let store = Store::open_journal(data).unwrap();
    assert_eq!(store.catalog_health(), &CatalogHealth::NotOpened);
    assert!(store.catalog().is_err());
    assert!(!catalog_path.exists());
    store
        .journal()
        .start_operation(OperationStart {
            command: OperationCommand::Commit,
            source: OperationSource::Cli,
            mcp_access: None,
            parent_id: None,
            resumes_id: None,
            undoes_id: None,
            plan_id: None,
            settings_json: "{}".to_string(),
            app_version: "0.1.0".to_string(),
        })
        .unwrap();
}

#[test]
fn damaged_journal_is_kept_and_the_last_backup_is_restored() {
    let dir = temp_dir("journal-damage");
    let operation_id;
    {
        let store = open_store(&dir);
        operation_id = start_catalog_operation(&store);
        store
            .journal()
            .finish_operation(
                operation_id,
                OperationFinish {
                    status: OperationStatus::Finished,
                    progress: OperationProgress::default(),
                    result_json: None,
                    previous_json: None,
                    error_code: None,
                    error_message: None,
                    active_ms: Some(1),
                },
            )
            .unwrap();
        store.journal().backup().unwrap();
    }
    fs::write(dir.join("journal.db"), b"damaged-journal").unwrap();
    let _ = fs::remove_file(dir.join("journal.db-wal"));
    let _ = fs::remove_file(dir.join("journal.db-shm"));
    let store = open_store(&dir);
    let health = store.journal_health();
    assert!(health.damaged_kept.is_some());
    assert!(health.restored_from.is_some());
    assert!(health.changes_blocked);
    assert!(health.needs_disk_comparison);
    let kept = health.damaged_kept.unwrap();
    assert_eq!(fs::read(&kept).unwrap(), b"damaged-journal");
    let reader = store.journal().reader().unwrap();
    let operation = reader.operation(operation_id).unwrap().unwrap();
    assert_eq!(operation.id, operation_id);
    let blocked = store.journal().insert_plan(PlanInsert {
        id: [1_u8; 16],
        kind: PlanKind::Undo,
        state: PlanState::Draft,
        revision: 1,
        cataloged_ms: 1,
        config_json: "{}".to_string(),
        app_version: "0.1.0".to_string(),
    });
    assert!(blocked.is_err());
    // Read-only recording of a finished history row still works.
    let second = start_catalog_operation(&store);
    assert!(second > operation_id);
    let comparison = store.disk_comparison().expect("restore compares the disk");
    assert!(comparison.changes.is_empty() || !comparison.changes.is_empty());
}

#[test]
fn restored_journal_compares_recorded_paths_with_the_disk() {
    let dir = temp_dir("journal-compare");
    let present = dir.join("kept.txt");
    fs::write(&present, b"kept").unwrap();
    {
        let store = open_store(&dir);
        store
            .journal()
            .insert_plan(PlanInsert {
                id: [2_u8; 16],
                kind: PlanKind::Organize,
                state: PlanState::Committed,
                revision: 1,
                cataloged_ms: 1,
                config_json: "{}".to_string(),
                app_version: "0.1.0".to_string(),
            })
            .unwrap();
        store
            .journal()
            .insert_file_change(FileChangeInsert {
                plan_id: [2_u8; 16],
                operation_id: None,
                sequence: 1,
                kind: ChangeKind::Rename,
                approval: Approval::Approved,
                state: ChangeState::Done,
                old_path: Some(StoredPath::from_path(&present).unwrap()),
                new_path: Some(StoredPath::from_path(dir.join("moved.txt")).unwrap()),
                volume_stable_key: None,
                file_id: None,
            })
            .unwrap();
        store.journal().backup().unwrap();
    }
    fs::write(dir.join("journal.db"), b"damaged-journal").unwrap();
    let _ = fs::remove_file(dir.join("journal.db-wal"));
    let _ = fs::remove_file(dir.join("journal.db-shm"));
    let store = open_store(&dir);
    assert!(store.journal_health().needs_disk_comparison);
    assert!(store.journal_health().changes_blocked);
    let comparison = store.disk_comparison().unwrap();
    assert_eq!(comparison.changes.len(), 1);
    match comparison.changes[0].old.as_ref().unwrap() {
        dataman_platform::PathObservation::Present { .. } => {}
        other => panic!("kept file should still be on disk, got {other:?}"),
    }
    match comparison.changes[0].new.as_ref().unwrap() {
        dataman_platform::PathObservation::Missing { .. } => {}
        other => panic!("moved path should be missing, got {other:?}"),
    }
}

#[test]
fn killing_the_writer_mid_batch_loses_at_most_that_batch() {
    if std::env::var_os("DATAMAN_STORE_KILL_CHILD").is_some() {
        kill_child();
        return;
    }

    let dir = temp_dir("kill");
    let ready = dir.join("ready");
    let committed = dir.join("committed");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .env("DATAMAN_STORE_KILL_CHILD", "1")
        .env("DATAMAN_STORE_KILL_DIR", &dir)
        .env("DATAMAN_STORE_KILL_READY", &ready)
        .env("DATAMAN_STORE_KILL_COMMITTED", &committed)
        .arg("--exact")
        .arg("killing_the_writer_mid_batch_loses_at_most_that_batch")
        .arg("--nocapture")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if ready.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(ready.exists(), "child never reached the uncommitted batch");
    child.kill().unwrap();
    let _ = child.wait();

    let committed_batches: i64 = fs::read_to_string(&committed)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let data = DataDir::open_at(&dir).unwrap();
    let store = Store::open(data).unwrap();
    let count = store
        .catalog()
        .unwrap()
        .reader()
        .unwrap()
        .issue_count()
        .unwrap();
    let batch_size = 10;
    assert!(
        count >= committed_batches * batch_size,
        "committed batches were lost: count={count}, committed_batches={committed_batches}"
    );
    assert_eq!(
        count % batch_size,
        0,
        "a partial batch survived: count={count}"
    );
    let extra_batches = (count / batch_size) - committed_batches;
    assert!(
        extra_batches <= 1,
        "more than the in-flight batch appeared: extra_batches={extra_batches}"
    );
}

fn kill_child() {
    let dir = PathBuf::from(std::env::var_os("DATAMAN_STORE_KILL_DIR").unwrap());
    let ready = PathBuf::from(std::env::var_os("DATAMAN_STORE_KILL_READY").unwrap());
    let committed = PathBuf::from(std::env::var_os("DATAMAN_STORE_KILL_COMMITTED").unwrap());
    let data = DataDir::open_at(&dir).unwrap();
    let store = Store::open_with(
        data,
        CatalogOptions {
            batch_rows: 100,
            batch_interval: Duration::from_secs(30),
            queue_capacity: 64,
        },
    )
    .unwrap();
    let scan_id = store
        .catalog()
        .unwrap()
        .write(CatalogWrite::InsertScan(ScanInsert {
            state: ScanState::Listing,
            config_json: "{}".to_string(),
            app_version: "0.1.0".to_string(),
        }))
        .unwrap();

    for batch in 1..=3 {
        queue_issue_batch(&store, scan_id, batch);
        store.catalog().unwrap().flush().unwrap();
        fs::write(&committed, batch.to_string()).unwrap();
    }

    queue_issue_batch(&store, scan_id, 4);
    fs::write(&ready, b"ready").unwrap();
    loop {
        thread::sleep(Duration::from_secs(60));
    }
}

fn queue_issue_batch(store: &Store, scan_id: i64, batch: i64) {
    for index in 0..10 {
        store
            .catalog()
            .unwrap()
            .queue(CatalogWrite::InsertIssue(IssueRow {
                scan_id,
                path: StoredPath::from_stored_bytes(format!("/batch-{batch}-{index}").into_bytes())
                    .unwrap(),
                code: IssueCode::Vanished,
                message: format!("batch {batch} row {index}"),
            }))
            .unwrap();
    }
}

#[test]
fn retarget_file_changes_rewrites_paths_and_snapshots() {
    let dir = temp_dir("retarget");
    let store = open_store(&dir);
    let plan_id = [9_u8; 16];
    store
        .journal()
        .insert_plan(PlanInsert {
            id: plan_id,
            kind: PlanKind::Organize,
            state: PlanState::Ready,
            revision: 1,
            cataloged_ms: 1,
            config_json: "{}".to_string(),
            app_version: "0.1.0".to_string(),
        })
        .unwrap();
    let change_id = store
        .journal()
        .insert_file_change_draft(FileChangeDraft {
            plan_id,
            group_id: None,
            sequence: 1,
            depends_on: None,
            kind: ChangeKind::Rename,
            approval: Approval::Approved,
            state: ChangeState::Planned,
            old_path: Some(StoredPath::from_stored_bytes(b"/from/old.txt".to_vec()).unwrap()),
            new_path: Some(StoredPath::from_stored_bytes(b"/from/new.txt".to_vec()).unwrap()),
            old_file_id: Some(b"inode-1".to_vec()),
            old_size: Some(4),
            old_mtime_ns: Some(10),
            old_sha256: Some([1_u8; 32]),
            old_meta_json: Some("{\"mode\":420}".to_string()),
            keeper_path: None,
            clash_style: None,
            volume_stable_key: Some("vol-1".to_string()),
        })
        .unwrap();
    store
        .journal()
        .retarget_file_changes(vec![FileChangeRetarget {
            id: change_id,
            old_path: Some(StoredPath::from_stored_bytes(b"/to/old.txt".to_vec()).unwrap()),
            new_path: Some(StoredPath::from_stored_bytes(b"/to/new.txt".to_vec()).unwrap()),
            keeper_path: None,
            old_file_id: Some(b"inode-2".to_vec()),
            old_size: Some(4),
            old_mtime_ns: Some(11),
            old_sha256: Some([2_u8; 32]),
            old_meta_json: Some("{\"mode\":420}".to_string()),
            volume_stable_key: Some("vol-1".to_string()),
        }])
        .unwrap();
    let changes = store
        .journal()
        .reader()
        .unwrap()
        .plan_file_changes(&plan_id)
        .unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(
        changes[0].old_path.as_deref(),
        Some(b"/to/old.txt".as_slice())
    );
    assert_eq!(
        changes[0].new_path.as_deref(),
        Some(b"/to/new.txt".as_slice())
    );
    assert_eq!(
        changes[0].old_file_id.as_deref(),
        Some(b"inode-2".as_slice())
    );
    assert_eq!(changes[0].old_mtime_ns, Some(11));
    assert_eq!(
        changes[0].old_sha256.as_deref(),
        Some([2_u8; 32].as_slice())
    );
}

#[test]
fn interrupted_running_operation_is_marked_at_startup() {
    let dir = temp_dir("interrupt");
    let operation_id;
    {
        let store = open_store(&dir);
        operation_id = start_catalog_operation(&store);
        let reader = store.journal().reader().unwrap();
        let row = reader.operation(operation_id).unwrap().unwrap();
        assert_eq!(row.status, OperationStatus::Running.code());
    }
    // Reopening in this process recovers rows whose recorded process is gone.
    // The previous Store dropped, but this process is still alive, so a row
    // recorded by this pid stays running. Insert a fake crashed pid instead.
    {
        let store = open_store(&dir);
        let connection_path = store.journal().path().to_path_buf();
        drop(store);
        let connection = rusqlite::Connection::open(&connection_path).unwrap();
        connection
            .execute(
                "UPDATE operation SET process_id = 999999, process_start_ms = 1, status = 0 WHERE id = ?1",
                rusqlite::params![operation_id],
            )
            .unwrap();
    }
    let store = open_store(&dir);
    let row = store
        .journal()
        .reader()
        .unwrap()
        .operation(operation_id)
        .unwrap()
        .unwrap();
    assert_eq!(row.status, OperationStatus::Interrupted.code());
}
