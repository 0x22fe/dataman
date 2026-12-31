//! Shared entry points for the `dataman` binary.
//!
//! The binary crate owns CLI parsing. Later pull requests will keep front-end
//! dispatch here and leave file and database work to the engine crates.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod cli;
