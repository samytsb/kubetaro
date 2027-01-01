# kd-core

The engine of Kubetaro: decoders, local store, relation graph, "Why?" chain rules and
tables. No UI dependency. The UI never depends on kd-core: it reaches it through `kd-shell`
and sees only `kd-api` types (`crates/api`: the data, commands, events, codes and catalog
keys).

The core was first built for one context, one partition and full rights, fed by
recorded deltas; that path still feeds the tests (`store::read_deltas`, behind the
`testkit` feature, and `Engine::replay`). The live
modules (`kubeconfig`, `auth`, `transport`, `watch`, `identity`) are always compiled, and
the live host of kd-shell wires them to the engine (see "Live path" below). Everything is
tested on fixtures (`tests/fixtures/`) and in-process servers; nothing reaches a real
cluster (the opt-in `kind_*` tests reach only the local kind cluster of
[`tests/kind/it.sh`](../../tests/kind/it.sh)).

## Module map

Each module lives in its own directory under `src/`. Most modules depend only on `model`
and `kd-api`, and `engine` wires them together. The exceptions are `overview` (`store`,
`table`, and `live`, `watch`, `resources` and `decode_meta` for its periodic LISTs),
`resources` (`kinds`, `table`, `live`, `watch`, `decode_meta`) and `discovery` (`kinds`,
`live`). The repository-level data flow is in [`ARCHITECTURE.md`](../../ARCHITECTURE.md).

| Module | Role |
|---|---|
| `model/` | compact types, `Interner`/`Sym`, `Uid`, `RawMessage`, shared metadata sanitizer (`wire`), Pod Status (`pod_status`), ESO sync state, `State`, `StateFixture` (tests and feature `testkit` only), `Delta` |
| `decode_pod/` | Pod and PodList decoder |
| `decode_eso/` | ExternalSecret, SecretStore, ClusterSecretStore decoders, CRD version, Go durations |
| `decode_meta/` | Secrets and ConfigMaps (sanitized metadata), Events, metadata media type check |
| `store/` | SQLite snapshot, change journal and its retention (7 days, 500 MB), `quick_check`, overview history, recorded delta reader and recorder (tests and feature `testkit` only) |
| `chain/` | relation graph, "Why?" rules, recompute throttle |
| `detail/` | the detail view of one object, built from the `State` (no request to the cluster) |
| `yaml/` | the YAML text of one object, sanitized while the JSON is read, never stored; `yaml_tab_with_base` also gives the object read, which the host keeps for an edit of the tab |
| `table/` | rows, filter, sort, freeze, published views, ESO KPIs and segments |
| `engine/` | wiring: deltas to state, buffered relists, freshness per (kind, namespace), reverse index, published views, chain recompute, store batches, bounded event channel with Resync on overflow; `EngineChannels` + `Engine::with_channels` let a host replace the engine of a context while the UI keeps its handles |
| `live/` | v0.1 contract: `ClusterTarget`, `AuthSpec`, `ContextSpec`, `CredentialSource`, `ApiTransport` and `BodyStream`, `WatchEvent` (to `Delta`), `ResourceSpec`, the `--print-env` dump format, `FakeApiServer` (feature `testkit`) |
| `kubeconfig/` | load and merge like kubectl, resolve a context to a `ContextSpec`; the files opened in the app (`KubeconfigSources::added`) last, each on its own (a failure kept in `Kubeconfig::added`, never fatal), never a source of `current-context` |
| `auth/` | credential sources (token, token file, client certificate, exec plugins), exec approvals, login-shell environment, re-login commands |
| `transport/` | hyper + rustls `ApiTransport` with the auth layer, TLS, proxies; `AuthorizedTransport` (the same auth layer over any `ApiTransport`, for in-process servers) |
| `watch/` | watcher adapted from kube-runtime, initial lists, the LIST scheduler, targeted metadata GETs |
| `identity/` | SelfSubjectReview, SelfSubjectRulesReview, partition key and context tags, RBAC fallback plan, namespace cap |
| `pod_logs/` | log request, line reader with a length cap, resume filter without duplicates |
| `discovery/` | API discovery (aggregated, then legacy) of the kinds a cluster serves, and the sidebar section of each kind |
| `kinds/` | the per-kind hooks of the generic browser, one file per sidebar group, plus Argo CD and cert-manager |
| `resources/` | the generic browser: `Table` lists, watches and details of any kind, the 406 fallback, the sanitizer of a full object |
| `helm/` | the Helm releases, read from the Secrets Helm keeps (no `helm` program): `run_releases` and `fetch_release` read the labels only (metadata LIST and WATCH, `labelSelector=owner=helm`, one row per release), `read_content` sends one full GET of the Secret of one revision when the user asks, unpacks it (32 MiB at most) and gives the chart, the values set and computed, the notes and the objects of the manifest; only the UI receives them (tests in `helm/tests.rs`) |
| `secret_values/` | "Show values" and the YAML tab of a Secret: one full GET of that one Secret (never a collection URL), every key of `data` decoded into a `SecretString` (zeroizing buffers), UTF-8 text or labelled base64; the YAML keeps `data` in base64; only the UI receives them (tests in `secret_values/tests.rs`) |
| `delete/` | the delete of one object after its confirmation: one `DELETE` on its own path, `propagationPolicy: Background` and the uid as precondition, 30 s, no retry; the answers mapped to `delete.*` codes (no answer, or a connection lost once the request may have left, is `delete.no_answer`); a group, version, plural or name that is not one plain path segment sends nothing; only `kind` and `message` of an answer are read (the answer to a Secret's delete is dropped unread) |
| `edit/` | the edit of one object from its YAML tab: the draft parsed (duplicate keys refused, an error gives its line and column only), the identity (`apiVersion`, `kind`, name, namespace, uid, resourceVersion) kept, the JSON merge patch between the tab and the draft (never from a string, list or key the tab showed cleaned, never removing a hidden annotation), with the uid and resourceVersion read; one `PATCH` dry run (`dryRun=All&fieldValidation=Strict`), then one `PATCH` after the confirmation (`fieldValidation=Strict`), `application/merge-patch+json`, 30 s, no retry; the answers mapped to `edit.*` codes with the server's causes (no message for a Secret); the 2xx body dropped unread; `Debug` of the base, the plan and the request prints no value |
| `workload/` | the scale and the restart of one workload (a Deployment, StatefulSet, ReplicaSet or DaemonSet of `apps`), the cordon or uncordon of a Node (cluster-scoped: no namespace in its path) and the suspend or resume of a CronJob, after their confirmation: one JSON merge `PATCH` on its own path, no query, `application/merge-patch+json`, with the uid read and `spec.replicas`, the `kubectl.kubernetes.io/restartedAt` annotation of its Pod template (`restart_time`: RFC 3339 in UTC from the host clock), `spec.unschedulable` or `spec.suspend`; no resourceVersion, 30 s, no retry; the answers mapped to `scale.*`, `restart.*`, `cordon.*` and `suspend.*` codes with the server's causes; the 2xx body dropped unread; a group, version, plural or name that is not one plain path segment sends nothing |
| `trigger/` | the trigger of a CronJob after its confirmation: `manual_job_name` (`<cronjob>-manual-<suffix>`, the suffix base 36 of the host clock in seconds, cut to 63 characters), one `GET` of the CronJob (3 MiB at most; its uid must be the one shown, else `trigger.conflict`), then one `POST` of the Job (`job_body`: `batch/v1` `Job`, the raw `spec.jobTemplate.spec`, its labels and annotations, `cronjob.kubernetes.io/instantiate: manual`, one ownerReference to the CronJob with `controller: true`, no namespace in the body), `application/json`, no query, 30 s each, no retry; the answers mapped to `trigger.*` codes with the server's causes and the step that failed (for the `kubectl auth can-i` command) |
| `exec_script/` | the exec script and its sh quoting; the drain script (`drain_args`, `drain_script`, `drain_copy_line`: `kubectl --context=<ctx> drain <node> --ignore-daemonsets --delete-emptydir-data`, a node read as an option refused) |
| `port_forward/` | `kubectl port-forward --address=127.0.0.1` as a managed child: the argument list (never a shell line; a value that could pass for a flag refused), the declared TCP ports of a Pod, Service, Deployment or StatefulSet, the run (its own process group, the resolved environment, Active only after the `Forwarding from 127.0.0.1:<port>` line, a lost connection, an exit or 30 s without that line is a failure with the last sanitized stderr lines), the process-wide registry killed at quit (`kill_all`), the local port checks |
| `assistant/` | the cluster assistant, read and propose only: `redact` (the one redaction over the sanitizer rules, `Sealed` contents that only `seal` and `seal_question` build, `hide_env_values`), `sse` (the SSE decoder and the stream assembler: text deltas, tool calls by index, reasoning dropped), `wire` (the chat and test bodies, the history trimmed to 160 KiB, the error bodies and statuses mapped to `assistant.*` codes), `tools` (the 8 tool schemas, the argument checks, the fixed result sentences), `prompt` (the system prompt), `client` (the OpenAI-compatible client over the shared transport, `Authorization: Bearer`, a 401 final, 90 s idle, 64 KiB of answer) and `Caps`; no tool writes, switches context or reads Secret data |
| `overview/` | the Nodes and Pods of the Overview (`fleet`: the seats of the Nodes and what fails on each, kept Pod by Pod), the summary and series of the Overview, the periodic LISTs of the live host, the 24 h history of each ExternalSecret |
| `upgrade/` | the page "Before an upgrade": the table of the API versions that go away, the bounded reads (never the `data` of a Secret, never the version that leaves when another one is served), the counter of the deprecated calls read as a stream, the drain and the version skew, the answer for one target (tests in `upgrade/tests.rs`) |
| `compare/` | the page "Compare": one side read once (its lists, the Secrets as a `Table` without their content), each object reduced to its facts (a value somebody typed is only a keyed mark, good for one comparison), the noise of the server and of the tools left out, the pairing, the differences by group (tests in `compare/tests.rs`) |
| `scans/` | the page "Scan results" and the tab "Scans" of a workload: the reports of Trivy Operator and of the policy engines as a `Table` first, then a bounded number of whole ones, brought to what runs from the Pods the app holds; never `ExposedSecretReport` (tests in `scans/tests.rs`) |
| `compliance/` | the page "Compliance": the rules of Kyverno (`kyverno.io` and `policies.kyverno.io`) and of Gatekeeper read into one shape, their exceptions, the settings of the engines, who breaks which rule from the reports of `scans/` or why nobody knows; the change of a mode and the exceptions (one `GET`, then one change with the uid and the `resourceVersion`), and the models of new rules (tests in `compliance/tests/`) |
| `clusters/` | the page "All my clusters": a cluster that is not open, read once (one bounded list of each kind the problems come from, the Secrets and the ConfigMaps in metadata form only), then its problems by the functions of `issues/` (tests in `clusters/tests.rs`: the same problems as a live state) |
| `issues/` | the issue list of the Issues screen: failing objects of the state and of the readings grouped by owner and reason (phase 1), merged on the certain cause of their chains computed from the state only (phase 2), "Resolved today" |

Build and test:

```sh
cargo build -p kd-core
cargo test  -p kd-core -p kd-api
cargo test  -p kd-core --test engine e2e_scenarios::   # the integration tests of one subject
cargo clippy -p kd-api -p kd-core --all-targets -- -D warnings
```

The integration tests are the modules of one program, `tests/engine/`; its `main.rs` says
which ones have a program of their own, and why. By prefix: `decode_*` (one decoder on
Kubernetes fixtures), `chain_*` and `table_*` (model-level state fixtures), `store_*`,
`engine_*` (recorded S1 session), `e2e_*` (raw Kubernetes objects through decoders, engine,
chain and store).

The engine is single-threaded and driven by its caller's clock (`Engine::tick(now)`);
the live host runs it on a thread of its own ([`ARCHITECTURE.md`](../../ARCHITECTURE.md),
"Live path (v0.1)").

## Live path (v0.1)

The live modules depend only on `live/` (the contract), `model`, `decode_meta` and
`kd-api`, never on each other. They were written each behind its own feature during
the v0.1 build; since the wiring they are always compiled and the per-module features
are gone. The only feature left is `testkit`, which exposes
`live::fake::FakeApiServer`, `model::StateFixture` and `store::replay` (the reader and
the recorder of recorded deltas): kd-core's integration tests get it through the self
dev-dependency (`kd-core = { path = ".", features = ["testkit"] }`), and kd-shell's
tests through their own dev-dependency.

```sh
cargo test -p kd-core --test engine watch_resume::   # one live module
cargo test -p kd-shell --lib live_runtime            # the live host end to end
```

The live host (`kd_shell::LiveHost`, private module `live_runtime`) is the only
caller of these modules; the repository-level picture of its threads is in
[`ARCHITECTURE.md`](../../ARCHITECTURE.md), "Live path (v0.1)".

**Why hyper and not `kube::Client`.** Requests are built with `kube::core::Request`,
so query parameters follow kube-rs. They are sent by our own hyper 1 +
hyper-util client with rustls, behind a tower auth layer, rather than by
`kube::Client`:

- `kube::Client` comes with kube-client's `config` feature, which brings a second
  kubeconfig parser (on the archived serde_yaml) and its own exec path. That exec path
  neither streams stderr nor can be cancelled, so the app needs its own
  credential provider anyway; keeping one auth path avoids two sources of truth.
- Client certificate rotation needs a rebuilt TLS connector; with our own
  connector this is one function, not a rebuilt `kube::Client` with its whole stack.
- The response body stays a byte stream we read line by line with a bound
  (`BodyStream::next_line`), and `Content-Type` is checked before any decoding.
- Proxies come from the resolved login-shell environment, not from the app
  process environment that hyper-util or kube would read by default.

kube-core needs k8s-openapi with one version feature (`latest`); no k8s-openapi type is
used. TLS uses rustls with the ring provider (no C toolchain) and rustls-native-certs
for the system roots.

## Security rules (non-negotiable)

- No Secret value, no `last-applied-configuration`, no provider configuration value, no
  template body and no env literal value is ever stored in any core type, store payload,
  log, `Debug` output or chain JSON, except the values the user asks to see, which go
  only from `secret_values` to the UI's events, never to a core state, the store, a log
  or the assistant.
- The core never asks for full Secrets on its own: only "Show values" and the YAML tab do
  (`secret_values`). The assistant reads Secrets through the metadata GET
  (`fetch_object`, `sanitize_object`) and `yaml::object_yaml` only.
- Such fields are skipped during deserialization without being allocated: wire structs do
  not declare them (serde skips unknown fields with `IgnoredAny`), and annotation values
  outside the allowlist are skipped by `model::wire::AllowlistedAnnotations`.
- One metadata sanitizer for every kind: `model::wire::WireMeta`. `managedFields` is
  reduced to key names.
- `SecretMeta` has no field able to carry a value.
- Raw messages from the cluster go through `RawMessage::sanitized` (control and bidi
  characters removed, token-like words and PEM blocks redacted, length capped).
- Decode errors keep a code and a JSON path, never the serde text.
- `Delta::object` is a transient input: decoded at once, never stored, and its `Debug`
  form shows only its length.
- The core emits codes and parameters only (`kd_api::codes::Code`); the UI renders text
  from a catalog.
- Tokens, client keys and certificates, exec plugin arguments and environment, proxy
  URLs and the login-shell environment are `secrecy::SecretString`; plugin stderr is
  shown in the UI only, sanitized, never logged.
- Never touch a real cluster or `~/.kube/config`: live tests use `FakeApiServer` or
  servers on `127.0.0.1`, fixture kubeconfigs and fake plugins written into temp
  folders; paths and environment values are always passed in, never read implicitly.

## Core checklist

The first six items of the core, each with the tests that cover it.

- [x] 1. Pod decoder and compact structure (deserialization and Status on fixtures).
  test: `decode_pod_status::status_matches_kubectl_get_pods`,
  `decode_pod_status::severity_of_every_fixture`,
  `decode_pod_decode::full_pod_keeps_exactly_the_plan_fields`,
  `decode_pod_decode::witness_values_never_reach_the_pod`, `decode_pod_robustness` (null
  members, truncations, proptest)
- [x] 2. ExternalSecret, SecretStore and ClusterSecretStore decoders (ESO v1 fixtures).
  test: `decode_eso_fixtures::synced_external_secret_v1_keeps_every_used_field`
  and the other 15 tests of `decode_eso_fixtures`,
  `decode_eso_leak::external_secret_fixtures_leak_no_witness`,
  `decode_eso_leak::store_fixtures_leak_no_provider_value`,
  `decode_eso_allocation::skipped_eso_values_are_never_allocated`
- [x] 3. Secret and ConfigMap decoders as sanitized metadata (no value and no
  `last-applied-configuration` passes the filter). test:
  `decode_meta_secrets::secret_metadata_keeps_no_value_and_no_last_applied_configuration`,
  `decode_meta_secrets::full_secret_is_refused_without_decoding`,
  `decode_meta_allocation::skipped_values_are_never_allocated`,
  `e2e_leak::every_decoder_drops_the_witness`
- [x] 4. Events decoder (an event is attached to its object). test:
  `decode_meta_events::decoded_event_is_attached_to_its_object`,
  `decode_meta_events::only_the_latest_twenty_events_per_object_are_kept`
- [x] 5. SQLite snapshot store, synthetic journal reader and delta replayer (snapshot
  read back on restart, reading the 24 h fixture). The synthetic journal and its 24 h
  fixture were retired in v0.1: the ESO syncs chart reads the overview history
  (`store::overview`). The replayer was retired too: the tests read recorded deltas
  with `store::read_deltas`. test:
  `store_snapshot::snapshot_is_read_back_after_reopening_the_file`,
  `engine_snapshot::first_display_reads_the_snapshot_as_cache`,
  `store_replay::recorded_fixture_reads_in_seq_order`,
  `store_snapshot::store_files_never_contain_witness_values` (sanitized payloads only;
  the release-blocking leak proof is `e2e_leak` on line 6)
- [x] 6. "Why?" chain, filter and channel API (expected chains on the YAML
  fixtures, filter fixtures). test: chain `chain_fixtures` (one test per YAML fixture,
  `chain_fixtures::every_fixture_pair_has_a_test`),
  `chain_properties::same_final_state_gives_the_same_json_whatever_the_delta_order`,
  `chain_schema::every_fixture_document_matches_the_published_schema`; end to end from
  raw objects `e2e_scenarios::s1_raw_objects_give_key_missing_sync_failed`,
  `e2e_scenarios::s2_raw_objects_give_key_unmapped`,
  `e2e_scenarios::s3_raw_objects_give_secret_missing`; filter
  `table_filter::pods_filter_fixtures`, `table_filter::external_secrets_filter_fixtures`;
  channel API `engine_replay::pod_chain_blames_the_missing_key_and_the_denied_store`,
  `engine_channel::a_full_channel_merges_view_notifications_into_a_resync`,
  `engine_channel::a_slow_consumer_shows_the_latest_view_whenever_it_has_read_everything`,
  `engine_snapshot::a_relist_replaces_the_cache_in_one_step_and_goes_live`; leaks
  `e2e_leak::witness_values_never_reach_any_core_output_or_the_store`,
  `engine_leak::witness_values_never_reach_the_state_the_chain_the_ui_or_the_store`

Not covered by this checklist: the recorded
session `tests/fixtures/replay/s1-cluster.jsonl` is generated by `tests/engine/engine_support.rs`,
not recorded on a cluster; the kubectl golden values of `pods/status` are derived by
hand, and only the opt-in `kind_golden` test compares them with a real `kubectl get pods`.
