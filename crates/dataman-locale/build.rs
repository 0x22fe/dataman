//! Fail the build when the English text file is missing or invalid.

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest = match env::var("CARGO_MANIFEST_DIR") {
        Ok(dir) => PathBuf::from(dir),
        Err(error) => panic!("CARGO_MANIFEST_DIR is missing: {error}"),
    };
    let english = manifest.join("i18n").join("en").join("dataman-locale.ftl");
    println!("cargo:rerun-if-changed={}", english.display());
    let source = fs::read_to_string(&english).unwrap_or_else(|error| {
        panic!("missing English text file {}: {error}", english.display());
    });
    let resource = fluent_syntax::parser::parse(source.as_str()).unwrap_or_else(|(_, errors)| {
        panic!(
            "English text file {} is not valid Fluent: {errors:?}",
            english.display()
        );
    });
    let mut messages = 0_usize;
    for entry in resource.body {
        if matches!(entry, fluent_syntax::ast::Entry::Message(_)) {
            messages += 1;
        }
    }
    if messages == 0 {
        panic!(
            "English text file {} contains no messages",
            english.display()
        );
    }
}
