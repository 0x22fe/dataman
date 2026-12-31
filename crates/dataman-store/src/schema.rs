//! Published JSON Schemas for dataman files.

use std::fs;
use std::path::Path;

use dataman_model::{Config, ConsolidateProfile, ProvidersFile, Scheme, SecretsFile};
use schemars::schema_for;

use crate::error::StoreError;

/// JSON Schema documents published by this build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishedSchema {
    /// `config.json`.
    Config,
    /// `providers.json`.
    Providers,
    /// `secrets.json`.
    Secrets,
    /// `schemes/<name>.json`.
    Scheme,
    /// `profiles/consolidate/<name>.json`.
    ConsolidateProfile,
}

impl PublishedSchema {
    /// File name under `schemas/`.
    #[must_use]
    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Config => "config.schema.json",
            Self::Providers => "providers.schema.json",
            Self::Secrets => "secrets.schema.json",
            Self::Scheme => "scheme.schema.json",
            Self::ConsolidateProfile => "consolidate-profile.schema.json",
        }
    }
}

/// Return the published JSON Schema for `kind` as pretty JSON.
#[must_use]
pub fn published_schema(kind: PublishedSchema) -> String {
    let schema = match kind {
        PublishedSchema::Config => schema_for!(Config),
        PublishedSchema::Providers => schema_for!(ProvidersFile),
        PublishedSchema::Secrets => schema_for!(SecretsFile),
        PublishedSchema::Scheme => schema_for!(Scheme),
        PublishedSchema::ConsolidateProfile => schema_for!(ConsolidateProfile),
    };
    match serde_json::to_string_pretty(&schema) {
        Ok(mut text) => {
            text.push('\n');
            text
        }
        Err(_) => "{}\n".to_string(),
    }
}

/// Write every published schema into `dir`.
///
/// # Errors
///
/// Returns [`StoreError::Io`] when a file cannot be written.
pub fn write_published_schemas(dir: impl AsRef<Path>) -> Result<(), StoreError> {
    let dir = dir.as_ref();
    fs::create_dir_all(dir).map_err(|source| StoreError::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    for kind in [
        PublishedSchema::Config,
        PublishedSchema::Providers,
        PublishedSchema::Secrets,
        PublishedSchema::Scheme,
        PublishedSchema::ConsolidateProfile,
    ] {
        let path = dir.join(kind.file_name());
        fs::write(&path, published_schema(kind))
            .map_err(|source| StoreError::Io { path, source })?;
    }
    Ok(())
}
