# End-to-end raw cluster fixtures

Raw Kubernetes objects, in the form the API server sends them, grouped by watch. The
tests turn each watch into one initial list (`init_started`, one `init_applied` per
object, `init_done`, all at `now`), replay it in the engine (decoders, state, tables,
store), then ask for the chain of `start` as the UI does
(`tests/engine/e2e_support.rs`).

```yaml
now: "2025-11-14T08:00:00Z"
start: {kind: Pod, namespace: payments, name: api-0}
watches:
  - kind: Secret          # the watched kind (k8s kind name)
    namespace: payments   # absent for a cluster-wide watch
    items: [...]          # raw objects; absent for an empty list
```

List every watched kind, even with no object: an empty list is what makes a scope live
and an absence certain. Secrets and ConfigMaps arrive as `PartialObjectMetadata`, as the
metadata-only watch receives them.

| File | Scenario | Same cluster as | Read by |
|---|---|---|---|
| `s1-key-missing-sync-failed.yaml` | S1: store not ready, ExternalSecret failing, key absent | `chain/key-missing-sync-failed-env.state.yaml` | `e2e_scenarios` |
| `s2-key-unmapped.yaml` | S2: ExternalSecret synced but key not mapped | `chain/key-unmapped-env.state.yaml` | `e2e_scenarios` |
| `s3-secret-absent.yaml` | S3: Secret absent, live Secret watch | `chain/secret-missing-env.state.yaml` | `e2e_scenarios` |
| `leak-witness.yaml` | witness values in every field that must never be kept | none | `e2e_leak` |

A scenario file must describe exactly the cluster of its model-level fixture (same
names, owner links, times and messages): `e2e_scenarios` checks that the chain computed
from the raw objects equals the chain computed from the model fixture. Change both files
together.

`leak-witness.yaml` plants `kd-witness` (base64 `a2Qtd2l0bmVzcw==`) only in values the
core must drop, and in kept raw messages only after `Bearer` (redacted). Never plant it
in a kept field (names, labels, key names, reasons): the leak test would rightly fail.
