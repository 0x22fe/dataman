//! Small glob matcher for catalog exclude patterns.

/// True when `path` or its file name matches `pattern`.
///
/// `*` matches within one name, `**` matches across folders, and `?` matches
/// one character. Matching is case-sensitive.
#[must_use]
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let path = path.replace('\\', "/");
    let pattern = pattern.replace('\\', "/");
    if match_here(pattern.as_bytes(), path.as_bytes()) {
        return true;
    }
    if let Some(name) = path.rsplit('/').next() {
        return match_here(pattern.as_bytes(), name.as_bytes());
    }
    false
}

fn match_here(pattern: &[u8], text: &[u8]) -> bool {
    match_from(pattern, text)
}

fn match_from(pattern: &[u8], text: &[u8]) -> bool {
    if pattern.is_empty() {
        return text.is_empty();
    }
    if pattern.starts_with(b"**") {
        let rest = if pattern.get(2) == Some(&b'/') {
            &pattern[3..]
        } else {
            &pattern[2..]
        };
        for index in 0..=text.len() {
            if match_from(rest, &text[index..]) {
                return true;
            }
        }
        return false;
    }
    if pattern[0] == b'*' {
        let rest = &pattern[1..];
        if match_from(rest, text) {
            return true;
        }
        for index in 0..text.len() {
            if text[index] == b'/' {
                break;
            }
            if match_from(rest, &text[index + 1..]) {
                return true;
            }
        }
        return false;
    }
    if text.is_empty() {
        return false;
    }
    if pattern[0] == b'?' || pattern[0] == text[0] {
        return match_from(&pattern[1..], &text[1..]);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::glob_match;

    #[test]
    fn star_matches_one_name() {
        assert!(glob_match("*.tmp", "/tmp/a.tmp"));
        assert!(!glob_match("*.tmp", "/tmp/a.txt"));
    }

    #[test]
    fn double_star_matches_nested_folders() {
        assert!(glob_match("**/skip/**", "/home/me/skip/a.txt"));
        assert!(glob_match("secret*", "/data/secret-notes"));
    }
}
