# kd-core fixtures

The core tests read these files: no cluster, no network, never `~/.kube/config`.

| Folder | Format | Read by |
|---|---|---|
| `pods/` | Kubernetes objects, YAML, API server form | `decode_pod` |
| `eso/` | ExternalSecret, SecretStore, ClusterSecretStore, CRDs, YAML | `decode_eso` |
| `meta/` | Secrets and ConfigMaps as `PartialObjectMetadata`, YAML | `decode_meta` |
| `events/` | core/v1 Events, YAML | `decode_meta` |
| `chain/` | model-level state fixtures (`StateFixture`, YAML) and expected codes | `chain` |
| `table/` | model-level state fixtures (`StateFixture`, YAML) and filter, sort and summary case files | `table` |
| `replay/` | recorded deltas (`Delta`, JSON Lines) | `store::replay`, `engine` |
| `e2e/` | raw clusters: Kubernetes objects (API server form) grouped by watch, YAML | the decoders, `engine`, `chain` and `store`, end to end |

Helpers: `tests/common/mod.rs` (`fixture_path`, `read_fixture`, `yaml_to_json`,
`fixture_as_json`, `state_fixture`); `tests/engine/table_support.rs` (table cases);
`tests/engine/engine_support.rs` (generator of `replay/s1-cluster.jsonl`, engine helpers);
`tests/engine/e2e_support.rs` (raw cluster fixtures to deltas, engine run, chain request).

## Witness values (leak tests)

Every value that must never reach a core type, the store, a log, a `Debug` output or the
chain JSON contains the marker `kd-witness` (base64 form: `a2Qtd2l0bmVzcw==`). Plant it in
Secret `data`, `stringData`, `last-applied-configuration`, `spec.provider.fake.data[].value`,
template bodies, env literal `value`s, and kubelet or Event messages. Tests then assert that
the marker (plain and base64) appears nowhere in the decoded objects (`format!("{:?}")`),
in the serde JSON, or in the bytes of the store files.

## YAML notes

Quote condition statuses (`status: "True"`, `status: "False"`) so that they stay strings.
Timestamps in model-level fixtures are Unix milliseconds; in Kubernetes objects they are
RFC 3339 strings as the API server sends them.
