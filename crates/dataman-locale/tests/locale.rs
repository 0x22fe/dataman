//! Language negotiation, translations, plurals, numbers and dates.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use dataman_locale::{
    Language, LanguageChoice, Locale, format_date, format_decimal, format_integer, is_no, is_yes,
    resolve_language,
};
use dataman_model::UiLanguage;
use jiff::civil::date;

#[test]
fn flag_beats_config_and_system() {
    let language = resolve_language(LanguageChoice {
        flag: Some("es"),
        config: UiLanguage::Fr,
        system: Some("en-US"),
    });
    assert_eq!(language, Language::Es);
}

#[test]
fn canadian_french_uses_french() {
    let language = resolve_language(LanguageChoice {
        flag: None,
        config: UiLanguage::Auto,
        system: Some("fr-CA"),
    });
    assert_eq!(language, Language::Fr);
}

#[test]
fn unknown_language_falls_back_to_english() {
    let language = resolve_language(LanguageChoice {
        flag: Some("de"),
        config: UiLanguage::Auto,
        system: Some("ja-JP"),
    });
    assert_eq!(language, Language::En);
}

#[test]
fn french_and_spanish_are_real_translations() {
    let english = Locale::load(Language::En).unwrap();
    let french = Locale::load(Language::Fr).unwrap();
    let spanish = Locale::load(Language::Es).unwrap();
    assert_eq!(english.text("yes"), "Yes");
    assert_eq!(french.text("yes"), "Oui");
    assert_eq!(spanish.text("yes"), "Sí");
    assert_ne!(
        french.text("foundation-help"),
        english.text("foundation-help")
    );
    assert_ne!(
        spanish.text("foundation-help"),
        english.text("foundation-help")
    );
    assert!(french.text("foundation-help").contains("Exécutez"));
    assert!(spanish.text("foundation-help").contains("Ejecute"));
    assert_ne!(
        french.text("error-catalog-damaged"),
        english.text("error-catalog-damaged")
    );
    assert_ne!(
        spanish.text("error-journal-damaged"),
        english.text("error-journal-damaged")
    );
    assert_eq!(english.text("busy"), "Busy");
    assert_eq!(french.text("busy"), "Occupé");
    assert_eq!(spanish.text("busy"), "Ocupado");
    assert_ne!(
        french.text("catalog-finished"),
        english.text("catalog-finished")
    );
    assert_ne!(
        spanish.text("error-live-unavailable"),
        english.text("error-live-unavailable")
    );
    assert_ne!(
        french.text("waiting-for-device"),
        english.text("waiting-for-device")
    );
    assert_ne!(
        french.text("stats-compression"),
        english.text("stats-compression")
    );
    assert_ne!(
        spanish.text("error-undo-unavailable"),
        english.text("error-undo-unavailable")
    );
}

#[test]
fn plurals_change_with_count() {
    let english = Locale::load(Language::En).unwrap();
    let french = Locale::load(Language::Fr).unwrap();
    let spanish = Locale::load(Language::Es).unwrap();
    assert_eq!(english.text_count("file-count", 1), "1 file");
    assert_eq!(english.text_count("file-count", 2), "2 files");
    assert_eq!(french.text_count("file-count", 1), "1 fichier");
    assert_eq!(french.text_count("file-count", 2), "2 fichiers");
    assert_eq!(spanish.text_count("file-count", 1), "1 archivo");
    assert_eq!(spanish.text_count("file-count", 2), "2 archivos");
}

#[test]
fn numbers_and_dates_follow_the_language() {
    assert_eq!(format_integer(Language::En, 1234567), "1,234,567");
    assert_eq!(
        format_integer(Language::Fr, 1234567),
        "1\u{202f}234\u{202f}567"
    );
    assert_eq!(format_integer(Language::Es, 1234567), "1.234.567");
    assert_eq!(format_decimal(Language::En, 1234.5, 1), "1,234.5");
    assert_eq!(format_decimal(Language::Fr, 1234.5, 1), "1\u{202f}234,5");
    assert_eq!(format_decimal(Language::Es, 1234.5, 1), "1.234,5");

    let english = Locale::load(Language::En).unwrap();
    let french = Locale::load(Language::Fr).unwrap();
    let spanish = Locale::load(Language::Es).unwrap();
    let day = date(2027, 3, 12);
    assert_eq!(format_date(&english, day).unwrap(), "12 March 2027");
    assert_eq!(format_date(&french, day).unwrap(), "12 mars 2027");
    assert_eq!(format_date(&spanish, day).unwrap(), "12 marzo 2027");
}

#[test]
fn yes_and_no_accept_o_and_s() {
    assert!(is_yes("o"));
    assert!(is_yes("s"));
    assert!(is_yes("oui"));
    assert!(is_yes("sí"));
    assert!(is_no("n"));
    assert!(is_no("non"));
}

#[test]
fn compile_time_macro_finds_english_text() {
    let locale = Locale::load(Language::En).unwrap();
    assert_eq!(dataman_locale::fl!(locale.loader(), "yes"), "Yes");
}
