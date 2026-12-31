//! Data folder and versioned JSON files for dataman.
//!
//! SQLite databases and secrets encryption land in later pull requests. This
//! crate creates the OS data folder, publishes JSON Schemas, and loads or saves
//! JSON without ever replacing a damaged file.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod data_dir;
mod error;
mod json_file;
mod schema;

pub use data_dir::{DataDir, DataDirError};
pub use error::StoreError;
pub use json_file::{Loaded, load_json, save_json};
pub use schema::{PublishedSchema, published_schema, write_published_schemas};

pub use dataman_model;
