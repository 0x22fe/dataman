//! `secrets.json` envelope. Encryption itself lands in a later pull request.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::SCHEMA_VERSION;

/// Root of `secrets.json`. Labels and passwords live only inside `data`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretsFile {
    /// File format version.
    pub schema_version: u32,
    /// Key-derivation settings.
    pub kdf: SecretKdf,
    /// Data key wrapped by the master password.
    pub wrapped_key: WrappedKey,
    /// Encrypted entries.
    pub entries: Vec<SecretEntry>,
}

impl SecretsFile {
    /// Check ranges that the JSON types alone cannot enforce.
    ///
    /// # Errors
    ///
    /// Returns a path and message for the first invalid field.
    pub fn validate(&self) -> Result<(), (String, String)> {
        if self.schema_version != SCHEMA_VERSION {
            return Err((
                "schema_version".to_string(),
                format!("expected {SCHEMA_VERSION}, found {}", self.schema_version),
            ));
        }
        if self.kdf.algorithm != "argon2id" {
            return Err(("kdf.algorithm".to_string(), "must be argon2id".to_string()));
        }
        Ok(())
    }
}

/// Argon2id parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretKdf {
    /// Algorithm name.
    pub algorithm: String,
    /// Memory cost in KiB.
    pub memory_kib: u32,
    /// Pass count.
    pub passes: u32,
    /// Parallel lanes.
    pub lanes: u32,
    /// Salt, base64.
    pub salt: String,
}

/// AEAD blob.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WrappedKey {
    /// Nonce, base64.
    pub nonce: String,
    /// Ciphertext, base64.
    pub data: String,
}

/// One encrypted secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretEntry {
    /// Public identifier.
    pub id: String,
    /// Entry kind, such as `archive_password`.
    pub kind: String,
    /// Nonce, base64.
    pub nonce: String,
    /// Ciphertext, base64.
    pub data: String,
}
