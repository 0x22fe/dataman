//! Translated text, number formats and date formats.
//!
//! English, French and Spanish ship in this crate. `--lang`, then
//! `ui.language`, then the system language, then English. Regional variants
//! such as Canadian French use French. Command names, `--help`, JSON, logs
//! and MCP stay in English.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod format;
mod language;
mod loader;

pub use format::{format_date, format_decimal, format_integer};
pub use language::{Language, LanguageChoice, resolve_language};
pub use loader::{Locale, LocaleError, is_no, is_yes};

/// Re-export of the compile-time checked lookup macro.
pub use i18n_embed_fl::fl;
