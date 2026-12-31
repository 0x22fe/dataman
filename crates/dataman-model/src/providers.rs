//! `providers.json` contents.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::SCHEMA_VERSION;

/// Root of `providers.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProvidersFile {
    /// File format version.
    pub schema_version: u32,
    /// Configured model servers.
    pub providers: Vec<Provider>,
}

impl Default for ProvidersFile {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            providers: Vec::new(),
        }
    }
}

impl ProvidersFile {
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
        for (index, provider) in self.providers.iter().enumerate() {
            if provider.id.trim().is_empty() {
                return Err((
                    format!("providers.{index}.id"),
                    "must not be empty".to_string(),
                ));
            }
            if !(0.0..=1.0).contains(&provider.min_confidence) {
                return Err((
                    format!("providers.{index}.min_confidence"),
                    "must be between 0 and 1".to_string(),
                ));
            }
        }
        Ok(())
    }
}

/// One LLM or decision-model server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    /// Stable identifier used in profiles.
    pub id: String,
    /// API kind.
    pub kind: ProviderKind,
    /// Server base URL.
    pub base_url: String,
    /// Model name.
    pub model: String,
    /// Secrets entry id, if the server needs a key.
    pub api_key_ref: Option<String>,
    /// Minimum confidence to accept a choice.
    pub min_confidence: f64,
}

/// Supported provider APIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// OpenAI-compatible chat completions.
    OpenaiChat,
    /// System One decision API.
    SystemOne,
    /// OpenAI Decisions API.
    OpenaiDecisions,
}
