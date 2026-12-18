//! Helpers shared by the `table_*` integration tests.
//!
//! Use from a test file with `mod common;` and `mod table_support;`.

#![allow(dead_code)]

use kd_api::rows::{ExternalSecretRow, PodRow};
use kd_api::view::{HasKey, SortSpec, TableId};
use kd_api::{ObjectKey, TableSnapshot};
use kd_core::model::State;
use kd_core::table::{self, Table, TableRow};
use serde::Deserialize;

use crate::common;

/// A case file of filter cases.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilterCases {
    /// The cases, in file order.
    pub cases: Vec<FilterCase>,
}

/// One filter case: the filter text and the rows expected, in display order.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilterCase {
    /// Filter text, as the UI sends it.
    pub filter: String,
    /// The translated words sent with it (the states of the ExternalSecrets in the
    /// language of the UI); none when left out.
    #[serde(default)]
    pub words: kd_api::search::ShownWords,
    /// `namespace/name` of the rows shown.
    pub expected: Vec<String>,
}

/// A case file of sort cases.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SortCases {
    /// The cases, in file order.
    pub cases: Vec<SortCase>,
}

/// One sort case: the sort and the rows expected, in display order.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SortCase {
    /// Column and direction.
    pub sort: SortSpec,
    /// `namespace/name` of the rows shown.
    pub expected: Vec<String>,
}

/// Reads a case file under `tests/fixtures/`.
pub fn read_cases<T: for<'de> Deserialize<'de>>(relative: &str) -> T {
    serde_saphyr::from_str(&common::read_fixture(relative)).expect("valid case file")
}

/// The state of a fixture and its `now`.
pub fn load_state(relative: &str) -> (State, i64) {
    let fixture = common::state_fixture(relative);
    let now = fixture.now;
    (fixture.into_state(), now)
}

/// A Pods table filled from a state fixture.
pub fn pods_table(relative: &str) -> Table<PodRow> {
    let (state, _) = load_state(relative);
    let mut pods = Table::new(TableId::Pods);
    for row in table::pod_rows(&state) {
        pods.upsert(row);
    }
    pods
}

/// An ExternalSecrets table filled from a state fixture, at its `now`.
pub fn external_secrets_table(relative: &str) -> Table<ExternalSecretRow> {
    let (state, now) = load_state(relative);
    let mut external_secrets = Table::new(TableId::ExternalSecrets);
    for row in table::external_secret_rows(&state, now) {
        external_secrets.upsert(row);
    }
    external_secrets
}

/// `namespace/name` of a key.
pub fn label(key: &ObjectKey) -> String {
    format!("{}/{}", key.namespace.as_deref().unwrap_or(""), key.name)
}

/// `namespace/name` of every row of a view, in display order.
pub fn labels<R: HasKey>(view: &TableSnapshot<R>) -> Vec<String> {
    view.rows.iter().map(|row| label(row.key())).collect()
}

/// `namespace/name` of every row a table shows now.
pub fn shown<R: TableRow>(table: &mut Table<R>) -> Vec<String> {
    labels(&table.snapshot(1, 1))
}

/// The key of a Pod from `namespace/name`.
pub fn pod_key(label: &str) -> ObjectKey {
    let (namespace, name) = label.split_once('/').expect("namespace/name");
    ObjectKey::namespaced(kd_api::Kind::Pod, namespace, name)
}
