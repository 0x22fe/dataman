//! Config, data folder, and damaged-file tests.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use dataman_model::{Config, SCHEMA_VERSION, Scheme, StoredPath, UnmatchedPolicy};
use dataman_store::{DataDir, Loaded, StoreError, load_json, save_json};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir() -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("dataman-store-{}-{}-{n}", std::process::id(), n));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn os_data_folder_ends_with_dataman() {
    let path = DataDir::os_path().unwrap();
    assert_eq!(path.file_name().unwrap(), "dataman");
    #[cfg(target_os = "linux")]
    {
        let text = path.to_string_lossy();
        assert!(
            text.ends_with("/dataman"),
            "linux data folder should end with dataman, got {text}"
        );
    }
    #[cfg(target_os = "macos")]
    {
        assert!(path.ends_with("Library/Application Support/dataman"));
    }
    #[cfg(windows)]
    {
        assert!(path.ends_with(r"dataman"));
    }
}

#[test]
fn open_creates_private_layout() {
    let root = temp_dir().join("dataman");
    let data = DataDir::open_at(&root).unwrap();
    for child in [
        "schemes",
        "profiles",
        "logs",
        "tools/ffmpeg",
        "backups",
        "tmp",
    ] {
        assert!(data.root().join(child).is_dir(), "missing {child}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(data.root()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
}

#[test]
fn missing_config_returns_defaults_without_writing() {
    let data = DataDir::open_at(temp_dir().join("dataman")).unwrap();
    match data.load_config().unwrap() {
        Loaded::Current(config) => assert_eq!(config, Config::default()),
        Loaded::Newer { .. } => panic!("defaults are the current schema"),
    }
    assert!(!data.config_path().exists());
}

#[test]
fn save_then_load_round_trips_and_keeps_bak() {
    let data = DataDir::open_at(temp_dir().join("dataman")).unwrap();
    let mut config = Config::default();
    data.save_config(&config).unwrap();
    config.ui.mouse = false;
    data.save_config(&config).unwrap();
    match data.load_config().unwrap() {
        Loaded::Current(loaded) => assert!(!loaded.ui.mouse),
        Loaded::Newer { .. } => panic!("saved current schema"),
    }
    let backup = {
        let mut path = data.config_path().into_os_string();
        path.push(".bak");
        PathBuf::from(path)
    };
    assert!(backup.is_file());
    let bak: Config = serde_json::from_str(&fs::read_to_string(backup).unwrap()).unwrap();
    assert!(bak.ui.mouse);
}

#[test]
fn damaged_config_is_reported_and_never_replaced() {
    let data = DataDir::open_at(temp_dir().join("dataman")).unwrap();
    let damaged = b"{ this is not json";
    fs::write(data.config_path(), damaged).unwrap();

    let error = data.load_config().unwrap_err();
    match error {
        StoreError::Syntax {
            path,
            line,
            column,
            message,
        } => {
            assert_eq!(path, data.config_path());
            assert!(line >= 1);
            assert!(column >= 1);
            assert!(!message.is_empty());
        }
        other => panic!("expected syntax error, got {other}"),
    }
    assert_eq!(fs::read(data.config_path()).unwrap(), damaged);

    let save_error = data.save_config(&Config::default()).unwrap_err();
    assert!(matches!(save_error, StoreError::RefusingToReplace { .. }));
    assert_eq!(fs::read(data.config_path()).unwrap(), damaged);
}

#[test]
fn invalid_field_reports_exact_location_and_leaves_file() {
    let data = DataDir::open_at(temp_dir().join("dataman")).unwrap();
    let mut value = serde_json::to_value(Config::default()).unwrap();
    value["catalog"]["memory_limit_bytes"] = serde_json::json!("nope");
    let text = serde_json::to_string_pretty(&value).unwrap();
    fs::write(data.config_path(), &text).unwrap();

    let error = data.load_config().unwrap_err();
    match error {
        StoreError::Invalid { location, .. } => {
            assert_eq!(location, "catalog.memory_limit_bytes");
        }
        other => panic!("expected invalid field, got {other}"),
    }
    assert_eq!(fs::read_to_string(data.config_path()).unwrap(), text);
    assert!(data.save_config(&Config::default()).is_err());
    assert_eq!(fs::read_to_string(data.config_path()).unwrap(), text);
}

#[test]
fn newer_schema_is_read_only() {
    let data = DataDir::open_at(temp_dir().join("dataman")).unwrap();
    let text = r#"{ "schema_version": 99, "future": true }"#;
    fs::write(data.config_path(), text).unwrap();
    match data.load_config().unwrap() {
        Loaded::Newer {
            schema_version,
            raw,
        } => {
            assert_eq!(schema_version, 99);
            assert_eq!(raw["future"], true);
        }
        Loaded::Current(_) => panic!("newer schema must be read-only"),
    }
    assert!(data.save_config(&Config::default()).is_err());
    assert_eq!(fs::read_to_string(data.config_path()).unwrap(), text);
}

#[test]
fn odd_ffmpeg_path_round_trips_in_config() {
    let data = DataDir::open_at(temp_dir().join("dataman")).unwrap();
    let mut config = Config::default();
    config.ffmpeg.path = Some(odd_path());
    data.save_config(&config).unwrap();
    match data.load_config().unwrap() {
        Loaded::Current(loaded) => {
            assert_eq!(loaded.ffmpeg.path, config.ffmpeg.path);
            assert_eq!(
                loaded.ffmpeg.path.unwrap().to_path_buf().unwrap(),
                config.ffmpeg.path.unwrap().to_path_buf().unwrap()
            );
        }
        Loaded::Newer { .. } => panic!("current schema"),
    }
}

#[test]
fn scheme_round_trip() {
    let data = DataDir::open_at(temp_dir().join("dataman")).unwrap();
    let scheme = Scheme {
        schema_version: SCHEMA_VERSION,
        name: "Personal".to_string(),
        folders: Vec::new(),
        unmatched: UnmatchedPolicy::LeaveInPlace,
    };
    data.save_scheme("personal", &scheme).unwrap();
    match data.load_scheme("personal").unwrap() {
        Loaded::Current(loaded) => assert_eq!(loaded, scheme),
        Loaded::Newer { .. } => panic!("current schema"),
    }
}

#[test]
fn load_json_reports_missing_schema_version() {
    let dir = temp_dir();
    let path = dir.join("config.json");
    fs::write(&path, "{ \"catalog\": {} }").unwrap();
    let error = load_json::<Config>(&path).unwrap_err();
    match error {
        StoreError::Invalid { location, .. } => assert_eq!(location, "schema_version"),
        other => panic!("expected missing schema_version, got {other}"),
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), "{ \"catalog\": {} }");
}

fn odd_path() -> StoredPath {
    #[cfg(unix)]
    {
        StoredPath::from_stored_bytes(b"/tmp/ffmpeg-\xFF".to_vec()).unwrap()
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let name = std::ffi::OsString::from_wide(&[
            u16::from(b'C'),
            u16::from(b':'),
            u16::from(b'\\'),
            0xD800,
        ]);
        StoredPath::from_path(PathBuf::from(name)).unwrap()
    }
}

#[test]
fn data_folder_exclusion_uses_file_identity() {
    let data = DataDir::open_at(temp_dir().join("dataman")).unwrap();
    let exclusion = data.exclusion().unwrap();
    assert!(
        exclusion
            .excludes(&dataman_platform::RealFs::new(), data.root())
            .unwrap()
    );
}

#[test]
fn unc_and_network_paths_are_refused_when_detectable() {
    #[cfg(windows)]
    {
        let error = DataDir::open_at(r"\\localhost\share\dataman").unwrap_err();
        match error {
            dataman_store::DataDirError::NetworkDrive { .. } => {}
            other => panic!("expected network refusal, got {other}"),
        }
    }
}

#[test]
fn save_json_creates_parent_directories() {
    let dir = temp_dir();
    let path = dir.join("nested").join("config.json");
    save_json(&path, &Config::default()).unwrap();
    assert!(path.is_file());
}
