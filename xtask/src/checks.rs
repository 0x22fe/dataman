//! Pull-request checks that are not the compiler itself.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::process;
use crate::snapshot;

/// Workspace members planned for the finished tool, plus the current ones.
const PLANNED_MEMBERS: &[&str] = &[
    "dataman",
    "dataman-tui",
    "dataman-mcp",
    "dataman-engine",
    "dataman-worker",
    "dataman-analyze",
    "dataman-store",
    "dataman-platform",
    "dataman-locale",
    "dataman-log",
    "dataman-model",
    "xtask",
];

/// Run translation, crate-boundary, fuzz and architecture checks.
pub fn run(base: Option<&str>) -> Result<(), String> {
    let root = snapshot::repo_root()?;
    check_translations(&root)?;
    check_crate_boundaries(&root)?;
    check_fuzz_targets(&root)?;
    check_architecture(&root, base)?;
    println!("Repository checks passed.");
    Ok(())
}

fn check_translations(root: &Path) -> Result<(), String> {
    let locale = root.join("crates").join("dataman-locale");
    if !locale.exists() {
        println!("Translation check: locale crate is not in this revision yet.");
        return Ok(());
    }
    let i18n = locale.join("i18n");
    for language in ["en", "fr", "es"] {
        let file = i18n.join(format!("{language}.ftl"));
        if !file.is_file() {
            return Err(format!("missing translation file {}", file.display()));
        }
    }
    Ok(())
}

fn check_crate_boundaries(root: &Path) -> Result<(), String> {
    let metadata = cargo_metadata(root)?;
    let members: BTreeSet<String> = metadata
        .packages
        .iter()
        .filter(|package| metadata.workspace_members.contains(&package.id))
        .map(|package| package.name.clone())
        .collect();

    for member in &members {
        if !PLANNED_MEMBERS.contains(&member.as_str()) {
            return Err(format!(
                "workspace member `{member}` is not in the planned crate list"
            ));
        }
    }

    if members.contains("dataman-tui") {
        let tui = metadata
            .packages
            .iter()
            .find(|package| package.name == "dataman-tui")
            .ok_or_else(|| {
                "dataman-tui is listed as a member but missing from metadata".to_string()
            })?;
        for dep in &tui.dependencies {
            if matches!(
                dep.name.as_str(),
                "dataman-store" | "dataman-platform" | "dataman-analyze" | "rusqlite"
            ) {
                return Err(format!("dataman-tui must not depend on `{}`", dep.name));
            }
        }
    }

    if members.contains("dataman") && members.contains("xtask") {
        let dataman = metadata
            .packages
            .iter()
            .find(|package| package.name == "dataman")
            .ok_or_else(|| "dataman package missing from metadata".to_string())?;
        if dataman
            .dependencies
            .iter()
            .any(|dependency| dependency.name == "xtask")
        {
            return Err("dataman must not depend on xtask".to_string());
        }
    }

    println!(
        "Crate-boundary check: {} workspace member(s).",
        members.len()
    );
    Ok(())
}

fn check_fuzz_targets(root: &Path) -> Result<(), String> {
    let fuzz = root.join("fuzz");
    if !fuzz.exists() {
        println!("Fuzz check: no fuzz targets in this revision yet.");
        return Ok(());
    }
    if !fuzz.join("Cargo.toml").is_file() {
        return Err("fuzz/ exists but fuzz/Cargo.toml is missing".to_string());
    }
    println!("Fuzz check: fuzz crate is present.");
    Ok(())
}

fn check_architecture(root: &Path, base: Option<&str>) -> Result<(), String> {
    let architecture = root.join("ARCHITECTURE.md");
    if !architecture.is_file() {
        return Err("ARCHITECTURE.md is missing".to_string());
    }

    let Some(base) = base else {
        println!("Architecture check: no base revision given; file exists.");
        return Ok(());
    };

    if !revision_exists(root, base)? {
        println!("Architecture check: base revision {base} is not available; skipped.");
        return Ok(());
    }

    let crates_changed = path_changed(root, base, "crates")?
        || path_changed(root, base, "xtask")?
        || path_changed(root, base, "Cargo.toml")?;
    if !crates_changed {
        println!("Architecture check: crates did not change.");
        return Ok(());
    }
    if path_changed(root, base, "ARCHITECTURE.md")? {
        println!("Architecture check: ARCHITECTURE.md changed with the crates.");
        Ok(())
    } else {
        Err("crates changed but ARCHITECTURE.md did not. Update ARCHITECTURE.md.".to_string())
    }
}

fn revision_exists(root: &Path, revision: &str) -> Result<bool, String> {
    match process::run_captured(
        root,
        "git",
        &["rev-parse", "--verify", revision],
        Instant::now() + Duration::from_secs(15),
        &[],
    ) {
        Ok(_) => Ok(true),
        Err(_) => Ok(false),
    }
}

fn path_changed(root: &Path, base: &str, path: &str) -> Result<bool, String> {
    let output = process::run_captured(
        root,
        "git",
        &["diff", "--name-only", &format!("{base}...HEAD"), "--", path],
        Instant::now() + Duration::from_secs(30),
        &[],
    )
    .map_err(|error| error.to_string())?;
    Ok(!output.trim().is_empty())
}

fn cargo_metadata(root: &Path) -> Result<Metadata, String> {
    let output = process::run_captured(
        root,
        "cargo",
        &[
            "metadata",
            "--format-version",
            "1",
            "--offline",
            "--no-deps",
        ],
        Instant::now() + Duration::from_secs(60),
        &[],
    )
    .or_else(|_| {
        process::run_captured(
            root,
            "cargo",
            &["metadata", "--format-version", "1", "--no-deps"],
            Instant::now() + Duration::from_secs(60),
            &[],
        )
    })
    .map_err(|error| format!("cargo metadata failed: {error}"))?;
    serde_json::from_str(&output).map_err(|error| format!("invalid cargo metadata: {error}"))
}

/// Subset of `cargo metadata` used by the crate-boundary check.
#[derive(Debug, Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_members: Vec<String>,
}

/// One package from `cargo metadata`.
#[derive(Debug, Deserialize)]
struct Package {
    id: String,
    name: String,
    dependencies: Vec<Dependency>,
}

/// One dependency from `cargo metadata`.
#[derive(Debug, Deserialize)]
struct Dependency {
    name: String,
}

#[cfg(test)]
mod tests {
    use super::PLANNED_MEMBERS;

    #[test]
    fn planned_members_include_the_binary_and_xtask() {
        assert!(PLANNED_MEMBERS.contains(&"dataman"));
        assert!(PLANNED_MEMBERS.contains(&"xtask"));
    }
}
