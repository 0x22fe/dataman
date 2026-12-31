//! Redact paths and host names before a log leaves the machine.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use serde_json::Value;

use crate::error::LogError;

/// Redacted logs ready to show the user before saving.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportPreview {
    /// Combined redacted text, one original file after another.
    pub text: String,
    /// Number of log files included.
    pub files: usize,
}

/// Read every log and crash report in `logs_dir` and return a redacted preview.
///
/// Folder and file names become codes that stay the same for the whole export.
/// The current user name and computer name are removed.
///
/// # Errors
///
/// Returns [`LogError`] when a file cannot be read or a line is not JSON.
pub fn export_logs(logs_dir: &Path) -> Result<ExportPreview, LogError> {
    let mut redactor = Redactor::from_environment();
    let mut files = list_log_files(logs_dir)?;
    files.sort();
    let mut text = String::new();
    for path in &files {
        let contents = read_log_file(path)?;
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("# {}\n", file_label(path)));
        for line in contents.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let redacted = redact_line(line, path, &mut redactor)?;
            text.push_str(&redacted);
            text.push('\n');
        }
    }
    Ok(ExportPreview {
        text,
        files: files.len(),
    })
}

/// Redact paths, the user name and the computer name in `text`.
#[must_use]
pub fn redact_text(text: &str) -> String {
    let mut redactor = Redactor::from_environment();
    redactor.redact_free_text(text)
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "log".to_string())
}

fn list_log_files(logs_dir: &Path) -> Result<Vec<PathBuf>, LogError> {
    let mut files = Vec::new();
    let entries = match fs::read_dir(logs_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(files),
        Err(source) => return Err(LogError::io(logs_dir, source)),
    };
    for entry in entries {
        let entry = entry.map_err(|source| LogError::io(logs_dir, source))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.ends_with(".jsonl")
            || name.ends_with(".jsonl.gz")
            || (name.starts_with("crash-") && name.ends_with(".json"))
        {
            files.push(path);
        }
    }
    Ok(files)
}

fn read_log_file(path: &Path) -> Result<String, LogError> {
    let file = File::open(path).map_err(|source| LogError::io(path, source))?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if name.ends_with(".gz") {
        let mut decoder = GzDecoder::new(file);
        let mut text = String::new();
        decoder
            .read_to_string(&mut text)
            .map_err(|source| LogError::io(path, source))?;
        Ok(text)
    } else {
        let mut text = String::new();
        let mut reader = BufReader::new(file);
        reader
            .read_to_string(&mut text)
            .map_err(|source| LogError::io(path, source))?;
        Ok(text)
    }
}

fn redact_line(line: &str, path: &Path, redactor: &mut Redactor) -> Result<String, LogError> {
    match serde_json::from_str::<Value>(line) {
        Ok(mut value) => {
            redactor.redact_value(&mut value);
            serde_json::to_string(&value).map_err(|source| LogError::Json {
                path: path.to_path_buf(),
                source,
            })
        }
        Err(_) => Ok(redactor.redact_free_text(line)),
    }
}

/// Consistent mapping from real names to export codes.
struct Redactor {
    names: BTreeMap<String, String>,
    next_dir: u32,
    next_file: u32,
    user_names: Vec<String>,
    host_names: Vec<String>,
}

impl Redactor {
    fn from_environment() -> Self {
        let mut user_names = Vec::new();
        for key in ["USER", "USERNAME", "LOGNAME"] {
            if let Ok(value) = std::env::var(key)
                && !value.is_empty()
            {
                user_names.push(value);
            }
        }
        let mut host_names = Vec::new();
        for key in ["HOSTNAME", "COMPUTERNAME"] {
            if let Ok(value) = std::env::var(key)
                && !value.is_empty()
            {
                host_names.push(value);
            }
        }
        if let Ok(name) = fs::read_to_string("/etc/hostname") {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                host_names.push(trimmed.to_string());
            }
        }
        Self {
            names: BTreeMap::new(),
            next_dir: 1,
            next_file: 1,
            user_names,
            host_names,
        }
    }

    fn redact_value(&mut self, value: &mut Value) {
        match value {
            Value::String(text) => {
                *text = self.redact_free_text(text);
            }
            Value::Array(items) => {
                for item in items {
                    self.redact_value(item);
                }
            }
            Value::Object(map) => {
                for (key, item) in map.iter_mut() {
                    if is_secret_key(key) {
                        *item = Value::String("[redacted]".to_string());
                    } else {
                        self.redact_value(item);
                    }
                }
            }
            _ => {}
        }
    }

    fn redact_free_text(&mut self, text: &str) -> String {
        let mut out = text.to_string();
        for name in &self.user_names {
            out = replace_token(&out, name, "[user]");
        }
        for name in &self.host_names {
            out = replace_token(&out, name, "[host]");
        }
        if looks_like_path(&out) {
            return self.code_for_path(&out);
        }
        self.replace_paths(&out)
    }

    fn replace_paths(&mut self, text: &str) -> String {
        let mut out = String::new();
        let chars: Vec<char> = text.chars().collect();
        let mut index = 0;
        while index < chars.len() {
            if let Some((end, path)) = take_path(&chars, index) {
                out.push_str(&self.code_for_path(&path));
                index = end;
            } else {
                out.push(chars[index]);
                index += 1;
            }
        }
        out
    }

    fn code_for_path(&mut self, path: &str) -> String {
        let windows = path.contains('\\') || path.chars().nth(1) == Some(':');
        let separator = if windows { '\\' } else { '/' };
        let mut parts = Vec::new();
        let mut rest = path;
        if let Some(stripped) = rest.strip_prefix('/') {
            parts.push(String::new());
            rest = stripped;
        } else if rest.len() >= 2 && rest.as_bytes()[1] == b':' {
            parts.push(rest[..2].to_string());
            rest = rest[2..].trim_start_matches(['\\', '/']);
        }
        for component in rest.split(['/', '\\']) {
            if component.is_empty() {
                continue;
            }
            parts.push(component.to_string());
        }
        if parts.is_empty() {
            return path.to_string();
        }
        let last = parts.len() - 1;
        let mut coded = Vec::new();
        for (offset, part) in parts.iter().enumerate() {
            if part.is_empty() {
                coded.push(String::new());
                continue;
            }
            if offset == 0 && part.len() == 2 && part.as_bytes()[1] == b':' {
                coded.push(part.clone());
                continue;
            }
            let kind = if offset == last {
                NameKind::File
            } else {
                NameKind::Dir
            };
            coded.push(self.code_for_name(part, kind));
        }
        if path.starts_with('/') {
            format!(
                "/{}",
                coded
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join("/")
            )
        } else if windows {
            coded.join(&separator.to_string())
        } else {
            coded.join("/")
        }
    }

    fn code_for_name(&mut self, name: &str, kind: NameKind) -> String {
        if let Some(existing) = self.names.get(name) {
            return existing.clone();
        }
        let code = match kind {
            NameKind::Dir => {
                let code = format!("d{}", self.next_dir);
                self.next_dir += 1;
                code
            }
            NameKind::File => {
                let code = format!("f{}", self.next_file);
                self.next_file += 1;
                code
            }
        };
        self.names.insert(name.to_string(), code.clone());
        code
    }
}

#[derive(Clone, Copy)]
enum NameKind {
    Dir,
    File,
}

fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.contains("password")
        || lower.contains("secret")
        || lower.contains("token")
        || lower.contains("api_key")
        || lower == "authorization"
}

fn take_path(chars: &[char], start: usize) -> Option<(usize, String)> {
    if start > 0 && is_path_char(chars[start - 1]) {
        return None;
    }
    let unix = chars[start] == '/'
        && chars
            .get(start + 1)
            .is_some_and(|ch| is_name_char(*ch) || *ch == '/');
    let windows = start + 2 < chars.len()
        && chars[start].is_ascii_alphabetic()
        && chars[start + 1] == ':'
        && (chars[start + 2] == '\\' || chars[start + 2] == '/');
    if !unix && !windows {
        return None;
    }
    let mut end = start + 1;
    while end < chars.len() && is_path_char(chars[end]) {
        end += 1;
    }
    if end - start < 2 {
        return None;
    }
    Some((end, chars[start..end].iter().collect()))
}

fn is_path_char(ch: char) -> bool {
    is_name_char(ch) || matches!(ch, '/' | '\\' | ':' | '.' | '-' | '_' | '+' | '@')
}

fn looks_like_path(text: &str) -> bool {
    let unix = text.starts_with('/') && text.len() > 1;
    let windows = text.len() >= 3
        && text.as_bytes()[0].is_ascii_alphabetic()
        && text.as_bytes()[1] == b':'
        && (text.as_bytes()[2] == b'\\' || text.as_bytes()[2] == b'/');
    unix || windows
}

fn is_name_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '.' | '-' | '_' | '+' | '@')
}

fn replace_token(text: &str, token: &str, replacement: &str) -> String {
    if token.is_empty() {
        return text.to_string();
    }
    text.replace(token, replacement)
}

#[cfg(test)]
mod tests {
    use super::{Redactor, export_logs};
    use std::fs;

    #[test]
    fn same_name_keeps_the_same_code() {
        let mut redactor = Redactor::from_environment();
        let first = redactor.redact_free_text("opened /home/alex/Photos/a.jpg");
        let second = redactor.redact_free_text("moved /home/alex/Photos/b.jpg");
        assert!(first.contains("/d"));
        let photos_code = first
            .split('/')
            .find(|part| part.starts_with('d') && first.contains(&format!("/{part}/")))
            .unwrap()
            .to_string();
        assert!(second.contains(&format!("/{photos_code}/")));
        assert!(!first.contains("Photos"));
        assert!(!first.contains("alex"));
    }

    #[test]
    fn export_reads_plain_logs() {
        let dir = std::env::temp_dir().join(format!(
            "dataman-export-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("dataman-1-1-0.jsonl"),
            "{\"message\":\"read /tmp/secret-folder/file.txt\"}\n",
        )
        .unwrap();
        let preview = export_logs(&dir).unwrap();
        assert_eq!(preview.files, 1);
        assert!(!preview.text.contains("secret-folder"));
        assert!(!preview.text.contains("file.txt"));
        let _ = fs::remove_dir_all(&dir);
    }
}
