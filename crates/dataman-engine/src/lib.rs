//! Engine for catalog, devices and later file-changing commands.
//!
//! Front ends call this crate. They do not open databases or touch user files.
//! Cataloging lists names and metadata first, then reads each file once.
//! Nothing is written outside the data folder.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod catalog;
mod classify;
mod devices;
mod error;
mod glob;
mod lock;

pub use catalog::{CatalogReport, CatalogRequest, run_catalog};
pub use devices::{DeviceReport, list_devices};
pub use error::EngineError;

pub use dataman_analyze::CancelToken;
pub use dataman_model;
pub use dataman_platform;
pub use dataman_store;
