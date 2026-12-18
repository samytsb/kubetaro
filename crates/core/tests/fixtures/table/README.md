# Table fixtures

Model-level state fixtures (the serde form of `kd_core::model::StateFixture`, as in
`chain/`) and case files for the `table` module. Rows are built from
the state with `table::pod_rows` and `table::external_secret_rows`: no decoder is needed.

| File | Content |
|---|---|
| `pods.state.yaml` | nine Pods: every severity, a Pod name shared by two namespaces (both labelled), a Pod without node, a non-ASCII waiting reason |
| `pods-filter.cases.yaml` | filter cases: case, Unicode, namespace, Status, node, ready count and restarts matches, terms ANDed, labels |
| `pods-sort.cases.yaml` | default sort and one case per Pods column |
| `eso.state.yaml` | ten ExternalSecrets (failing, late, synced, unknown, `refreshInterval: 0`, two labelled) and five stores |
| `eso-filter.cases.yaml` | filter cases on name, namespace, State (also by the French word shown, with `words`), store and labels |
| `eso-sort.cases.yaml` | Store, State and Last success columns |
| `eso-summary.expected.yaml` | the expected KPIs and segments of `eso.state.yaml` (serde form of `kd_api::charts`) |

Case files:

```yaml
cases:
  - filter: API            # or: sort: {column: name, direction: descending}
    expected: [payments/api-0, staging/api-0]   # namespace/name, in display order
```

Tests: `tests/table_filter.rs`, `tests/table_sort.rs`, `tests/table_eso_summary.rs`,
`tests/table_freeze.rs`, `tests/table_view.rs`; shared helpers in `tests/table_support/`.
`tests/table_live.rs` needs no fixture: it generates scenarios (proptest) and checks the
live order kept between snapshots against a full sort.
