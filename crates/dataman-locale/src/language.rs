//! Language choice and negotiation.

use dataman_model::UiLanguage;
use unic_langid::LanguageIdentifier;

/// A language dataman can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    /// English.
    En,
    /// French.
    Fr,
    /// Spanish.
    Es,
}

impl Language {
    /// Primary language tag.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Fr => "fr",
            Self::Es => "es",
        }
    }

    /// Fluent language identifier.
    #[must_use]
    pub fn identifier(self) -> LanguageIdentifier {
        self.as_str().parse().unwrap_or_default()
    }

    /// Parse a language tag. Regional variants use the primary language.
    ///
    /// `fr-CA` becomes French. An unknown language returns `None`.
    #[must_use]
    pub fn parse(tag: &str) -> Option<Self> {
        let primary = tag
            .split(['-', '_', '.'])
            .next()
            .unwrap_or(tag)
            .to_ascii_lowercase();
        match primary.as_str() {
            "en" => Some(Self::En),
            "fr" => Some(Self::Fr),
            "es" => Some(Self::Es),
            _ => None,
        }
    }
}

/// Inputs that choose the interface language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanguageChoice<'a> {
    /// `--lang`, if the user passed it.
    pub flag: Option<&'a str>,
    /// `ui.language` from the config.
    pub config: UiLanguage,
    /// System language tag, if known. When `None`, the live system locale is read.
    pub system: Option<&'a str>,
}

/// Choose the interface language.
///
/// Order: `--lang`, then the config, then the system language, then English.
/// An unknown `--lang` falls through to the next source.
#[must_use]
pub fn resolve_language(choice: LanguageChoice<'_>) -> Language {
    if let Some(flag) = choice.flag
        && let Some(language) = Language::parse(flag)
    {
        return language;
    }
    match choice.config {
        UiLanguage::En => return Language::En,
        UiLanguage::Fr => return Language::Fr,
        UiLanguage::Es => return Language::Es,
        UiLanguage::Auto => {}
    }
    if let Some(system) = choice.system {
        if let Some(language) = Language::parse(system) {
            return language;
        }
    } else if let Some(system) = sys_locale::get_locale()
        && let Some(language) = Language::parse(&system)
    {
        return language;
    }
    Language::En
}
