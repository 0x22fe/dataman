//! Pull-request checks that are not the compiler itself.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use fluent_syntax::ast::{Entry, Expression, Pattern, PatternElement};
use fluent_syntax::parser::parse;
use serde::Deserialize;
use std::time::{Duration, Instant};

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

/// Languages that must ship together.
const LANGUAGES: &[&str] = &["en", "fr", "es"];

/// Run translation, crate-boundary, fuzz and architecture checks.
pub fn run(base: Option<&str>) -> Result<(), String> {
    let root = snapshot::repo_root()?;
    check_translations(&root)?;
    check_crate_boundaries(&root)?;
    check_tui_blocking(&root)?;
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
    let mut catalogs = BTreeMap::new();
    for language in LANGUAGES {
        let file = i18n.join(language).join("dataman-locale.ftl");
        if !file.is_file() {
            return Err(format!("missing translation file {}", file.display()));
        }
        let source = fs::read_to_string(&file).map_err(|error| error.to_string())?;
        catalogs.insert(*language, parse_catalog(language, &source)?);
    }
    let english = catalogs
        .get("en")
        .ok_or_else(|| "English catalog is missing".to_string())?;
    if english.messages.is_empty() {
        return Err("English catalog contains no messages".to_string());
    }
    for language in ["fr", "es"] {
        let catalog = catalogs
            .get(language)
            .ok_or_else(|| format!("{language} catalog is missing"))?;
        compare_catalogs(english, catalog, language)?;
    }
    println!(
        "Translation check: {} English message(s) match French and Spanish.",
        english.messages.len()
    );
    Ok(())
}

/// Parsed messages from one Fluent file.
#[derive(Debug, Default)]
struct Catalog {
    messages: BTreeMap<String, MessageShape>,
}

/// Variables and plural forms of one message.
#[derive(Debug, Default, PartialEq, Eq)]
struct MessageShape {
    variables: BTreeSet<String>,
    plurals: BTreeSet<String>,
    has_plural: bool,
}

fn parse_catalog(language: &str, source: &str) -> Result<Catalog, String> {
    let resource = parse(source).map_err(|(_, errors)| {
        format!("{language}/dataman-locale.ftl is not valid Fluent: {errors:?}")
    })?;
    let mut catalog = Catalog {
        messages: BTreeMap::new(),
    };
    for entry in resource.body {
        if let Entry::Message(message) = entry {
            let mut shape = MessageShape::default();
            if let Some(pattern) = &message.value {
                collect_pattern(pattern, &mut shape);
            }
            for attribute in &message.attributes {
                collect_pattern(&attribute.value, &mut shape);
            }
            catalog.messages.insert(message.id.name.to_string(), shape);
        }
    }
    Ok(catalog)
}

fn collect_pattern(pattern: &Pattern<&str>, shape: &mut MessageShape) {
    for element in &pattern.elements {
        if let PatternElement::Placeable { expression } = element {
            collect_expression(expression, shape);
        }
    }
}

fn collect_expression(expression: &Expression<&str>, shape: &mut MessageShape) {
    match expression {
        Expression::Inline(inline) => collect_inline(inline, shape),
        Expression::Select { selector, variants } => {
            collect_inline(selector, shape);
            let mut plural = false;
            for variant in variants {
                let key = variant_key(&variant.key);
                if is_plural_key(&key) {
                    plural = true;
                    shape.plurals.insert(key);
                }
                collect_pattern(&variant.value, shape);
            }
            if plural {
                shape.has_plural = true;
            }
        }
    }
}

fn collect_inline(inline: &fluent_syntax::ast::InlineExpression<&str>, shape: &mut MessageShape) {
    match inline {
        fluent_syntax::ast::InlineExpression::VariableReference { id } => {
            shape.variables.insert(id.name.to_string());
        }
        fluent_syntax::ast::InlineExpression::Placeable { expression } => {
            collect_expression(expression, shape);
        }
        fluent_syntax::ast::InlineExpression::FunctionReference { arguments, .. } => {
            for argument in &arguments.positional {
                collect_inline(argument, shape);
            }
            for argument in &arguments.named {
                collect_inline(&argument.value, shape);
            }
        }
        _ => {}
    }
}

fn variant_key(key: &fluent_syntax::ast::VariantKey<&str>) -> String {
    match key {
        fluent_syntax::ast::VariantKey::Identifier { name } => (*name).to_string(),
        fluent_syntax::ast::VariantKey::NumberLiteral { value } => (*value).to_string(),
    }
}

fn is_plural_key(key: &str) -> bool {
    matches!(key, "zero" | "one" | "two" | "few" | "many" | "other")
}

fn compare_catalogs(english: &Catalog, other: &Catalog, language: &str) -> Result<(), String> {
    for (id, english_shape) in &english.messages {
        let Some(shape) = other.messages.get(id) else {
            return Err(format!(
                "{language}/dataman-locale.ftl is missing text `{id}`"
            ));
        };
        if shape.variables != english_shape.variables {
            return Err(format!(
                "{language}/dataman-locale.ftl message `{id}` has value names {:?}, English has {:?}",
                shape.variables, english_shape.variables
            ));
        }
        if english_shape.has_plural {
            if !shape.has_plural {
                return Err(format!(
                    "{language}/dataman-locale.ftl message `{id}` is missing a plural form"
                ));
            }
            for required in required_plurals(language) {
                if !shape.plurals.contains(*required) {
                    return Err(format!(
                        "{language}/dataman-locale.ftl message `{id}` is missing plural form `{required}`"
                    ));
                }
            }
        }
    }
    for id in other.messages.keys() {
        if !english.messages.contains_key(id) {
            return Err(format!(
                "{language}/dataman-locale.ftl has extra text `{id}`"
            ));
        }
    }
    Ok(())
}

fn required_plurals(language: &str) -> &'static [&'static str] {
    match language {
        "fr" => &["one", "other"],
        "es" => &["one", "other"],
        _ => &["one", "other"],
    }
}

/// Check catalogs from source strings. Used by tests.
#[cfg(test)]
fn check_translation_sources(english: &str, french: &str, spanish: &str) -> Result<(), String> {
    let english = parse_catalog("en", english)?;
    let french = parse_catalog("fr", french)?;
    let spanish = parse_catalog("es", spanish)?;
    compare_catalogs(&english, &french, "fr")?;
    compare_catalogs(&english, &spanish, "es")?;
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

fn check_tui_blocking(root: &Path) -> Result<(), String> {
    let tui = root.join("crates").join("dataman-tui");
    if !tui.exists() {
        println!("TUI blocking check: dataman-tui is not in this revision yet.");
        return Ok(());
    }
    let forbidden = [
        "thread::sleep",
        "JoinHandle",
        ".recv()",
        "std::fs::",
        "rusqlite",
        "dataman_store",
        "dataman_platform",
        "dataman_analyze",
        "File::open",
        "read_to_string",
        "read_dir",
    ];
    let src = tui.join("src");
    let mut files = Vec::new();
    collect_rs(&src, &mut files)?;
    for file in files {
        let source = fs::read_to_string(&file).map_err(|error| error.to_string())?;
        for pattern in forbidden {
            if source.contains(pattern) {
                return Err(format!(
                    "{} contains banned blocking or I/O pattern `{pattern}`",
                    file.display()
                ));
            }
        }
    }
    let clippy = tui.join("clippy.toml");
    if !clippy.is_file() {
        return Err(
            "dataman-tui/clippy.toml is missing; the blocking-call lint must run".to_string(),
        );
    }
    println!("TUI blocking check: dataman-tui has no blocking calls or file access.");
    Ok(())
}

fn collect_rs(dir: &Path, files: &mut Vec<std::path::PathBuf>) -> Result<(), String> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        if path.is_dir() {
            collect_rs(&path, files)?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            files.push(path);
        }
    }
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
    use super::{PLANNED_MEMBERS, check_translation_sources};

    const EN: &str = "hello = Hello { $name }\nfiles = { $count ->\n    [one] one file\n   *[other] many files\n}\n";
    const FR: &str = "hello = Bonjour { $name }\nfiles = { $count ->\n    [one] un fichier\n   *[other] plusieurs fichiers\n}\n";
    const ES: &str = "hello = Hola { $name }\nfiles = { $count ->\n    [one] un archivo\n   *[other] varios archivos\n}\n";

    #[test]
    fn planned_members_include_the_binary_and_xtask() {
        assert!(PLANNED_MEMBERS.contains(&"dataman"));
        assert!(PLANNED_MEMBERS.contains(&"xtask"));
        assert!(PLANNED_MEMBERS.contains(&"dataman-log"));
        assert!(PLANNED_MEMBERS.contains(&"dataman-locale"));
    }

    #[test]
    fn matching_translations_pass() {
        check_translation_sources(EN, FR, ES).unwrap();
    }

    #[test]
    fn missing_translation_fails() {
        let french = "hello = Bonjour { $name }\n";
        let error = check_translation_sources(EN, french, ES).unwrap_err();
        assert!(error.contains("missing text `files`"), "{error}");
    }

    #[test]
    fn extra_translation_fails() {
        let french = format!("{FR}extra = Extra\n");
        let error = check_translation_sources(EN, &french, ES).unwrap_err();
        assert!(error.contains("extra text `extra`"), "{error}");
    }

    #[test]
    fn mismatched_value_name_fails() {
        let french = "hello = Bonjour { $user }\nfiles = { $count ->\n    [one] un fichier\n   *[other] plusieurs fichiers\n}\n";
        let error = check_translation_sources(EN, french, ES).unwrap_err();
        assert!(error.contains("value names"), "{error}");
    }

    #[test]
    fn missing_plural_form_fails() {
        let french = "hello = Bonjour { $name }\nfiles = { $count } fichiers\n";
        let error = check_translation_sources(EN, french, ES).unwrap_err();
        assert!(error.contains("plural"), "{error}");
    }
}
