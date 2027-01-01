//! The fixtures of `tests/fixtures/`, for every test program of kd-core. Some of them use only
//! a part of these helpers.

#![allow(dead_code)]

use std::path::PathBuf;

use kd_core::model::StateFixture;

/// Absolute path of a fixture, from its path under `tests/fixtures/`.
pub fn fixture_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(relative)
}

/// Reads a fixture file as text.
pub fn read_fixture(relative: &str) -> String {
    let path = fixture_path(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Converts a YAML document (a Kubernetes object written as YAML) to the JSON text the
/// decoders take.
pub fn yaml_to_json(yaml: &str) -> String {
    let value: serde_json::Value = serde_saphyr::from_str(yaml).expect("valid YAML");
    serde_json::to_string(&value).expect("JSON")
}

/// Reads a YAML fixture of a Kubernetes object and returns its JSON text.
pub fn fixture_as_json(relative: &str) -> String {
    yaml_to_json(&read_fixture(relative))
}

/// Reads a model-level state fixture (YAML, serde form of the model types).
pub fn state_fixture(relative: &str) -> StateFixture {
    serde_saphyr::from_str(&read_fixture(relative)).expect("valid state fixture")
}
