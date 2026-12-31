//! Organizational scheme files.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::SCHEMA_VERSION;

/// Root of `schemes/<name>.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Scheme {
    /// File format version.
    pub schema_version: u32,
    /// Display name.
    pub name: String,
    /// Top-level folders.
    pub folders: Vec<SchemeFolder>,
    /// What to do with files that match no rule.
    pub unmatched: UnmatchedPolicy,
}

impl Default for Scheme {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            name: String::new(),
            folders: Vec::new(),
            unmatched: UnmatchedPolicy::LeaveInPlace,
        }
    }
}

impl Scheme {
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
        if self.name.trim().is_empty() {
            return Err(("name".to_string(), "must not be empty".to_string()));
        }
        Ok(())
    }
}

/// One folder in a scheme tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SchemeFolder {
    /// Folder name.
    pub name: String,
    /// Short description used when asking a model.
    #[serde(default)]
    pub description: String,
    /// Nested folders.
    #[serde(default)]
    pub folders: Vec<SchemeFolder>,
    /// Rules for this folder. The first matching rule wins.
    #[serde(default)]
    pub rules: Vec<SchemeRule>,
    /// Optional dated subfolder pattern such as `{taken:%Y}/{taken:%m}`.
    #[serde(default)]
    pub subfolder_pattern: Option<String>,
}

/// One rule. Every clause in `all` must match.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SchemeRule {
    /// Clauses that must all match.
    pub all: Vec<SchemeRuleClause>,
}

/// One clause of a scheme rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SchemeRuleClause {
    /// File extensions without a dot.
    #[serde(default)]
    pub extension: Option<Vec<String>>,
    /// Regular expression matched against the file name.
    #[serde(default)]
    pub name_matches: Option<String>,
    /// MIME type or `type/*` pattern.
    #[serde(default)]
    pub mime: Option<String>,
    /// Required metadata field, such as `camera`.
    #[serde(default)]
    pub has_metadata: Option<String>,
}

/// What organize does with unmatched files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnmatchedPolicy {
    /// Leave the file where it is.
    LeaveInPlace,
}
