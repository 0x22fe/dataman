//! Load Fluent files and look up messages.

use std::borrow::Cow;
use std::sync::Arc;

use crate::language::Language;
use i18n_embed::fluent::FluentLanguageLoader;
use i18n_embed::{I18nAssets, LanguageLoader};
use rust_embed::RustEmbed;

/// Embedded translation files. Each language is one file, as the plan requires.
#[derive(RustEmbed)]
#[folder = "i18n/"]
struct Translations;

/// Assets that map a regional tag such as `fr-CA` onto `fr/dataman-locale.ftl`.
struct FlatAssets;

impl I18nAssets for FlatAssets {
    fn get_files(&self, file_path: &str) -> Vec<Cow<'static, [u8]>> {
        if let Some(file) = Translations::get(file_path) {
            return vec![file.data];
        }
        let language = file_path
            .split(['/', '\\'])
            .next()
            .unwrap_or(file_path)
            .split(['-', '_'])
            .next()
            .unwrap_or(file_path);
        let name = format!("{language}/dataman-locale.ftl");
        Translations::get(&name)
            .map(|file| vec![file.data])
            .unwrap_or_default()
    }

    fn filenames_iter(&self) -> Box<dyn Iterator<Item = String> + '_> {
        Box::new(Translations::iter().map(|name| name.into_owned()))
    }
}

/// Failure while loading translations.
#[derive(Debug, thiserror::Error)]
pub enum LocaleError {
    /// A Fluent file could not be loaded.
    #[error("cannot load translations: {0}")]
    Load(String),
}

/// Loaded translations for one language.
#[derive(Clone)]
pub struct Locale {
    language: Language,
    loader: Arc<FluentLanguageLoader>,
}

impl Locale {
    /// Load `language`, falling back to English for any missing message.
    ///
    /// # Errors
    ///
    /// Returns [`LocaleError`] when the embedded files cannot be parsed.
    pub fn load(language: Language) -> Result<Self, LocaleError> {
        let fallback = Language::En.identifier();
        let loader = FluentLanguageLoader::new("dataman_locale", fallback);
        loader
            .load_fallback_language(&FlatAssets)
            .map_err(|error| LocaleError::Load(error.to_string()))?;
        let requested = language.identifier();
        loader
            .load_languages(&FlatAssets, &[requested])
            .map_err(|error| LocaleError::Load(error.to_string()))?;
        loader.set_use_isolating(false);
        Ok(Self {
            language,
            loader: Arc::new(loader),
        })
    }

    /// Language currently shown.
    #[must_use]
    pub fn language(&self) -> Language {
        self.language
    }

    /// Look up a message with no arguments.
    #[must_use]
    pub fn text(&self, id: &str) -> String {
        self.loader.get(id)
    }

    /// Look up a message with Fluent arguments.
    #[must_use]
    pub fn text_args(&self, id: &str, args: &[(&str, String)]) -> String {
        let mut map = std::collections::HashMap::new();
        for (key, value) in args {
            map.insert(*key, value.as_str());
        }
        self.loader.get_args(id, map)
    }

    /// Look up a plural message whose selector is `count`.
    #[must_use]
    pub fn text_count(&self, id: &str, count: i64) -> String {
        let mut map = std::collections::HashMap::new();
        map.insert("count", count);
        self.loader.get_args(id, map)
    }

    /// The underlying Fluent loader, for the [`fl`](crate::fl) macro.
    #[must_use]
    pub fn loader(&self) -> &FluentLanguageLoader {
        &self.loader
    }
}

/// True when `input` is a yes answer in any shipped language.
///
/// Keys stay the same in every language. Yes also accepts `o` and `s`.
#[must_use]
pub fn is_yes(input: &str) -> bool {
    matches!(
        input.trim().to_ascii_lowercase().as_str(),
        "y" | "yes" | "o" | "oui" | "s" | "si" | "sí"
    )
}

/// True when `input` is a no answer in any shipped language.
#[must_use]
pub fn is_no(input: &str) -> bool {
    matches!(
        input.trim().to_ascii_lowercase().as_str(),
        "n" | "no" | "non"
    )
}
