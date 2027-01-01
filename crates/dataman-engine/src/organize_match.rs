//! Scheme loading and rule matching for organize.
//!
//! User rules run first. Built-in rules then place what is left. Model
//! classification is left for a later revision; organize works with no server.

use std::path::Path;

use dataman_model::{Scheme, SchemeFolder, SchemeRule, SchemeRuleClause, UnmatchedPolicy};
use dataman_store::{Loaded, Store};
use regex::Regex;

use crate::error::EngineError;

/// One cataloged file as the matcher sees it.
#[derive(Debug, Clone)]
pub struct MatchFile {
    /// File name.
    pub name: String,
    /// Lower-case extension without a dot, or empty.
    pub extension: String,
    /// MIME type, if known.
    pub mime: Option<String>,
    /// Media JSON, if known.
    pub media_json: Option<String>,
    /// True when the catalog recorded a camera tag.
    pub has_camera: bool,
    /// Modified time in nanoseconds, when known.
    pub mtime_ns: Option<i64>,
}

/// Where a file or unit should go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchHit {
    /// Destination folder relative to `--into`, using `/`.
    pub folder: String,
    /// Why it matched.
    pub reason: String,
    /// True when a user rule matched.
    pub user_rule: bool,
}

/// Load a saved scheme, or a built-in scheme named `os` or `topic`.
///
/// # Errors
///
/// Returns [`EngineError`] when the name is unknown or the file is damaged.
pub fn load_scheme(store: &Store, name: &str, language: &str) -> Result<Scheme, EngineError> {
    match store.data_dir().load_scheme(name) {
        Ok(Loaded::Current(scheme)) => {
            scheme
                .validate()
                .map_err(|(location, message)| EngineError::Safety {
                    message: format!("scheme {name}: {location}: {message}"),
                })?;
            Ok(scheme)
        }
        Ok(Loaded::Newer { .. }) => Err(EngineError::Safety {
            message: format!("scheme {name} was written by a newer dataman"),
        }),
        Err(_) => builtin_scheme(name, language).ok_or_else(|| EngineError::Safety {
            message: format!("there is no scheme named {name}"),
        }),
    }
}

/// Built-in scheme, with folder names in `language`.
#[must_use]
pub fn builtin_scheme(name: &str, language: &str) -> Option<Scheme> {
    match name {
        "os" | "by-type" | "type" => Some(os_scheme(language)),
        "topic" | "personal" => Some(topic_scheme(language)),
        _ => None,
    }
}

/// Names of built-in schemes.
#[must_use]
pub fn builtin_scheme_names() -> &'static [&'static str] {
    &["os", "topic"]
}

/// Match `file` against `scheme`, then against built-in rules.
#[must_use]
pub fn match_file(scheme: &Scheme, file: &MatchFile, language: &str) -> Option<MatchHit> {
    if let Some(hit) = match_folders(&scheme.folders, file, "", true) {
        return Some(hit);
    }
    if let Some(builtin) = builtin_scheme("os", language)
        && let Some(mut hit) = match_folders(&builtin.folders, file, "", false)
    {
        hit.reason = format!("built-in rule: {}", hit.folder);
        hit.user_rule = false;
        return Some(hit);
    }
    match scheme.unmatched {
        UnmatchedPolicy::LeaveInPlace => None,
    }
}

fn match_folders(
    folders: &[SchemeFolder],
    file: &MatchFile,
    prefix: &str,
    user_rule: bool,
) -> Option<MatchHit> {
    for folder in folders {
        let path = if prefix.is_empty() {
            folder.name.clone()
        } else {
            format!("{prefix}/{}", folder.name)
        };
        if let Some(hit) = match_folders(&folder.folders, file, &path, user_rule) {
            return Some(hit);
        }
        for rule in &folder.rules {
            if rule_matches(rule, file) {
                let folder_path = apply_pattern(&path, folder.subfolder_pattern.as_deref(), file);
                return Some(MatchHit {
                    folder: folder_path,
                    reason: format!("rule for {}", folder.name),
                    user_rule,
                });
            }
        }
    }
    None
}

fn rule_matches(rule: &SchemeRule, file: &MatchFile) -> bool {
    !rule.all.is_empty() && rule.all.iter().all(|clause| clause_matches(clause, file))
}

fn clause_matches(clause: &SchemeRuleClause, file: &MatchFile) -> bool {
    if let Some(extensions) = &clause.extension {
        let wanted = file.extension.to_ascii_lowercase();
        if !extensions
            .iter()
            .any(|item| item.trim_start_matches('.').eq_ignore_ascii_case(&wanted))
        {
            return false;
        }
    }
    if let Some(pattern) = &clause.name_matches {
        let Ok(regex) = Regex::new(pattern) else {
            return false;
        };
        if !regex.is_match(&file.name) {
            return false;
        }
    }
    if let Some(mime) = &clause.mime {
        let Some(found) = file.mime.as_deref() else {
            return false;
        };
        if !mime_matches(found, mime) {
            return false;
        }
    }
    if let Some(field) = &clause.has_metadata {
        if field.eq_ignore_ascii_case("camera") {
            if !file.has_camera {
                return false;
            }
        } else if !media_has(file.media_json.as_deref(), field) {
            return false;
        }
    }
    clause.extension.is_some()
        || clause.name_matches.is_some()
        || clause.mime.is_some()
        || clause.has_metadata.is_some()
}

fn mime_matches(found: &str, wanted: &str) -> bool {
    if let Some(prefix) = wanted.strip_suffix("/*") {
        found.starts_with(&format!("{prefix}/"))
    } else {
        found.eq_ignore_ascii_case(wanted)
    }
}

fn media_has(media: Option<&str>, field: &str) -> bool {
    let Some(media) = media else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(media) else {
        return false;
    };
    value.get(field).is_some()
}

fn apply_pattern(folder: &str, pattern: Option<&str>, file: &MatchFile) -> String {
    let Some(pattern) = pattern else {
        return folder.to_string();
    };
    let (year, month, day) = taken_ymd(file).unwrap_or((1970, 1, 1));
    let filled = pattern
        .replace("{taken:%Y}", &format!("{year:04}"))
        .replace("{taken:%m}", &format!("{month:02}"))
        .replace("{taken:%d}", &format!("{day:02}"));
    if filled.is_empty() {
        folder.to_string()
    } else {
        format!("{folder}/{filled}")
    }
}

/// Year, month and day from media tags, else from the modified time.
#[must_use]
pub fn taken_ymd(file: &MatchFile) -> Option<(i32, u32, u32)> {
    if let Some(media) = &file.media_json
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(media)
    {
        for key in ["taken", "datetime", "DateTimeOriginal", "date"] {
            if let Some(text) = value.get(key).and_then(|item| item.as_str())
                && let Some(ymd) = parse_ymd(text)
            {
                return Some(ymd);
            }
        }
    }
    file.mtime_ns.and_then(ymd_from_mtime)
}

fn ymd_from_mtime(mtime_ns: i64) -> Option<(i32, u32, u32)> {
    let secs = mtime_ns / 1_000_000_000;
    let days = secs.div_euclid(86_400);
    Some(civil_from_days(days))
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

fn parse_ymd(text: &str) -> Option<(i32, u32, u32)> {
    let digits: String = text.chars().filter(|ch| ch.is_ascii_digit()).collect();
    if digits.len() < 8 {
        return None;
    }
    let year = digits[0..4].parse().ok()?;
    let month = digits[4..6].parse().ok()?;
    let day = digits[6..8].parse().ok()?;
    Some((year, month, day))
}

/// True when media JSON records a camera.
#[must_use]
pub fn media_has_camera(media: Option<&str>) -> bool {
    let Some(media) = media else {
        return false;
    };
    let lower = media.to_ascii_lowercase();
    lower.contains("camera") || lower.contains("make") || lower.contains("model")
}

fn os_scheme(language: &str) -> Scheme {
    let names = os_names(language);
    Scheme {
        schema_version: 1,
        name: "OS".to_string(),
        folders: vec![
            folder(names.photos, "Pictures", mime_rule("image/*")),
            folder(names.music, "Audio", mime_rule("audio/*")),
            folder(names.videos, "Video", mime_rule("video/*")),
            folder(
                names.documents,
                "Documents",
                SchemeRule {
                    all: vec![SchemeRuleClause {
                        extension: Some(vec![
                            "pdf".into(),
                            "txt".into(),
                            "md".into(),
                            "doc".into(),
                            "docx".into(),
                            "odt".into(),
                            "rtf".into(),
                        ]),
                        name_matches: None,
                        mime: None,
                        has_metadata: None,
                    }],
                },
            ),
            folder(
                names.archives,
                "Archives",
                SchemeRule {
                    all: vec![SchemeRuleClause {
                        extension: Some(vec![
                            "zip".into(),
                            "tar".into(),
                            "gz".into(),
                            "tgz".into(),
                            "7z".into(),
                            "rar".into(),
                        ]),
                        name_matches: None,
                        mime: None,
                        has_metadata: None,
                    }],
                },
            ),
            folder(
                names.code,
                "Source code",
                SchemeRule {
                    all: vec![SchemeRuleClause {
                        extension: Some(vec![
                            "rs".into(),
                            "py".into(),
                            "js".into(),
                            "ts".into(),
                            "go".into(),
                            "c".into(),
                            "h".into(),
                            "cpp".into(),
                            "java".into(),
                        ]),
                        name_matches: None,
                        mime: None,
                        has_metadata: None,
                    }],
                },
            ),
        ],
        unmatched: UnmatchedPolicy::LeaveInPlace,
    }
}

fn topic_scheme(language: &str) -> Scheme {
    let names = topic_names(language);
    Scheme {
        schema_version: 1,
        name: "Topic".to_string(),
        folders: vec![
            SchemeFolder {
                name: names.finance.to_string(),
                description: "Money, tax and investment records".to_string(),
                folders: vec![SchemeFolder {
                    name: names.taxes.to_string(),
                    description: "Tax returns and supporting forms".to_string(),
                    folders: Vec::new(),
                    rules: vec![SchemeRule {
                        all: vec![
                            SchemeRuleClause {
                                extension: Some(vec!["pdf".into()]),
                                name_matches: None,
                                mime: None,
                                has_metadata: None,
                            },
                            SchemeRuleClause {
                                extension: None,
                                name_matches: Some("(?i)(tax|1099|w-?2)".to_string()),
                                mime: None,
                                has_metadata: None,
                            },
                        ],
                    }],
                    subfolder_pattern: None,
                }],
                rules: Vec::new(),
                subfolder_pattern: None,
            },
            SchemeFolder {
                name: names.photos.to_string(),
                description: "Pictures taken with a camera or phone".to_string(),
                folders: Vec::new(),
                rules: vec![SchemeRule {
                    all: vec![
                        SchemeRuleClause {
                            extension: None,
                            name_matches: None,
                            mime: Some("image/*".to_string()),
                            has_metadata: None,
                        },
                        SchemeRuleClause {
                            extension: None,
                            name_matches: None,
                            mime: None,
                            has_metadata: Some("camera".to_string()),
                        },
                    ],
                }],
                subfolder_pattern: Some("{taken:%Y}/{taken:%m}".to_string()),
            },
            folder(names.documents, "Documents", mime_rule("text/*")),
        ],
        unmatched: UnmatchedPolicy::LeaveInPlace,
    }
}

struct OsNames {
    photos: &'static str,
    music: &'static str,
    videos: &'static str,
    documents: &'static str,
    archives: &'static str,
    code: &'static str,
}

struct TopicNames {
    finance: &'static str,
    taxes: &'static str,
    photos: &'static str,
    documents: &'static str,
}

fn os_names(language: &str) -> OsNames {
    match language {
        "fr" => OsNames {
            photos: "Photos",
            music: "Musique",
            videos: "Vidéos",
            documents: "Documents",
            archives: "Archives",
            code: "Code",
        },
        "es" => OsNames {
            photos: "Fotos",
            music: "Música",
            videos: "Vídeos",
            documents: "Documentos",
            archives: "Archivos",
            code: "Código",
        },
        _ => OsNames {
            photos: "Photos",
            music: "Music",
            videos: "Videos",
            documents: "Documents",
            archives: "Archives",
            code: "Code",
        },
    }
}

fn topic_names(language: &str) -> TopicNames {
    match language {
        "fr" => TopicNames {
            finance: "Finance",
            taxes: "Impôts",
            photos: "Photos",
            documents: "Documents",
        },
        "es" => TopicNames {
            finance: "Finanzas",
            taxes: "Impuestos",
            photos: "Fotos",
            documents: "Documentos",
        },
        _ => TopicNames {
            finance: "Finance",
            taxes: "Taxes",
            photos: "Photos",
            documents: "Documents",
        },
    }
}

fn folder(name: &str, description: &str, rule: SchemeRule) -> SchemeFolder {
    SchemeFolder {
        name: name.to_string(),
        description: description.to_string(),
        folders: Vec::new(),
        rules: vec![rule],
        subfolder_pattern: None,
    }
}

fn mime_rule(mime: &str) -> SchemeRule {
    SchemeRule {
        all: vec![SchemeRuleClause {
            extension: None,
            name_matches: None,
            mime: Some(mime.to_string()),
            has_metadata: None,
        }],
    }
}

/// Extension used by scheme rules. `.tar.gz` stays whole.
#[must_use]
pub fn rule_extension(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    for compound in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"] {
        if lower.ends_with(compound) {
            return compound.trim_start_matches('.').to_string();
        }
    }
    Path::new(name)
        .extension()
        .map(|ext| ext.to_string_lossy().into_owned())
        .unwrap_or_default()
}
