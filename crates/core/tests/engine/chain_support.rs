//! What the `chain_*` integration tests share: the cases of `tests/fixtures/chain/`.

use kd_api::ObjectKey;
use kd_core::model::StateFixture;
use serde_json::Value;

use crate::common;

/// Every case of the chain fixture folder: its state, start and `now`.
pub fn fixture_cases() -> Vec<(String, StateFixture, ObjectKey)> {
    let folder = common::fixture_path("chain");
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .expect("chain fixture folder")
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let file_name = entry.file_name().to_string_lossy().to_string();
            file_name
                .strip_suffix(".state.yaml")
                .map(|name| name.to_string())
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let fixture = common::state_fixture(&format!("chain/{name}.state.yaml"));
            let expected: Value = serde_saphyr::from_str(&common::read_fixture(&format!(
                "chain/{name}.expected.yaml"
            )))
            .expect("expected YAML");
            let start: ObjectKey =
                serde_json::from_value(expected["start"].clone()).expect("start key");
            (name, fixture, start)
        })
        .collect()
}
