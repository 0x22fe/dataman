//! Saved wizard profiles.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::SCHEMA_VERSION;
use crate::codes::ClashStyle;
use crate::config::RemovalDefault;
use crate::path::StoredPath;

/// Root of `profiles/consolidate/<name>.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConsolidateProfile {
    /// File format version.
    pub schema_version: u32,
    /// Folders to process.
    pub roots: Vec<StoredPath>,
    /// Refresh the catalog before building the plan.
    pub refresh_catalog: bool,
    /// Removal suggestions.
    pub remove: ProfileRemove,
    /// Deduplicate settings.
    pub deduplicate: ProfileDeduplicate,
    /// Organize settings.
    pub organize: ProfileOrganize,
    /// Removal method.
    pub removal: RemovalDefault,
}

impl ConsolidateProfile {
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
        if self.roots.is_empty() {
            return Err(("roots".to_string(), "must not be empty".to_string()));
        }
        Ok(())
    }
}

/// Removal rules saved in a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileRemove {
    /// Rule names the user turned on.
    pub rules: Vec<String>,
}

/// Deduplicate settings saved in a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileDeduplicate {
    /// Find exact copies.
    pub exact: bool,
    /// Near-duplicate types to include.
    pub near: Vec<String>,
    /// Prefer keepers in these folders.
    pub prefer_keepers_in: Vec<StoredPath>,
}

/// Organize settings saved in a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileOrganize {
    /// Scheme name.
    pub scheme: String,
    /// Provider id, if any.
    pub provider: Option<String>,
    /// Destination folder.
    pub into: StoredPath,
    /// Clash style.
    pub clash_style: ClashStyle,
}
