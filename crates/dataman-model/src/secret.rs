//! A secret value that cannot be printed or serialized.

use std::fmt;

use zeroize::{Zeroize, ZeroizeOnDrop};

/// A password, API key or other secret.
///
/// [`Debug`] and [`Display`](fmt::Display) write `[redacted]`. The type does
/// not implement [`serde::Serialize`], so it cannot be written to JSON by
/// accident. The inner bytes are wiped when the value is dropped.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SecretString {
    value: String,
}

impl SecretString {
    /// Wrap a secret.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
        }
    }

    /// Borrow the secret for the code that must use it.
    ///
    /// Callers must not log, print or serialize the returned string.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.value
    }

    /// True when the secret is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString([redacted])")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

#[cfg(test)]
mod tests {
    use super::SecretString;

    #[test]
    fn debug_and_display_are_redacted() {
        let secret = SecretString::new("planted-password-9f3a");
        assert_eq!(format!("{secret:?}"), "SecretString([redacted])");
        assert_eq!(format!("{secret}"), "[redacted]");
        assert!(!format!("{secret:?}{secret}").contains("planted-password-9f3a"));
        assert_eq!(secret.expose(), "planted-password-9f3a");
    }
}
