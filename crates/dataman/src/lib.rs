//! Shared entry points for the `dataman` binary.
//!
//! The binary crate owns CLI parsing. Catalog and device commands call the
//! engine, as do `stats`, `find` and read-only `history`. Later pull requests
//! keep front-end dispatch here.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod cli;
pub mod tui_host;
