//! Origin, class and sensitivity heuristics used while cataloging.

use std::path::Path;

use dataman_model::{FileClass, Origin, Sensitivity};

/// Origin from OS locations and bundle markers.
#[must_use]
pub fn origin_for(path: &Path) -> Origin {
    let text = path.to_string_lossy();
    let lower = text.to_ascii_lowercase();
    if is_system_path(&lower) {
        Origin::System
    } else if is_temp_path(&lower) {
        Origin::Unknown
    } else if is_application_path(&lower) {
        Origin::Application
    } else if is_user_path(&lower) {
        Origin::User
    } else {
        Origin::Unknown
    }
}

/// File class from the name, MIME type and mode.
#[must_use]
pub fn class_for(name: &str, mime: Option<&str>, mode: Option<u32>) -> FileClass {
    if is_config_name(name) {
        return FileClass::Config;
    }
    if mode.is_some_and(|mode| mode & 0o111 != 0) {
        return FileClass::Executable;
    }
    if mime.is_some_and(|mime| {
        mime.starts_with("image/")
            || mime.starts_with("audio/")
            || mime.starts_with("video/")
            || mime.starts_with("text/")
            || mime.contains("pdf")
            || mime.contains("document")
    }) {
        return FileClass::Asset;
    }
    FileClass::Unknown
}

/// Sensitivity from the file name. Config files stay in scope.
#[must_use]
pub fn sensitivity_from_name(name: &str) -> Sensitivity {
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "id_rsa" | "id_dsa" | "id_ecdsa" | "id_ed25519" | "id_ecdsa_sk" | "id_ed25519_sk"
    ) || lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.ends_with(".p12")
        || lower.ends_with(".pfx")
    {
        Sensitivity::PrivateKey
    } else if lower.contains("credential")
        || lower == ".env"
        || lower.ends_with(".kdbx")
        || lower == "passwd"
        || lower == "shadow"
        || lower.ends_with(".kdb")
    {
        Sensitivity::Credentials
    } else {
        Sensitivity::None
    }
}

/// Sensitivity from the first bytes, keeping a stronger name match.
#[must_use]
pub fn sensitivity_from_header(header: &[u8], current: Sensitivity) -> Sensitivity {
    if current != Sensitivity::None {
        return current;
    }
    let text = String::from_utf8_lossy(header);
    if text.contains("PRIVATE KEY") {
        Sensitivity::PrivateKey
    } else if header.starts_with(b"\x03\xd9\xa2\x9a") {
        // KeePass database signature.
        Sensitivity::Credentials
    } else {
        current
    }
}

fn is_config_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".json")
        || lower.ends_with(".toml")
        || lower.ends_with(".yml")
        || lower.ends_with(".yaml")
        || lower.ends_with(".ini")
        || lower.ends_with(".cfg")
        || lower.ends_with(".conf")
        || lower == "config"
}

fn is_system_path(lower: &str) -> bool {
    lower.starts_with("/usr/")
        || lower.starts_with("/bin/")
        || lower.starts_with("/sbin/")
        || lower.starts_with("/lib/")
        || lower.starts_with("/etc/")
        || lower.starts_with("/system/")
        || lower.contains("/windows/")
        || lower.contains("\\windows\\")
}

fn is_temp_path(lower: &str) -> bool {
    lower.starts_with("/tmp/")
        || lower.starts_with("/var/tmp/")
        || lower.contains("/var/folders/")
        || lower.contains("/appdata/local/temp/")
        || lower.contains("\\appdata\\local\\temp\\")
}

fn is_application_path(lower: &str) -> bool {
    lower.contains(".app/")
        || lower.contains("/applications/")
        || lower.contains("/appdata/")
        || lower.contains("\\appdata\\")
        || lower.contains("/program files")
        || lower.contains("\\program files")
}

fn is_user_path(lower: &str) -> bool {
    lower.contains("/documents")
        || lower.contains("/desktop")
        || lower.contains("/downloads")
        || lower.contains("/pictures")
        || lower.contains("/music")
        || lower.contains("/videos")
        || lower.contains("\\documents")
        || lower.contains("\\desktop")
        || lower.contains("\\downloads")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::origin_for;
    use dataman_model::Origin;
    use std::path::Path;

    #[test]
    fn windows_temp_is_not_application_content() {
        assert_eq!(
            origin_for(Path::new(
                r"C:\Users\me\AppData\Local\Temp\dataman-plan\a.txt"
            )),
            Origin::Unknown
        );
        assert_eq!(
            origin_for(Path::new(r"C:\Users\me\AppData\Roaming\app\config.json")),
            Origin::Application
        );
    }
}
