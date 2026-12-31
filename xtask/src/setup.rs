//! Install the commit hook and the pinned test runner.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::process;
use crate::snapshot;

/// Pinned cargo-nextest version installed by `cargo xtask setup`.
pub const NEXTEST_VERSION: &str = "0.9.155";

/// Install Git hooks and cargo-nextest for this clone.
pub fn run() -> Result<(), String> {
    let root = snapshot::repo_root()?;
    install_hooks(&root)?;
    install_nextest(&root)?;
    fetch_dependencies(&root)?;
    println!("Setup complete. Git will run .githooks/pre-commit on every commit.");
    Ok(())
}

/// Download workspace crates so the offline commit hook can run later.
///
/// The hook itself stays offline. This fetch is the one network step a clean
/// checkout needs before the first commit.
fn fetch_dependencies(root: &Path) -> Result<(), String> {
    println!("Fetching workspace dependencies for the offline commit hook...");
    process::run_inherited(
        root,
        "cargo",
        &["fetch", "--locked"],
        Instant::now() + Duration::from_secs(5 * 60),
        &[],
    )
    .map_err(|error| format!("failed to fetch workspace dependencies: {error}"))
}

fn install_hooks(root: &Path) -> Result<(), String> {
    process::run_inherited(
        root,
        "git",
        &["config", "core.hooksPath", ".githooks"],
        Instant::now() + Duration::from_secs(15),
        &[],
    )
    .map_err(|error| format!("failed to set core.hooksPath: {error}"))?;

    let hook = root.join(".githooks").join("pre-commit");
    if !hook.is_file() {
        return Err(format!("missing hook file {}", hook.display()));
    }
    set_executable(&hook)?;
    Ok(())
}

fn set_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path)
            .map_err(|error| error.to_string())?
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions).map_err(|error| error.to_string())?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn install_nextest(root: &Path) -> Result<(), String> {
    if nextest_matches(root) {
        println!("cargo-nextest {NEXTEST_VERSION} is already installed.");
        return Ok(());
    }

    println!("Installing cargo-nextest {NEXTEST_VERSION}...");
    download_nextest(root)?;
    if nextest_matches(root) {
        println!("Installed cargo-nextest {NEXTEST_VERSION}.");
        Ok(())
    } else {
        Err("cargo-nextest installed but the version check failed".to_string())
    }
}

fn nextest_matches(root: &Path) -> bool {
    match process::run_captured(
        root,
        "cargo",
        &["nextest", "--version"],
        Instant::now() + Duration::from_secs(20),
        &[],
    ) {
        Ok(output) => output.contains(NEXTEST_VERSION),
        Err(_) => false,
    }
}

fn download_nextest(root: &Path) -> Result<(), String> {
    let archive = nextest_archive()?;
    let url = nextest_download_url(archive);
    let bin_dir = cargo_bin_dir()?;
    fs::create_dir_all(&bin_dir).map_err(|error| error.to_string())?;
    let archive_path = root.join("target").join(archive.file_name());
    fs::create_dir_all(root.join("target")).map_err(|error| error.to_string())?;

    process::run_inherited(
        root,
        "curl",
        &[
            "-L",
            "--fail",
            "--silent",
            "--show-error",
            "-o",
            archive_path
                .to_str()
                .ok_or_else(|| "archive path is not valid UTF-8".to_string())?,
            &url,
        ],
        Instant::now() + Duration::from_secs(120),
        &[],
    )
    .map_err(|error| format!("failed to download cargo-nextest: {error}"))?;

    verify_sha256(&archive_path, archive.sha256)?;
    extract_archive(&archive_path, &bin_dir, archive.extension)?;
    set_executable(&bin_dir.join(nextest_bin_name()))?;
    let _ = fs::remove_file(&archive_path);
    Ok(())
}

/// Prebuilt cargo-nextest archive for one host.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct NextestArchive {
    /// Release target name, such as `universal-apple-darwin`.
    target: &'static str,
    /// Archive extension without a leading dot.
    extension: &'static str,
    /// Lowercase SHA-256 of the archive.
    sha256: &'static str,
}

impl NextestArchive {
    /// File name of the published archive.
    fn file_name(self) -> String {
        format!(
            "cargo-nextest-{NEXTEST_VERSION}-{}.{}",
            self.target, self.extension
        )
    }
}

/// Linux x86_64 gnu archive for cargo-nextest 0.9.155.
const NEXTEST_LINUX_X64_GNU: NextestArchive = NextestArchive {
    target: "x86_64-unknown-linux-gnu",
    extension: "tar.gz",
    sha256: "57a03a92e0777006803c182d1008645f63970ee1a6ccba205f06ae9971d3ded3",
};
/// Linux x86_64 musl archive for cargo-nextest 0.9.155.
const NEXTEST_LINUX_X64_MUSL: NextestArchive = NextestArchive {
    target: "x86_64-unknown-linux-musl",
    extension: "tar.gz",
    sha256: "1fa5aff4abf87311a070010485aed1d71758181e6d520b9077558b0b2474ea64",
};
/// Linux aarch64 gnu archive for cargo-nextest 0.9.155.
const NEXTEST_LINUX_ARM64_GNU: NextestArchive = NextestArchive {
    target: "aarch64-unknown-linux-gnu",
    extension: "tar.gz",
    sha256: "5465383920850ab756b0f60e7fabac597413be404d0dc06eb1019553d8f579e5",
};
/// Linux aarch64 musl archive for cargo-nextest 0.9.155.
const NEXTEST_LINUX_ARM64_MUSL: NextestArchive = NextestArchive {
    target: "aarch64-unknown-linux-musl",
    extension: "tar.gz",
    sha256: "b85cfb34a2c4cd6abfff0fdc7d0fab7e27cbaeddf689e8271cf2578243c6d4a8",
};
/// Universal macOS archive for cargo-nextest 0.9.155.
const NEXTEST_MACOS: NextestArchive = NextestArchive {
    target: "universal-apple-darwin",
    extension: "tar.gz",
    sha256: "af610191a52cf5a939385b49f5bdb2eea2800235a19ec71ea2a0e4e34fe0fec2",
};
/// Windows x86_64 archive for cargo-nextest 0.9.155.
const NEXTEST_WINDOWS_X64: NextestArchive = NextestArchive {
    target: "x86_64-pc-windows-msvc",
    extension: "zip",
    sha256: "ac1108241aad54000b9fd7b9617cbfc04e4c124b38dd67f56c911c4c4d672cdd",
};
/// Windows aarch64 archive for cargo-nextest 0.9.155.
const NEXTEST_WINDOWS_ARM64: NextestArchive = NextestArchive {
    target: "aarch64-pc-windows-msvc",
    extension: "zip",
    sha256: "d91a9a84e5830013b4f02e4bb8c229b97ebecf78beadf21d09ebebac2f532b07",
};

/// Every prebuilt archive `cargo xtask setup` knows how to install.
#[cfg(test)]
const NEXTEST_ARCHIVES: &[NextestArchive] = &[
    NEXTEST_LINUX_X64_GNU,
    NEXTEST_LINUX_X64_MUSL,
    NEXTEST_LINUX_ARM64_GNU,
    NEXTEST_LINUX_ARM64_MUSL,
    NEXTEST_MACOS,
    NEXTEST_WINDOWS_X64,
    NEXTEST_WINDOWS_ARM64,
];

fn nextest_archive() -> Result<NextestArchive, String> {
    nextest_archive_for(
        std::env::consts::OS,
        std::env::consts::ARCH,
        cfg!(target_env = "musl"),
    )
}

fn nextest_archive_for(os: &str, arch: &str, musl: bool) -> Result<NextestArchive, String> {
    match (os, arch, musl) {
        ("linux", "x86_64", false) => Ok(NEXTEST_LINUX_X64_GNU),
        ("linux", "x86_64", true) => Ok(NEXTEST_LINUX_X64_MUSL),
        ("linux", "aarch64", false) => Ok(NEXTEST_LINUX_ARM64_GNU),
        ("linux", "aarch64", true) => Ok(NEXTEST_LINUX_ARM64_MUSL),
        ("macos", "x86_64" | "aarch64", _) => Ok(NEXTEST_MACOS),
        ("windows", "x86_64", _) => Ok(NEXTEST_WINDOWS_X64),
        ("windows", "aarch64", _) => Ok(NEXTEST_WINDOWS_ARM64),
        _ => Err(format!(
            "no pinned cargo-nextest {NEXTEST_VERSION} build for {os}/{arch}"
        )),
    }
}

fn nextest_download_url(archive: NextestArchive) -> String {
    format!(
        "https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-{NEXTEST_VERSION}/{}",
        archive.file_name()
    )
}

fn nextest_bin_name() -> &'static str {
    if cfg!(windows) {
        "cargo-nextest.exe"
    } else {
        "cargo-nextest"
    }
}

fn verify_sha256(path: &Path, expected: &str) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    let actual = hex_sha256(&bytes);
    if actual == expected {
        Ok(())
    } else {
        let _ = fs::remove_file(path);
        Err(format!(
            "cargo-nextest archive checksum mismatch: expected {expected}, got {actual}"
        ))
    }
}

fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn extract_archive(archive: &Path, bin_dir: &Path, extension: &str) -> Result<(), String> {
    let archive_str = archive
        .to_str()
        .ok_or_else(|| "archive path is not valid UTF-8".to_string())?;
    let bin_str = bin_dir
        .to_str()
        .ok_or_else(|| "bin path is not valid UTF-8".to_string())?;
    let extract_flag = if extension == "zip" { "-xf" } else { "-xzf" };
    process::run_inherited(
        bin_dir,
        "tar",
        &[extract_flag, archive_str, "-C", bin_str],
        Instant::now() + Duration::from_secs(60),
        &[],
    )
    .map_err(|error| format!("failed to extract cargo-nextest: {error}"))
}

fn cargo_bin_dir() -> Result<PathBuf, String> {
    if let Some(home) = process::env_path("CARGO_HOME") {
        return Ok(home.join("bin"));
    }
    let home = env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .ok_or_else(|| "neither HOME nor USERPROFILE is set".to_string())?;
    Ok(PathBuf::from(home).join(".cargo").join("bin"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::{
        NEXTEST_ARCHIVES, NEXTEST_MACOS, NEXTEST_VERSION, nextest_archive, nextest_archive_for,
        nextest_download_url,
    };

    #[test]
    fn download_url_pins_the_nextest_version_and_host_archive() {
        let archive = nextest_archive().expect("supported host");
        let url = nextest_download_url(archive);
        assert!(url.contains(NEXTEST_VERSION));
        assert!(url.contains(archive.target));
        assert!(
            url.starts_with(
                "https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-"
            )
        );
        assert_eq!(archive.sha256.len(), 64);
        assert!(archive.sha256.chars().all(|ch| ch.is_ascii_hexdigit()));
    }

    #[test]
    fn macos_hosts_use_the_universal_archive() {
        assert_eq!(
            nextest_archive_for("macos", "x86_64", false).expect("intel mac"),
            NEXTEST_MACOS
        );
        assert_eq!(
            nextest_archive_for("macos", "aarch64", false).expect("apple silicon"),
            NEXTEST_MACOS
        );
    }

    #[test]
    fn every_ci_host_has_a_pinned_archive() {
        for (os, arch) in [
            ("linux", "x86_64"),
            ("linux", "aarch64"),
            ("macos", "x86_64"),
            ("macos", "aarch64"),
            ("windows", "x86_64"),
            ("windows", "aarch64"),
        ] {
            let archive = nextest_archive_for(os, arch, false).expect("ci host");
            assert!(NEXTEST_ARCHIVES.contains(&archive));
        }
        assert!(nextest_archive_for("linux", "x86_64", true).is_ok());
        assert!(nextest_archive_for("linux", "aarch64", true).is_ok());
    }
}
