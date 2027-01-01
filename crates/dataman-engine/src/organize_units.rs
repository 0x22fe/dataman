//! Project-folder units, companion files and clash names.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use dataman_model::{ClashStyle, OrganizeUnits};
use dataman_platform::{FileKind, FileSystem};

/// Why a folder is treated as a unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitHit {
    /// Folder path.
    pub path: PathBuf,
    /// Human reason.
    pub reason: String,
    /// Extra warning, such as a Git worktree.
    pub warning: Option<String>,
}

/// Detect outermost units under `roots`.
#[must_use]
pub fn detect_units(
    fs: &dyn FileSystem,
    roots: &[PathBuf],
    folders: &[PathBuf],
    overrides: &OrganizeUnits,
) -> Vec<UnitHit> {
    let mut hits = Vec::new();
    for folder in folders {
        if never_unit(folder, roots) {
            continue;
        }
        if let Some(hit) = folder_unit(fs, folder, overrides) {
            hits.push(hit);
        }
    }
    hits.sort_by(|left, right| left.path.cmp(&right.path));
    let mut kept: Vec<UnitHit> = Vec::new();
    for hit in hits {
        if kept
            .iter()
            .any(|outer| hit.path.starts_with(&outer.path) && hit.path != outer.path)
        {
            continue;
        }
        kept.push(hit);
    }
    kept
}

/// True when `path` sits inside a detected unit.
#[must_use]
pub fn inside_unit<'a>(path: &Path, units: &'a [UnitHit]) -> Option<&'a UnitHit> {
    units
        .iter()
        .find(|unit| path.starts_with(&unit.path) && path != unit.path.as_path())
}

/// True when a picked root sits inside a project.
#[must_use]
pub fn root_inside_project(fs: &dyn FileSystem, root: &Path, overrides: &OrganizeUnits) -> bool {
    let mut current = root.to_path_buf();
    while current.pop() {
        if folder_unit(fs, &current, overrides).is_some() {
            return true;
        }
    }
    false
}

fn never_unit(path: &Path, roots: &[PathBuf]) -> bool {
    if roots.iter().any(|root| path == root) {
        return true;
    }
    if path.parent().is_none() {
        return true;
    }
    if let Some(home) = home_dir()
        && path == home
    {
        return true;
    }
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(name.as_str(), "desktop" | "documents" | "home")
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn folder_unit(fs: &dyn FileSystem, path: &Path, overrides: &OrganizeUnits) -> Option<UnitHit> {
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    if overrides
        .never
        .iter()
        .any(|item| item.eq_ignore_ascii_case(&name))
    {
        return None;
    }
    if overrides
        .always
        .iter()
        .any(|item| item.eq_ignore_ascii_case(&name))
    {
        return Some(UnitHit {
            path: path.to_path_buf(),
            reason: format!("{name} is listed in organize.units.always"),
            warning: warning_for(fs, path),
        });
    }
    let Ok(entries) = fs.read_dir(path) else {
        return None;
    };
    let mut names = HashSet::new();
    let mut lower = HashSet::new();
    for entry in &entries {
        if entry.meta.kind == FileKind::Symlink {
            continue;
        }
        let child = entry.name.to_string_lossy().into_owned();
        lower.insert(child.to_ascii_lowercase());
        names.insert(child);
    }
    if let Some(reason) = always_reason(&names, &lower, path) {
        return Some(UnitHit {
            path: path.to_path_buf(),
            reason,
            warning: warning_for(fs, path),
        });
    }
    let weak = names.contains("Makefile")
        || names.contains("makefile")
        || names.contains(".idea")
        || names.contains(".vscode");
    if weak {
        let second = names.contains("Cargo.toml")
            || names.contains("package.json")
            || names.contains(".git")
            || names.contains("CMakeLists.txt")
            || lower.iter().any(|item| item.ends_with(".sln"));
        if second {
            return Some(UnitHit {
                path: path.to_path_buf(),
                reason: "Makefile, .idea or .vscode with a second project sign".to_string(),
                warning: warning_for(fs, path),
            });
        }
    }
    None
}

fn always_reason(names: &HashSet<String>, lower: &HashSet<String>, path: &Path) -> Option<String> {
    const MARKERS: &[(&str, &str)] = &[
        (".git", ".git repository"),
        (".hg", "Mercurial repository"),
        (".svn", "Subversion repository"),
        (".jj", "Jujutsu repository"),
        ("Cargo.toml", "Cargo project"),
        ("package.json", "Node project"),
        ("pyproject.toml", "Python project"),
        ("go.mod", "Go module"),
        ("pom.xml", "Maven project"),
        ("CMakeLists.txt", "CMake project"),
        ("project.godot", "Godot project"),
    ];
    for (marker, reason) in MARKERS {
        if names.contains(*marker) {
            return Some((*reason).to_string());
        }
    }
    if lower.iter().any(|name| name.ends_with(".sln")) {
        return Some("Visual Studio solution".to_string());
    }
    if names.contains("gradlew")
        || names.contains("build.gradle")
        || names.contains("settings.gradle")
    {
        return Some("Gradle project".to_string());
    }
    if lower
        .iter()
        .any(|name| name.ends_with(".xcodeproj") || name.ends_with(".xcworkspace"))
    {
        return Some("Xcode project".to_string());
    }
    if names.contains("ProjectSettings") && names.contains("Assets") {
        return Some("Unity project".to_string());
    }
    if lower.iter().any(|name| name.ends_with(".uproject")) {
        return Some("Unreal project".to_string());
    }
    if names.contains(".obsidian") {
        return Some("Obsidian vault".to_string());
    }
    let folder = path
        .file_name()
        .map(|value| value.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if folder.ends_with(".app")
        || folder.ends_with(".photoslibrary")
        || folder.ends_with(".musiclibrary")
        || folder.ends_with(".fcpbundle")
        || folder.ends_with(".logicx")
        || folder.ends_with(".lrdata")
        || folder.ends_with(".lrlibrary")
        || folder.ends_with(".vmwarevm")
        || folder.ends_with(".pvm")
        || folder.ends_with(".vbox")
    {
        return Some("application bundle or library".to_string());
    }
    if names.contains("VIDEO_TS") || names.contains("BDMV") {
        return Some("DVD or Blu-ray folder".to_string());
    }
    if names.contains("index.html") && (names.contains("index_files") || names.contains("assets")) {
        return Some("saved web page".to_string());
    }
    if is_multipart(lower) {
        return Some("multi-part archive".to_string());
    }
    None
}

fn is_multipart(lower: &HashSet<String>) -> bool {
    lower.iter().any(|name| {
        name.ends_with(".part1.rar")
            || name.ends_with(".r00")
            || name.contains(".7z.001")
            || name.ends_with(".zip.001")
    })
}

fn warning_for(fs: &dyn FileSystem, path: &Path) -> Option<String> {
    let git = path.join(".git");
    if let Ok(meta) = fs.metadata(&git)
        && meta.kind == FileKind::File
    {
        return Some(
            "Git worktree stores a full path and may need repair after a move".to_string(),
        );
    }
    if fs.metadata(&path.join("pyvenv.cfg")).is_ok()
        || path
            .file_name()
            .is_some_and(|name| name == ".venv" || name == "venv")
    {
        return Some(
            "Python virtual environment stores full paths and may need repair after a move"
                .to_string(),
        );
    }
    if let Ok(entries) = fs.read_dir(path)
        && entries.iter().any(|entry| {
            entry
                .name
                .to_string_lossy()
                .to_ascii_lowercase()
                .ends_with(".lrcat")
        })
    {
        return Some(
            "Lightroom catalog stores full paths and may need repair after a move".to_string(),
        );
    }
    None
}

/// Companion files that follow `main`.
#[must_use]
pub fn companions_of(main: &Path, siblings: &[PathBuf]) -> Vec<PathBuf> {
    let Some(stem) = file_stem_keep_compound(main) else {
        return Vec::new();
    };
    let main_name = main
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut out = Vec::new();
    for sibling in siblings {
        if sibling == main {
            continue;
        }
        let name = sibling
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        let lower = name.to_ascii_lowercase();
        let sidecar = lower == format!("{}.xmp", main_name.to_ascii_lowercase())
            || lower == format!("{stem}.xmp")
            || lower == format!("{}.xmp", stem.to_ascii_lowercase());
        let subtitle = [".srt", ".vtt", ".ass", ".ssa"]
            .iter()
            .any(|ext| lower == format!("{}{ext}", stem.to_ascii_lowercase()));
        let live = is_live_photo_main(&main_name) && is_live_photo_pair(&main_name, &name);
        if sidecar || subtitle || live {
            out.push(sibling.clone());
        }
    }
    out
}

fn is_live_photo_main(name: &str) -> bool {
    matches!(extension_of(name).as_str(), "heic" | "jpg" | "jpeg")
}

fn is_live_photo_pair(left: &str, right: &str) -> bool {
    let left_stem = Path::new(left)
        .file_stem()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let right_stem = Path::new(right)
        .file_stem()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !left_stem.eq_ignore_ascii_case(&right_stem) {
        return false;
    }
    let left_ext = extension_of(left);
    let right_ext = extension_of(right);
    matches!(
        (left_ext.as_str(), right_ext.as_str()),
        ("heic", "mov")
            | ("jpg", "mov")
            | ("jpeg", "mov")
            | ("mov", "heic")
            | ("mov", "jpg")
            | ("mov", "jpeg")
    )
}

fn extension_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .map(|value| value.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// Stem that keeps `.tar.gz` together.
#[must_use]
pub fn file_stem_keep_compound(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    let lower = name.to_ascii_lowercase();
    for compound in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"] {
        if lower.ends_with(compound) {
            let cut = name.len() - compound.len();
            return Some(name[..cut].to_string());
        }
    }
    path.file_stem()
        .map(|value| value.to_string_lossy().into_owned())
}

/// Extension that keeps `.tar.gz` together, including the dot.
#[must_use]
pub fn compound_extension(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    for compound in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"] {
        if lower.ends_with(compound) {
            return name[name.len() - compound.len()..].to_string();
        }
    }
    path.extension()
        .map(|value| format!(".{}", value.to_string_lossy()))
        .unwrap_or_default()
}

/// One name that wants a destination folder.
#[derive(Debug, Clone)]
pub struct ClashItem {
    /// Current path.
    pub path: PathBuf,
    /// Current file name.
    pub name: String,
    /// Destination folder.
    pub folder: PathBuf,
    /// Modified or taken time, nanoseconds.
    pub when_ns: i128,
    /// SHA-256, if known.
    pub sha256: Option<Vec<u8>>,
    /// True when this name already sits in the destination.
    pub already_there: bool,
}

/// Resolved destination name.
#[derive(Debug, Clone)]
pub struct ClashName {
    /// Final file name.
    pub name: String,
    /// True when the name changed.
    pub renamed: bool,
    /// Subfolder used by the no-rename style.
    pub subfolder: Option<String>,
}

/// Assign names so only real clashes change.
#[must_use]
pub fn resolve_clashes(
    items: &[ClashItem],
    style: ClashStyle,
    ignore_case: bool,
    existing: &BTreeMap<String, BTreeSet<String>>,
) -> BTreeMap<PathBuf, ClashName> {
    let mut groups: BTreeMap<(String, String), Vec<&ClashItem>> = BTreeMap::new();
    for item in items {
        let folder_key = folder_key(&item.folder, ignore_case);
        let name_key = name_key(&item.name, ignore_case);
        groups.entry((folder_key, name_key)).or_default().push(item);
    }
    let mut taken: BTreeMap<String, BTreeSet<String>> = existing.clone();
    let mut out = BTreeMap::new();
    for ((folder_key, _), mut group) in groups {
        group.sort_by(|left, right| {
            right
                .already_there
                .cmp(&left.already_there)
                .then(left.when_ns.cmp(&right.when_ns))
                .then(left.path.cmp(&right.path))
        });
        let dest_taken = taken.entry(folder_key.clone()).or_default();
        let occupant = dest_taken.iter().any(|name| {
            group.first().is_some_and(|item| {
                name_key(name, ignore_case) == name_key(&item.name, ignore_case)
            })
        });
        for (index, item) in group.iter().enumerate() {
            let keep_plain = if occupant {
                item.already_there
            } else {
                index == 0
            };
            if keep_plain {
                dest_taken.insert(item.name.clone());
                out.insert(
                    item.path.clone(),
                    ClashName {
                        name: item.name.clone(),
                        renamed: false,
                        subfolder: None,
                    },
                );
                continue;
            }
            let assigned = next_free_name(item, style, ignore_case, dest_taken);
            dest_taken.insert(assigned.name.clone());
            out.insert(item.path.clone(), assigned);
        }
    }
    out
}

fn next_free_name(
    item: &ClashItem,
    style: ClashStyle,
    ignore_case: bool,
    taken: &BTreeSet<String>,
) -> ClashName {
    if style == ClashStyle::NoRename {
        let folder = item
            .path
            .parent()
            .and_then(|parent| parent.file_name())
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_else(|| "folder".to_string());
        return ClashName {
            name: item.name.clone(),
            renamed: false,
            subfolder: Some(folder),
        };
    }
    let styled = styled_name(item, style);
    if !name_taken(&styled, ignore_case, taken) {
        return ClashName {
            name: fit_name(&styled),
            renamed: styled != item.name,
            subfolder: None,
        };
    }
    let mut n = 2;
    loop {
        let candidate = numbered_name(&styled, n);
        if !name_taken(&candidate, ignore_case, taken) {
            return ClashName {
                name: fit_name(&candidate),
                renamed: true,
                subfolder: None,
            };
        }
        n += 1;
        if n > 10_000 {
            return ClashName {
                name: fit_name(&numbered_name(&item.name, n)),
                renamed: true,
                subfolder: None,
            };
        }
    }
}

fn styled_name(item: &ClashItem, style: ClashStyle) -> String {
    let stem = file_stem_keep_compound(&item.path).unwrap_or_else(|| item.name.clone());
    let ext = compound_extension(&item.path);
    match style {
        ClashStyle::Number => numbered_name(&item.name, 2),
        ClashStyle::Date => format!("{stem} {}{ext}", ymd(item.when_ns, false, false)),
        ClashStyle::Month => format!("{stem} {}{ext}", ymd(item.when_ns, true, false)),
        ClashStyle::DateTime => format!("{stem} {}{ext}", ymd(item.when_ns, false, true)),
        ClashStyle::OriginalFolder => {
            let folder = item
                .path
                .parent()
                .and_then(|parent| parent.file_name())
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_else(|| "folder".to_string());
            format!("{stem} ({folder}){ext}")
        }
        ClashStyle::ContentCode => {
            let code = item
                .sha256
                .as_ref()
                .map(|hash| hex8(hash))
                .unwrap_or_else(|| "00000000".to_string());
            format!("{stem} {code}{ext}")
        }
        ClashStyle::NoRename => item.name.clone(),
    }
}

fn numbered_name(name: &str, n: u32) -> String {
    let path = Path::new(name);
    let stem = file_stem_keep_compound(path).unwrap_or_else(|| name.to_string());
    let ext = compound_extension(path);
    format!("{stem} ({n}){ext}")
}

fn name_taken(name: &str, ignore_case: bool, taken: &BTreeSet<String>) -> bool {
    let key = name_key(name, ignore_case);
    taken.iter().any(|item| name_key(item, ignore_case) == key)
}

fn folder_key(path: &Path, ignore_case: bool) -> String {
    let text = path.to_string_lossy();
    if ignore_case {
        text.to_ascii_lowercase()
    } else {
        text.into_owned()
    }
}

fn name_key(name: &str, ignore_case: bool) -> String {
    if ignore_case {
        name.to_ascii_lowercase()
    } else {
        name.to_string()
    }
}

fn fit_name(name: &str) -> String {
    const MAX: usize = 255;
    if name.len() <= MAX {
        return name.to_string();
    }
    let path = Path::new(name);
    let ext = compound_extension(path);
    let keep = MAX.saturating_sub(ext.len());
    let stem = file_stem_keep_compound(path).unwrap_or_else(|| name.to_string());
    let mut trimmed = stem;
    while trimmed.len() > keep && !trimmed.is_empty() {
        trimmed.pop();
    }
    format!("{trimmed}{ext}")
}

fn hex8(hash: &[u8]) -> String {
    hash.iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Civil date from nanoseconds since the Unix epoch, UTC.
#[must_use]
pub fn ymd(when_ns: i128, month_only: bool, with_time: bool) -> String {
    let secs = i64::try_from(when_ns / 1_000_000_000).unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    if month_only {
        format!("{year:04}-{month:02}")
    } else if with_time {
        let hour = tod / 3600;
        let min = (tod % 3600) / 60;
        let sec = tod % 60;
        format!("{year:04}-{month:02}-{day:02} {hour:02}.{min:02}.{sec:02}")
    } else {
        format!("{year:04}-{month:02}-{day:02}")
    }
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year as i32, m as u32, d as u32)
}

/// True when the destination allows this file name.
#[must_use]
pub fn name_allowed(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." {
        return false;
    }
    if name.contains('/') || name.contains('\0') {
        return false;
    }
    #[cfg(windows)]
    {
        if name.contains('\\')
            || name
                .chars()
                .any(|ch| matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        {
            return false;
        }
    }
    true
}
