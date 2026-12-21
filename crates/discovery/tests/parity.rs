//! The reports the analyzers produce for the checked-in sample repositories.

use std::path::{Path, PathBuf};

use migrate_discovery::{Language, analyze, report};
use serde_json::Value;

fn run(repo: &Path, language: Language) -> (Value, Value) {
    let meta = report::Meta {
        repo_url: Some("https://example.com/sample/app".to_owned()),
        commit: Some("0000000".to_owned()),
        generated_at: String::new(),
    };
    report::assemble(analyze(repo, language), &meta)
}

fn read(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_str(&text).expect("the fixture is JSON")
}

fn without_timestamp(mut value: Value) -> Value {
    value.as_object_mut().expect("a report is an object").remove("generatedAt");
    value
}

/// Set UPDATE_FIXTURES=1 to rewrite an expected file after an intended change.
fn expect(actual: Value, expected: &Path) {
    let actual = without_timestamp(actual);
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        let mut text = serde_json::to_string_pretty(&actual).expect("a report serializes");
        text.push('\n');
        std::fs::write(expected, text).expect("the fixture is writable");
    }
    assert_eq!(actual, without_timestamp(read(expected)), "{}", expected.display());
}

/// The Python engine's own committed example: the Rust analyzer must
/// reproduce the reference engine's report.
#[test]
fn python_sample_app_matches_the_reference_engine() {
    let engine = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/discovery/engine");
    let (document, _) = run(&engine.join("sample_app"), Language::Python);
    assert_eq!(without_timestamp(document), without_timestamp(read(&engine.join("sample_app.discovery.json"))));
}

#[test]
fn typescript_sample_app() {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let (document, details) = run(&fixtures.join("ts-app"), Language::Ecma);
    expect(document, &fixtures.join("ts-app.discovery.json"));
    expect(details, &fixtures.join("ts-app.details.json"));
}

#[test]
fn language_is_detected_from_the_files() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    assert_eq!(Language::detect(&root.join("tests/fixtures/ts-app")), Language::Ecma);
    assert_eq!(Language::detect(&root.join("../../apps/discovery/engine/sample_app")), Language::Python);
}
