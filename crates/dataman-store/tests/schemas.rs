//! Published JSON Schemas stay in sync with the typed documents.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::PathBuf;

use dataman_store::{PublishedSchema, published_schema};

#[test]
fn committed_schemas_match_generated_documents() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    for kind in [
        PublishedSchema::Config,
        PublishedSchema::Providers,
        PublishedSchema::Secrets,
        PublishedSchema::Scheme,
        PublishedSchema::ConsolidateProfile,
    ] {
        let path = dir.join(kind.file_name());
        let committed = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("missing published schema {}: {error}", path.display()));
        assert_eq!(
            committed.replace("\r\n", "\n"),
            published_schema(kind),
            "schemas/{} is stale",
            kind.file_name()
        );
    }
}
