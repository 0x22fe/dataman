//! Number and date formats for each language.

use jiff::civil::Date;

use crate::language::Language;
use crate::loader::Locale;

/// Format an integer with the language's grouping separator.
#[must_use]
pub fn format_integer(language: Language, value: i64) -> String {
    let negative = value < 0;
    let digits = value.unsigned_abs().to_string();
    let grouped = group_digits(language, &digits);
    if negative {
        format!("-{grouped}")
    } else {
        grouped
    }
}

/// Format a decimal with the language's separators.
#[must_use]
pub fn format_decimal(language: Language, value: f64, fraction_digits: usize) -> String {
    let negative = value.is_sign_negative() && value != 0.0;
    let abs = value.abs();
    let formatted = format!("{abs:.fraction_digits$}");
    let (whole, fraction) = formatted
        .split_once('.')
        .unwrap_or((formatted.as_str(), ""));
    let mut out = group_digits(language, whole);
    if fraction_digits > 0 {
        out.push(decimal_separator(language));
        out.push_str(fraction);
    }
    if negative { format!("-{out}") } else { out }
}

/// Format a civil date as `12 March 2027` in the chosen language.
///
/// # Errors
///
/// Returns [`crate::LocaleError`] when translations cannot be loaded.
pub fn format_date(locale: &Locale, date: Date) -> Result<String, crate::LocaleError> {
    let month_id = format!("month-{}", date.month());
    let month = locale.text(&month_id);
    Ok(locale.text_args(
        "date-long",
        &[
            ("day", date.day().to_string()),
            ("month", month),
            ("year", date.year().to_string()),
        ],
    ))
}

fn group_digits(language: Language, digits: &str) -> String {
    let separator = grouping_separator(language);
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(separator);
        }
        out.push(ch);
    }
    out
}

fn grouping_separator(language: Language) -> char {
    match language {
        Language::En => ',',
        Language::Fr => '\u{202f}',
        Language::Es => '.',
    }
}

fn decimal_separator(language: Language) -> char {
    match language {
        Language::En => '.',
        Language::Fr | Language::Es => ',',
    }
}
