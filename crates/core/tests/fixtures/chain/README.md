# Chain fixtures

Model-level state fixtures for the "Why?" chain (`kd_core::chain`). No
decoder is needed: each state is the serde form of `kd_core::model::StateFixture` in YAML
(see `example-state.yaml`), read with `common::state_fixture` and turned into a `State`
with `StateFixture::into_state`.

## One case is a pair

- `<case>.state.yaml`: the state, its `now`, and the freshness of each scope. Scopes not
  listed are untracked.
- `<case>.expected.yaml`: the starting object and the expected codes. Tests compare codes,
  never text.

```yaml
start: {kind: Pod, namespace: payments, name: api-0}
outcome: anomaly            # anomaly | no_anomaly | incomplete_decode | start_not_found
tracks:                     # every track, main track first, always compared
  - rule: rule.key_unmapped
    severity: error         # error | warning
    certainty: certain      # certain | probable
    path: [ExternalSecret payments/db, Secret payments/db, Pod payments/api-0]
fixes:                      # every fix, always compared
  - {track: 0, code: fix.add_key_to_spec_data, params: {namespace: payments, name: db, key: password}}
nodes:                      # optional: only the listed nodes are checked
  - object: Secret payments/db
    reason: reason.key_absent
    rule: rule.key_unmapped # always compared: leave it out to expect no rule
    role: link              # the next fields are compared only when present
    certainty: certain
    freshness: live         # the `state` tag of the freshness
    params: {key: password, container: api}
    raw_message: "..."
    condition_reason: SecretSyncedError   # condition, kubelet or Event reason
    undecoded_version: v1
edges:                      # optional: the whole edge list
  - Pod payments/api-0 -edge.secret_key_ref-> Secret payments/db key=password container=api
groups:                     # optional: the whole group list
  - members: [Pod payments/api-0, Pod payments/api-1]
    counts: [{status: Running, count: 1}, {status: CreateContainerConfigError, count: 1}]
label: {all_live: false, based_on: 1763107140000}   # optional
```

Objects are written `Kind namespace/name`, or `Kind name` when cluster-scoped. When a case
fails, the test prints the whole actual document in this format, so a new case can start
from it (check every line before you keep it).

## Adding a rule or a case

1. Write `<case>.state.yaml` and `<case>.expected.yaml` here.
2. Add one test function to `tests/engine/chain_fixtures.rs` (the test
   `every_fixture_pair_has_a_test` fails until you do).
3. Run `cargo test -p kd-core --test engine chain_fixtures::`.

Every pair also feeds the schema test (`tests/engine/chain_schema.rs`) and the property tests
(`tests/engine/chain_properties.rs`: delta order, undecoded objects, no blame without message).

## Cases

The main cases, each via `secretKeyRef` and via volume `items[]`:

| Case | What it shows |
|---|---|
| `secret-missing-env`, `secret-missing-volume` | Secret absent (live watch: certain); the volume case is scenario S3 (store absent) |
| `key-missing-sync-failed-env`, `-volume` | key absent with sync failed; the env case is scenario S1 (store denied) |
| `key-unmapped-env`, `-volume` | key not mapped by the ExternalSecret (scenario S2) |
| `key-undetermined-env`, `-volume` | cause undetermined (`dataFrom`, template) |
| `optional-reference` | `optional: true` gives no error |
| `secret-stale` | stale Secret: a warning (scenario S4) |
| `forbidden-link` | 403 links inferred from their referrer, probable lead (scenario S5) |
| `absent-unconfirmed` | "absent ?" on a cached list, probable; global label from the cache |
| `absent-verified-get` | absence proven by a targeted metadata GET |
| `negative-config-map`, `negative-run-as-non-root` | a ConfigMap or `runAsNonRoot` failure never blames a Secret |
| `negative-run-as-non-root-forbidden` | the same with Secrets forbidden (403): the Secret node stays, its lead is only a warning |

Explicit outputs and complements: `config-map-key-missing`, `creation-policy-none`
(no "writes" edge, "not managed by ESO"), `creation-policy-none-healthy`,
`key-absent-without-evidence` (managedFields alone never proves a key absence),
`image-pull-denied`, `image-pull-secret-absent` and `image-pull-tag-not-found`
(imagePullSecret rule: error, warning, nothing), `es-store-not-ready`,
`es-per-entry-untracked`, `es-synced`, `es-unknown` and `es-synced-target-absent` (chains
started from the ESO table), `no-anomaly`, `incomplete-decode`, `undecoded-secret`,
`siblings` (group counts and direct owner), `start-not-found`.

Evidence and freshness edge cases:

| Case | What it shows |
|---|---|
| `namespace-named-secret` | the name must follow the kind word; `Secret payments/db` never names Secret `payments` |
| `key-name-with-dot` | `config.json` is one key name, it does not name key `config` |
| `key-read-twice`, `config-map-key-read-twice` | one absent key read by a variable and by a volume: found by the one the message names |
| `failed-mount-over` | a `FailedMount` Event from before the first start of a container does not name the state of its Pod |
| `evicted` | the message of the status of the Pod says why, not its container |
| `oom-killed` | a container that ended without a message: its reason and its exit code name the state |
| `running-not-ready` | a container that runs without being ready is a warning, and still the cause before a stale Secret |
| `crash-loop-running` | a container that runs again between two crashes: its Pod still fails, for how the last run ended |
| `external-secrets-forbidden` | ExternalSecrets forbidden (403): the writer is inferred from the Secret ownerReference, the verdict is probable, the label is not live |
| `external-secrets-not-served` | a cluster without External Secrets: nothing writes its Secrets, a missing one is certain |
| `absent-untracked-scope` | a Secret missing from an untracked scope shows "absent ?", never "absent (404)" |

## Conventions and limits

- `now` is 1763107200000 in every case; cached scopes are one minute older.
- A targeted metadata GET that answered 404 has no per-object slot in `State` yet.
  Until it has one, a scope whose freshness is `{state: absent, proof: {source: get}}`
  means "this namespace is known through targeted GETs": objects found there are live,
  objects missing from it are verified absent.
- A Secret or a ConfigMap is "absent (404)" only with a proof: a live list or a
  targeted GET. Missing from a cached list, a possibly stale watch, a cached GET result
  (`{state: absent, proof: {source: cached_list}}`) or an untracked scope, it is
  "absent ?" (`absent_unconfirmed`), and its verdict is probable. Other kinds missing
  from a cached list are "absent (404) · cache", and stay "not tracked" without a source.
- A forbidden (403) scope crossed by the chain makes the global label not live, even
  when no node comes from it.
- A message names a Secret or a ConfigMap only when the name follows the kind word
  (`secret "db"`, `Secret payments/db` in the Pod namespace, `secrets (regcred, mirror)`),
  or when it names the kind and the volume as `volume "creds"`.
- An ExternalSecret node shows its sync state: `reason.synced`, `reason.sync_late`,
  `reason.sync_failed`, or `reason.sync_unknown` without a `Ready` condition (its own
  chain then adds a probable warning). An ExternalSecret without a main store (empty
  `store_ref.name`, every entry names its own `sourceRef`) has no store node.
- Kubelet and Event messages are copied as sanitized raw messages; no other free text
  reaches the chain JSON.
