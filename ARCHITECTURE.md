# Architecture

Kubetaro is a desktop Kubernetes client built around one question: "why is this Pod or
ExternalSecret failing?". This file is the short map of the code; the behaviour rules of
the UI are in [`docs/behaviour.md`](docs/behaviour.md).

## Crates

| Package | Path | Role |
|---|---|---|
| `kd-api` | `crates/api` | The contract between the core and the UI: keys, freshness, rows, the search rules of every list (`search`: terms, labels, `key=value`, the translated words a list shows), published views (`ViewCell`), the Nodes and Pods of the Overview (`fleet`: the seat, the state and the failures of each Node, the counts, and the `FleetCell` they are published in), the chain JSON (`ChainDocument`, schema version 1), commands and events (the assistant's: `AssistantAsk`, `AssistantStop`, `AssistantClear`, `AssistantTest`, and the `Assistant*` events of a turn, with the types of `kd_api::assistant`), codes (`Code`) and catalog keys. No Kubernetes dependency. |
| `kd-core` | `crates/core` | The engine: decoders, state, local store, "Why?" chain, tables, the fleet of the Overview. No UI dependency. Details in [`crates/core/README.md`](crates/core/README.md). |
| `kd-tokens` | `crates/tokens` | Design tokens, the single source of the UI's look. Two looks live side by side while the screens are ported one by one. [`DESIGN.md`](DESIGN.md) (the frame and the Overview) is the module `room`: the colours of the whole app in its two modes, light and dark, type roles, sizes, durations, and its two fonts Mona Sans and Spline Sans Mono, in the binary. Triage ([`docs/design/triage/DESIGN.md`](docs/design/triage/DESIGN.md), the panel of every other screen) is the rest, without colours: type scale, 4 px layout and breakpoints, the movements and reduce motion, the font plan (the system fonts SF Pro Text and SF Mono, with Inter Tight and JetBrains Mono bundled as the fallback off macOS), and the same tokens as CSS variables. No dependency. |
| `kd-catalog` | `crates/catalog` | Every word the UI shows, from one JSON locale file per language (`locales/{en,fr,es,de,pt}.json`, English the default and the fallback); the rules that are not words (plurals, number and date formats, French typography) stay in Rust (`Locale`). Renders kd-api codes, params, catalog keys, times and ages. Depends on `kd-api` only. |
| `kd-shell` | `crates/shell` | The hosts around the engine, with the same UI-facing handles: the live host (v0.1: kubeconfig, exec plugins with approval, identity, store partitions, watches, the protected actions) and the no-context host of the first launch (the context list only: no thread, no request), chosen by the launch rule. With the `testkit` feature (tests only), ready-made live hosts over an in-process fake cluster. Also the CLI flags, lock, panic hook, logs, settings, the move of the app folders from the old name `k8s-desktop` at startup (`migration`), the public `assistant` module (the assistant's settings and checks, `ApiKey`, the `ApiKeyStore` trait with `MemoryKeyStore`, the macOS Keychain store, which copies a key saved under the old name (`MovedKeyStore`), given to the host through `LiveConfig::key_store`), `app_key_store` (`AppKeyStore`, over the store of the system: asked once per run, and able to keep a key in memory until the app quits), the diagnostic report (names pseudonymized with the installation key), and the `kd` binary (`kd contexts`, `kd print-env`, `kd probe`). Exposes kd-api types only (checked by `tests/public_api.rs`). It is the only crate the UI uses to reach kd-core. |
| `kd-ui-dioxus` | `crates/ui-dioxus` | The desktop app in a Dioxus 0.7 desktop webview (binary `kd-dioxus`). Its own Cargo workspace. |
| `xtask` | `xtask` | Repository automation, not part of the app: `cargo xtask bundle [--install]` builds the local macOS app. |

The UI depends on `kd-api`, `kd-shell`, `kd-tokens` and `kd-catalog` only, never on
`kd-core`: the UI sees no Kubernetes type. The core never produces
user-facing text: it emits codes and parameters, and the UI renders text from the
catalog. Text that comes from the cluster goes through one sanitizer,
`kd_api::text::display_safe`, in the core and in the UI.

```
             kd-api  (contract: keys, rows, views, chain JSON, codes, display_safe)
            /   |   \
     kd-core    |    kd-catalog     kd-tokens (no dependency)
          \     |    /   |              |
           kd-shell      |              |
               \         |              |
                +--------+--------------+
                         |
                 crates/ui-dioxus  (own workspace, binary kd-dioxus)
```

kd-shell uses kd-catalog for the lines the exec and login scripts print in the terminal,
in the language of the UI that asked: `ProtectedAction::Exec` and
`ConnectionCommand::RunLoginInTerminal` carry it as a language code (`"en"`, `"fr"`,
...), since kd-api does not know kd-catalog. kd-shell also reads and
writes what is picked in the app (`preferences.toml`, next to `settings.toml`, which the
app never writes): the language, the context opened last, the kubeconfig files opened
in the app (`kubeconfig_files`, read after the other kubeconfig files at each launch,
never as a source of the `current-context`; kd-core
reads them as `KubeconfigSources::added`, each on its own) and the plugin folders added
from the banner of a plugin not found (`plugin_folders`: a live host appends them to its
copy of `extra_path` at start, and `ConnectionCommand::AddPluginFolder` adds one while
it runs; searched after the login-shell PATH and `extra_path`, so they never shadow a
program found earlier), and the namespaces picked for every list, per context
(`[namespaces]`, picked again when the context opens).

The language of the UI lives in its state (`UiState::language`): each render builds its
catalog with `Catalog::with_locale`, so a new language shows everywhere at once. It starts
from `--lang`, else the saved preference, else English.

### The UI workspace

`crates/ui-dioxus` is excluded from the root workspace: Dioxus
pulls a large, unrelated dependency tree, and its `Cargo.lock` must not constrain the
core. It builds from its own directory (`cargo build`, default `target/`) and depends on
the four shared crates by path; `cargo build` and `cargo test` at the root never build
it. The app slices the immutable view the core publishes; order, filter, freeze
and selection belong to the core. The behaviour rules of the UI are in
[`docs/behaviour.md`](docs/behaviour.md); the details of
the app (threading, rendering, charts, findings) are in
[`crates/ui-dioxus/README.md`](crates/ui-dioxus/README.md).

## kd-core module map

```
model/        compact types, Interner/Sym, RawMessage, WireMeta (the single metadata
              sanitizer), Pod Status, ESO sync state, State, StateFixture, Delta
decode_pod/   Pod JSON  -> model::Pod
decode_eso/   ExternalSecret, SecretStore, ClusterSecretStore JSON -> model::eso
decode_meta/  Secret and ConfigMap PartialObjectMetadata -> SecretMeta / ConfigMapMeta,
              Events -> EventCompact (deduplicated, capped)
store/        SQLite snapshot (WAL), change journal purged after 7 days or above
              500 MB (schema 3 indexes its ExternalSecret entries), quick_check,
              delta reader and recorder (tests only), overview history (one sample
              per minute for 25 h, per hour for 7 days + 6 h, size cap) and the last
              periodic readings
overview/     the fleet (`fleet`: which Node stands on which seat and how many of its Pods
              fail, kept Pod by Pod like the counters, with the same classes);
              the 24 h history of each ExternalSecret (from the change journal);
              the dashboard: Pods by status and restart deltas, ESO syncs, Warning
              occurrences sampled per minute (engine side), the periodic LISTs of the
              other kinds (live host, through the LIST scheduler), summary and series
changes/      what moved, for the page "What changed": the recorder (always on) groups the
              new Pod templates, the failures of a workload, the syncs of Argo CD, the
              conditions, writes and deletions into one record per thing, kept for 7 days in
              its own tables of the store (names, kinds, codes, numbers, times, images);
              when the cluster was watched; the lines of one query, with the gaps
access_rights/ who can do what, for the page "Access rights", worked out from the roles and the
              bindings alone: `rules` (what one rule gives, as the API server reads it), `who`
              (the accounts that hold a right), `account` (the rights of an account by role,
              the sensitive ones first), `read` (their lists, in pages, up to a limit)
talk/         what the NetworkPolicies let through between two ends, for the page "Who can talk
              to whom", without a request but those of `read`: `policy` and `cilium` (the policies
              of Kubernetes and of Cilium, read into one form), `ports` (sets of ports), `ends`
              (the Pods behind a workload or a Service, the plugin, the DNS), `evaluate` (one half
              against the other end, held between what is open for sure and what may be),
              `around` (every rule of one end, and the Pods it lets through now)
sizing/       what the workloads ask for beside what they used over 7 days, for the page
              "Right-sizing": `workloads` (the workloads and their Pods, from the state),
              `query` and `answer` (the three questions to the Prometheus and what it says),
              `rule` (the values proposed), `scalers` (the autoscalers that change them),
              `template` (the YAML to copy)
application/  what an Argo CD Application deploys and deployed, from the object the detail already
              reads, and the way back to a version of its history (a read, then one JSON patch of
              its `operation` field); the settings of a source never leave it
argo_rollout/ where a Rollout of Argo Rollouts stands, from the object and the Pods of the state;
              `runs` (its versions and its analyses, read beside it, without an argument nor a
              value), `orders` (promote, abort, retry, restart, as `kubectl argo rollouts` sends
              them)
application_set/ why an ApplicationSet creates nothing, and the Applications it made, from the
              object alone; the parameters of its generators never leave it
upgrade/      what stands between the cluster and another version of Kubernetes, for the page
              "Before an upgrade": `table` (the API versions each version stops serving), `read`
              (the lists, in pages, up to a limit, one refusal being one check less), `calls`
              (the counter of the deprecated APIs in `/metrics`, as a stream), `drain` (what a
              drain meets), `answer` (all of it for one target)
compare/      two namespaces side by side, of one cluster or of two, for the page "Compare":
              `read` (one side: its lists, in pages, the Secrets as a table without their content),
              `reduce` and `facts` (each object as a map of facts, a value somebody typed as a mark
              only, a default with a flag that says so: the two sides judge it), `rules` (the
              defaults and the labels left out, the fields that may be shown), `ingress` (its routes
              and its certificates, named with both sides), `pair` (which object is which)
scans/        what Trivy Operator and the policy engines wrote, for the page "Scan results" and the
              tab "Scans" of a workload: `read` (the reports as tables, then whole ones, bounded),
              `wire` (what is kept of a report), `runs` (what the Pods the app holds say of who
              runs what), `image` (the name of an image), `board` (the reports brought to what
              runs), `workload` (what is about one). `ExposedSecretReport` is in none of it
compliance/   the rules of Kyverno (both families) and of Gatekeeper, for the page "Compliance":
              `read` (their lists, bounded), `kyverno` and `gatekeeper` (what is kept of a rule, in
              one shape), `exception`, `engine` (the version and the settings of the tools), `board`
              (the rules brought to the reports of `scans/`: who breaks which, or why nobody knows),
              `orders` (a mode, an exception: read again, then one change), `starter` (the models of
              new rules), `refusal` (the rules a message of the API server names)
clusters/     a cluster that is not open, read once, for the page "All my clusters": `read` (the
              requests: one list of each kind the problems come from), `facts` (the same functions as
              the page "Issues", on what was read)
deletion/     why an object that is being deleted is still there: `read` (the object, then what its
              kind needs), `controllers` (who removes each finalizer, and whether it runs),
              `explain` (what keeps it, first to last), `remove` (one finalizer taken away)
issues/       the issue list of the Issues screen: phase 1 groups the failing Pods by
              owner and reason and reads the ESO objects and the periodic readings;
              phase 2 merges the issues whose chains (computed from the state only, at
              most 64 per recompute, up to 2 048 cached) end on the same certain
              cause; the tracker throttles it (5 s) and keeps "Resolved today" in
              memory (an issue gone for a minute)
chain/        relation graph and "Why?" rules: State + start -> ChainDocument
detail/       the detail view of one object from the State (header, summary, Events,
              containers with the default log container)
yaml/         the YAML text of one object (annotations outside the allowlist
              and managedFields skipped while the JSON is read, display_safe), never
              stored; the YAML tab keeps a Secret's data in base64 and a store's
              provider, the assistant's `object_yaml` keeps neither;
              `yaml_tab_with_base` also gives the object read, for an edit
table/        rows, filter, sort, freeze, immutable views, ESO KPIs and segments
engine/       wiring, clock, freshness, channels, store batches
live/         v0.1 contract: ClusterTarget, AuthSpec, ContextSpec, CredentialSource,
              ApiTransport, WatchEvent -> Delta, ResourceSpec, --print-env format,
              FakeApiServer (feature testkit, for tests only)
kubeconfig/   merge like kubectl, resolve a context
auth/         token, token file, client certificate, exec plugins, login-shell env
transport/    hyper + rustls ApiTransport, auth layer, proxies
watch/        watcher adapted from kube-runtime, lists, metadata GETs
identity/     SelfSubjectReview, rules review, partition key, RBAC fallback plan
pod_logs/     log request (tailLines, sinceTime, timestamps), line reader with a length
              cap, escape stripping, resume filter without duplicates
discovery/    API discovery (aggregated, then legacy) of the kinds a cluster serves, and
              the sidebar section of each kind
kinds/        the per-kind hooks of the generic browser, one file per sidebar group,
              plus Argo CD, cert-manager and the stores of External Secrets
resources/    the generic browser: `Table` lists, watches and details of any kind, the
              406 fallback, the sanitizer of a full object
helm/         the Helm releases, read from the Secrets Helm keeps: the list and the
              history from their labels (metadata LIST and WATCH, `owner=helm`), the
              content of one revision from one full GET when asked, unpacked with a
              limit, its texts in `RevealedValue`. Their changes: `program` (the `helm` of
              the user as a child: arguments, stdin, the signal that stops it), `chart` (the
              chart in its private folder, made again from the Secret when it can be),
              `versions` (`helm search repo`), `revision` and `review` (what changes from
              one to another, the values of the Secrets hidden)
secret_values/ "Show values" and the YAML tab of a Secret: one full GET, every data
               key decoded into SecretString (zeroizing buffers), UTF-8 text or
               labelled base64; the YAML keeps data in base64
delete/       the delete of one object after its confirmation: one DELETE on its own
              path with propagationPolicy Background and the uid as precondition,
              30 s, no retry; answers mapped to delete.* codes, only kind and
              message read (a Secret's answer is dropped unread)
edit/         the edit of one object from its YAML tab: the draft parsed
              (serde-saphyr), the identity kept, the JSON merge patch between the
              tab and the draft (never from a value the tab showed cleaned), with the
              uid and resourceVersion read; one PATCH dry run, then one PATCH after
              the confirmation, `fieldValidation=Strict`, 30 s, no retry; answers
              mapped to edit.* codes with the server's causes (none of a Secret's
              messages), the 2xx body dropped unread
workload/     the scale and the restart of one workload, the cordon of a Node and
              the suspend of a CronJob after their confirmation: one JSON merge
              PATCH with the uid read and `spec.replicas`, the
              `kubectl.kubernetes.io/restartedAt` annotation of its Pod template
              (RFC 3339, the host clock), `spec.unschedulable` or `spec.suspend`,
              no resourceVersion, 30 s, no retry; answers mapped to scale.*,
              restart.*, cordon.* and suspend.* codes with the server's causes, the
              2xx body dropped unread
trigger/      the trigger of a CronJob after its confirmation: the name of its Job
              (`<cronjob>-manual-<suffix>`, 63 characters at most, from the host
              clock), one GET of the CronJob (its uid must be the one shown), then
              one POST of the Job built from its raw `spec.jobTemplate` (labels,
              annotations, `cronjob.kubernetes.io/instantiate: manual`, an
              ownerReference to the CronJob), 30 s each, no retry; answers mapped to
              trigger.* codes, the bodies never logged
exec_script/  the exec script: sh quoting of any byte (NUL and newline refused),
              --context= and --namespace=, KUBECONFIG, resolved PATH, identity
              variables, pre-AppRun environment, the "no shell?" hint (its texts
              come from the caller, in the language of the UI); the drain script
              (`kubectl --context= drain <node> --ignore-daemonsets
              --delete-emptydir-data`, same environment)
exec_stream/  the shell of the app: one GET that becomes a WebSocket
              (`live/upgrade.rs`: HTTP/1.1, a connection of its own), the channels of
              `v5.channel.k8s.io` and v4, resize, ping, and how it ended (`ShellEnd`);
              tungstenite over buffers in memory, no byte in a log or an error;
              `lifeline.rs`: the attach that keeps a debug container alive
debug_container/ the debug container: the read of its Pod for the popup, one PATCH of
              `pods/ephemeralcontainers` (the uid shown, no retry), the wait until it runs or
              why it cannot (`DebugEnd`), and its main program, a script that ends without a
              sign of the app; the module text says why the shell is not that program
pod_files/    the files of a container, over `exec_stream/command.rs` (a program without a
              terminal): the fixed scripts, whose paths are arguments, the reader of the
              list, the reader of an archive, and what is saved on this computer (nothing
              outside its folder, `.part` until it is whole)
terminal/     the screen of a shell (`vt100`) and its 5 000 lines of history, drawn as
              runs of one style (`TerminalView`); what a program may ask of a terminal is
              filtered first (`scan`)
port_forward/ `kubectl port-forward --address=127.0.0.1` as a managed child: the
              argument list, the declared TCP ports of an object, the run in its own
              process group (Active after the "Forwarding from" line; an exit, a lost
              connection or 30 s without it is a failure), the registry `kill_all`
              empties at quit
assistant/    the cluster assistant, read and propose only: `redact` (the one
              redaction, `Sealed` contents only it builds), the SSE decoder and
              stream assembler, the chat body and its history (trimmed to 160 KiB),
              the 8 tool schemas and their argument checks, the system prompt, the
              OpenAI-compatible client over the shared transport (`Authorization:
              Bearer`, a 401 is final) and `Caps`; no tool writes, switches context
              or reads Secret data
```

Most modules depend only on `model` and `kd-api`, and `engine` wires them together. The
exceptions are `overview`, which uses `store` and `table` and, for its periodic LISTs,
`live`, `watch`, `resources` and `decode_meta`; `resources`, which uses `kinds`,
`table`, `live`, `watch` and `decode_meta`; and `discovery`, which uses `kinds` and
`live`. The live modules depend only on `live`, `model`, `decode_meta` and `kd-api`
(see `crates/core/README.md`, "Live path"); the live host of kd-shell wires them to
the engine.

## Data flow in the engine

The inputs drawn here are those of the kd-core tests (recorded deltas, raw fixture
objects); the live host feeds the same `Engine::apply_delta` from its watches
([Live path](#live-path-v01) below). The tests of kd-shell and of the app run the live
host itself, over an in-process fake cluster that serves the testkit dataset.

```
recorded deltas (JSON Lines)          raw Kubernetes objects (tests/fixtures/e2e)
  store::read_deltas                    e2e_support: one initial list per watch
            \                                   /
             v                                 v
        Engine::apply_delta(delta, now)   (single thread, caller's clock)
             |
             |  decode_* : raw JSON -> compact model type; every field that could hold a
             |  secret is skipped without allocation; failures -> Undecoded (code + path)
             v
        State  (objects by ObjectKey, freshness per (kind, namespace), undecoded counts)
             |                     |                         |
             v                     v                         v
        table::Table          chain::compute_chain     store::SnapshotBatch
        (filter, sort,        (on RequestChain,        (every 100 ms; snapshot +
         freeze)               at most every 250 ms,    change journal; reloaded
             |                 only if a dependency     as "cache" at startup)
             v                 changed)
        ViewCell (arc-swap)        |
        published every 50 ms      v
             |                Event::ChainUpdated, EsoSummaryUpdated, Notice, Resync
             |                on a bounded channel (overflow -> Resync, never stale data
             |                shown as live)
             v                     v
                     UI (kd-dioxus)
             reads views, receives events, sends Commands
             (SetFilter, SetSort, Select, Reorder, RequestChain, ...)
```

The Nodes and Pods of the Overview take the path of the views, not of the events. The
engine keeps them delta by delta and publishes a `FleetSnapshot` in a `FleetCell` (arc-swap),
once a second at most and only while the UI wants it (`set_wanted`: the Overview is on
screen). A render of the app loads it once, so that the headline and the charts show the
same snapshot. The picture of the header is drawn by a script of the app in the webview,
which receives nothing of it ([Security rules](#security-rules)).

Every message carries a `Generation {context_gen, view_gen}`; stale messages are dropped.
A message from another context is stale. A table command is stale too when it claims a
view the engine never published. An action (a port-forward, a protected action, a
detail, the logs) is about no table: only its context counts, since the UI stamps it with
the view it shows, and a list of the generic browser counts its views apart from the
engine (`kd_core::table::is_stale_message`).

## Live path (v0.1)

`kd_shell::LiveHost` gives the UI the same handles as the no-context host of the
first launch (two `ViewCell`s, the event receiver, the command sender, the host status,
the context list); what it adds is `HostStatus::connection` and `Event::Connection`
events, and the UI answers with `Command::Connection` (approve or reject an exec
plugin, cancel, retry).

```
 LiveHost::start (UI thread, no network)
   kubeconfig files -> contexts of the picker, the ContextSpec of the context
   install key + saved env fingerprint -> startup partition -> Engine on its snapshot
   (the first frame shows the cache)
        |
        +-- kd-io thread: tokio current-thread runtime, I/O only ------------------+
        |   1. plugin environment: login shell `$SHELL -i -l -c '<app> --print-env'`   |
        |      (3 s), partition key computed again (a change: "different identity")  |
        |   2. exec approval: an unapproved plugin waits for the UI (fingerprint)      |
        |   3. credentials: auth::credential_source; stderr, URL and device code are |
        |      shown live with "Cancel"; failures carry the re-login command and       |
        |      the stderr of the run that failed (in the failed state itself)          |
        |   4. transport (hyper + rustls, auth layer) and SelfSubjectReview: the store |
        |      moves to the sub-partition of the confirmed identity. Asked again after |
        |      each renewal of the credentials: another user starts a new attempt      |
        |   5. ESO discovery, then the watches (watch::watch, at most 6 LISTs at once, |
        |      the Pods first); a refused cluster-wide watch falls back to             |
        |      per-namespace watches within the namespace cap                          |
        |   each WatchEvent -> Delta {local seq, reception time}                       |
        +------------------------------|--------------------------------------------+
                                       v  (one FIFO channel: deltas, connection changes,
                                       |   engine rebuilds, notices)
        kd-engine thread: Engine::apply_delta, Engine::tick every 16 ms, host status,
        connection events to the UI, namespaces of interest back to kd-io (Secrets and
        ConfigMaps are watched only in the namespaces of the ExternalSecrets, of the
        selected Pod or chain start, and of the kubeconfig context),
        5 s wall-clock jump check (wake-up: every scope "possibly stale", watches
        restarted but the refused ones, cluster-wide or of a fallback namespace,
        which keep being tried)
```

| Kind | Watch |
|---|---|
| Pods, ExternalSecrets, SecretStores | cluster-wide; per namespace when refused (403), while the cluster-wide watch is tried again every 30 to 60 s |
| ClusterSecretStores | cluster-wide |
| Events | `involvedObject.kind=ExternalSecret`, then `type=Warning` once the first listed; also per namespace when either is refused, while the refused one is tried again every 30 to 60 s |
| Secrets, ConfigMaps (metadata only) | per namespace of interest, never cluster-wide |

The overview readings are not watches: one light LIST every 15 s through the same LIST
scheduler (`kd_core::overview::probe`): `Table` pages for Nodes, Deployments,
PersistentVolumeClaims, Services and Endpoints; a metadata list with `limit=1` and
`remainingItemCount` for Ingresses, ConfigMaps, ServiceAccounts and the RBAC kinds;
`Table` pages for Argo CD Applications and cert-manager Certificates when discovery
finds their CRD (Certificates with the full objects, of which only the metadata,
`status.notAfter`, `status.renewalTime` and `status.revision` are read). The Nodes
page asks for the full objects from time to time ([`docs/network.md`](docs/network.md)),
to read the zone, the creation time and `status.allocatable` of each: the cabinets and
the free room of the Overview are drawn from them. Besides
their counts they keep bounded lists of the objects concerned (pending claims,
`NotReady` nodes, Deployments with unavailable replicas, Applications and Certificates
that need attention), from which the engine builds the issue list.
Secrets are never listed cluster-wide: their count is the one of the per-namespace
metadata watches above (`kd_core::overview::secrets_overview`).

Store layout: `<cache>/partitions/<partition key>/<sub>.sqlite` (one file per confirmed
identity, `unconfirmed` while SelfSubjectReview is not served), the `latest` marker of
each partition, `<data>/contexts/<context tag>.env` (the environment fingerprint
saved for the next start) and `<data>/contexts/<context tag>.forwards.toml` (the
port-forwards used before). Context names never appear in file names.

Port-forwards: in kd-shell, `port_forward.rs` (private) holds the engine side, the
checks of a request and of its Start (identity, connection, kubectl, the limit of 20,
the ports), the dialog, the rows of `HostStatus::forwards`; `live_runtime/forward_io.rs`
holds the kd-io side: the one GET of the object for the dialog, then one tokio task per
forward running `kd_core::port_forward::run_forward` with the resolved environment, as
an exec finds kubectl. Stop cancels a task (its process group is killed); the host
stopping (a context switch) cancels them all; quit and the relaunch after a panic call
`kd_shell::live::stop_all_port_forwards`. One log line per start, stop and failure,
never the argument list, the environment or the stderr.
`port_forward/saved.rs` keeps those used before in the context
(`HostStatus::saved_forwards`): the order, the limits, the pins and their file. It starts
nothing: a line sends the same `RequestPortForward` as any other entry point.

Access rights: in kd-shell, `access.rs` (private) holds what was read of the roles and the
bindings, for 5 minutes, and the question of the page; `live_runtime/access_io.rs` is the reading,
which stops with the page or the context. The answer is worked out in kd-core and goes to the UI
whole, as one `kd_api::access::AccessReport` with what could not be read. In the app, `access.rs`
puts it in words and `ui/access.rs` draws it.

Who can talk to whom: in kd-shell, `talk.rs` (private) holds what was read of the policies for 5
minutes and the question of the page, and asks for what a new question misses;
`live_runtime/talk_io.rs` is the reading, one at a time, which stops with the page or the context.
The answer is worked out in kd-core, from what was read and from the Pods the engine watches, and
goes to the UI whole, as one `kd_api::talk::TalkReport` with what could not be read. In the app,
`talk.rs` holds the question and the keys, `talk/words.rs` puts the answer in words and
`ui/talk.rs` draws it.

Right-sizing: in kd-shell, `sizing.rs` (private) holds what was read for an hour, cuts the
namespaces into groups and says which one is asked next; `live_runtime/sizing_io.rs` is the
reading, one group at a time, which stops with the page or the context. kd-core works the values
out, and the UI gets one `kd_api::sizing::SizingReport`. In the app, `sizing.rs` puts it in words,
`ui/sizing.rs` draws it, and `sizing/draft.rs` writes the values into the YAML of the editor.

An object that does not go away: in kd-core, `deletion/` reads what keeps an object that is being
deleted (`read`), explains it with the Pods the engine holds (`explain`, pure) and takes one
finalizer away after its popup (`remove`); `issues/deletion.rs` makes one issue of it from what is
read already. In kd-shell, `deletion.rs` (private) says when to read the object open in the detail,
`live_runtime/deletion_io.rs` is the reading, and the UI gets `kd_api::deletion::DeletionState`. In
the app, `why_chain/deletion.rs` makes a chain of it for the shared "Why?", and `ui/why_deletion.rs`
draws the section of each finalizer.

Argo CD Applications: `kd_api::application::ApplicationDepth` travels in the summary of the
detail, so its two tabs ask for nothing. Going back to a version is one more protected action
(`ProtectedAction::RollBackApplication`): in kd-shell, `live_runtime/application_io.rs` reads the
Application for the popup and again at the button. In the app, `argo_tabs.rs` holds the rows, the
filter and the keys, and `ui/argo_tabs.rs` draws them.

Argo Rollouts and ApplicationSets: `RolloutDepth` and `ApplicationSetDepth` travel in the summary of
the detail too. The analyses and the numbers of the versions of a Rollout are read beside it: in
kd-shell, `argo_runs.rs` (private) says when, `live_runtime/argo_runs_io.rs` reads, and the UI gets
`Event::RolloutRunsUpdated`. The orders are one protected action (`ProtectedAction::OrderRollout`).
In the app, `argo_rollout.rs` and `application_set.rs` put it in words, `ui/argo_rollout.rs` and
`ui/application_set.rs` draw it, and `argo_tabs.rs` has the keys of their tabs.

Before an upgrade: in kd-shell, `upgrade.rs` (private) holds what was read of the cluster for 5
minutes and the target of the page; `live_runtime/upgrade_io.rs` is the reading, which stops with
the page or the context: the lists and, beside them, the counter of the calls, which can be long and
which the page does not wait for; the manifests of the Helm releases when the user asks for them.
Another target is worked out from what was read. The answer goes to the UI whole, as one
`kd_api::upgrade::UpgradeReport`. In the app, `upgrade.rs` puts it in words and in Markdown, and
`ui/upgrade.rs` draws it.

Compare: in kd-shell, `compare.rs` (private) holds the two sides of the page, the last answer for 5
minutes and where the other cluster stands; `live_runtime/compare_io.rs` is the reading. Another
cluster gets a connection of its own (`live_runtime/second_cluster.rs`): the same kubeconfig files,
environment and approvals as a session, no store, no fingerprint and no last context. It is dropped,
and so closed, before the page is told. The answer goes to the UI whole, as one
`kd_api::compare::CompareReport`. In the app, `compare.rs` puts it in words and in Markdown, and
`ui/compare.rs` draws it.

Scan results: in kd-shell, `scans.rs` (private) holds the lists of the reports for 5 minutes and the
whole reports read so far; it waits for the Pods, then says which whole reports to read, the worst
first. `live_runtime/scans_io.rs` is the reading, which stops with the page, the tab or the context.
The answers go to the UI whole, as one `kd_api::scans::ScansReport` for the page and one
`kd_api::scans::WorkloadScans` for the tab. In the app, `scans.rs`, `scans/tab.rs` and
`scans/copy.rs` put them in words and in Markdown, `ui/scans.rs` and `ui/scans_tab.rs` draw them.
`ExposedSecretReport` never gets into the `KindList`: `kinds::tells_secrets_found` leaves it out of
the discovery, so no list, detail, editor, comparison or tool of the assistant can name it.

Compliance: in kd-shell, `compliance.rs` (private) reads the rules and the reports beside each other,
and keeps them for 5 minutes; `live_runtime/compliance_io.rs` is the reading, which stops with the page
or the context. The answer goes to the UI whole, as one `kd_api::compliance::ComplianceReport`. A change
of mode or an exception is a protected action like the others: the host reads the rule for the popup
(`kd_api::compliance::PolicyFacts`), and once more when it is confirmed. In the app, `compliance.rs`,
`compliance/rule.rs`, `compliance/order.rs` and `compliance/copy.rs` put it in words and in Markdown,
`ui/compliance.rs` and `ui/compliance_orders.rs` draw it.

All my clusters: in kd-shell, `clusters.rs` (public, the handle of the UI) holds what was read of each
context and what is being done for it. It lives beside the live host, since a pick of another context
starts another host, and it has a thread of its own, which starts with the first click and ends with
the app: `live_runtime/clusters_io.rs`. Each cluster gets the connection of Compare
(`live_runtime/second_cluster.rs`); one holds the turn to sign in, two are read at a time, and each
connection is dropped before the page is told. In the app, `clusters.rs` puts the readings in rows
and in words, and `ui/clusters.rs` draws them.

Changes of the Helm releases: in kd-shell, `release_changes.rs` (public, the handle of the UI)
and `helm_changes.rs` (private) hold the one change being prepared and the ones that run, one
at a time for each release; `live_runtime/helm_io.rs` holds the kd-io side. The values never go
through a `Command` or an `Event`: the UI gives them to the handle, and the protected action
carries the number of the change alone, checked against the one prepared. A change that starts
has a thread of its own, since it goes on when the host stops. A quit asks
`release_changes::any_runs`, then `stop_to_quit`. In the app, `release_changes.rs` is the state
of the page and `ui/release_changes.rs` its drawing. One log line per start and end: the
context, the release and the numbers of the revisions.

The incident report: kd-core `incident/` finds the warnings and the container that fails in what
the engine holds, and reads its last log lines, without what looks like a secret; in kd-shell,
`incident_host.rs` answers the one dialog and `live_runtime/incident_io.rs` holds the kd-io side.
`incident.rs` of kd-catalog writes the Markdown: a text of the cluster gets into it through one
type only, which hides, then escapes. In the app, `incident.rs` is what the dialog holds,
`incident/parts.rs` the list of its parts, where another one is added, and `ui/incident.rs` its
drawing.

Assistant: in kd-shell, `assistant.rs` (public, it never names kd-core) holds the
settings (`AssistantPrefs`, the URL and model checks), the key (`ApiKey`, a
`SecretString`) and its store (`ApiKeyStore`: the one of the system from `main.rs` only,
`MemoryKeyStore` in the tests, given through `LiveConfig::key_store`; the Keychain
item is `kubetaro`, and `MovedKeyStore` copies a key found only in the old item);
`app_key_store.rs` puts `AppKeyStore` over the store of the system: it asks it once per
run, and keeps a key in memory until the app quits when the system cannot save it and the
user says so (never a file; `key_saved` then stays false). The stores of Linux (the Secret
Service, over the `gio` of GTK) and Windows (the Credential Manager, `keyring-core` and
`windows-native-keyring-store`) are in the app, `crates/ui-dioxus/src/key_store/`, whose
workspace has their libraries;
`assistant_host.rs` (private) holds the engine side: the gates of a question (set up,
URL, key saved, one at a time, not stale), the reads answered from what the engine holds
(rows, issues, the "Why?" chain, held events, proposals), and the outbox of events;
`live_runtime/assistant_io.rs` holds the kd-io side: one service task, one task per
question running the loop (`kd_core::assistant`, at most 9 requests, 6 calls a round,
the caps of `Caps`: 16 KiB of arguments a call, 64 KiB of answer a round, 1 MiB a
request; a 5-minute deadline), the key read on a blocking thread, and the
cluster reads (`fetch_object`, `fetch_events`, `open_logs` without follow: GETs only,
30 s each, over the session transport). The one outbound host it adds is the assistant
server the user set up (`<base URL>/chat/completions`, through the same proxy rules); a
proposal is only an event to the UI, whose card sends the usual
`RequestProtectedAction` or `RequestPortForward`. One log line per question and per
test (the turn, the end, the status, the duration, the counts), never the question, the
answer, the tool results or the key.

The end-to-end tests (`crates/shell/src/live_runtime/tests.rs`) run the live host over
`FakeApiServer` with the real auth layer (`transport::AuthorizedTransport`), a fake
exec plugin written into a temp folder and the fixture kubeconfig of
`crates/shell/tests/fixtures/live/`: S1 gives the rows and chains the test writes out
(with their French text) while every Secret request stays per namespace and every
Secret LIST asks for metadata only, the multi-track and S4 chains read as planned, a
410 relists, a half-open watch makes its scope "possibly stale", and the store follows
the confirmed identity.

## Security rules

No Secret value, no `last-applied-configuration`, no provider configuration value, no
template body and no env literal value is ever stored in a core type, a store payload, a
log, a `Debug` output or the chain JSON, except the values the user asks to see, which go
only from `kd_core::secret_values` and `kd_core::helm` to the UI's events, never to a core
state, the store, a log or the assistant. Wire structs declare only kept fields; the core never asks for full
Secrets on its own: only "Show values", the YAML tab, the content of a Helm release and its changes do
(a full object on a metadata watch stops that watch). The release-blocking proof is `crates/core/tests/engine/e2e_leak.rs` (raw objects with witness
values through decoders, engine and a SQLite file, then a byte scan, plain and base64).

The script that draws the picture of the header (`crates/ui-dioxus/assets/fx/header.js`) is
the one script the app has of its own, and it is handed nothing of the cluster: it reads
whether its layer is in sight and whether it is day or night (O10 of
[`docs/behaviour.md`](docs/behaviour.md)). It comes from the binary, talks to nothing,
stores nothing and answers nothing.

The only writes are the protected ones, sent by the host only after the button of their
confirmation dialog (`crates/shell/src/protected.rs` checks the request, the context,
the identity and the object as shown): the `DELETE` of one object with its uid
precondition, the JSON merge `PATCH` of one edited object with its uid and
resourceVersion, the JSON merge `PATCH` of one scaled or restarted workload with
its uid (`spec.replicas`, or the restart annotation of its Pod template), of one
cordoned or uncordoned Node (`spec.unschedulable`) and of one suspended or resumed
CronJob (`spec.suspend`), each with its uid, and the `POST` of the Job of one
triggered CronJob (after one `GET` of that CronJob, whose uid must be the one shown), and the
`PATCH` of `pods/ephemeralcontainers` that adds one debug container to the Pod shown.
An edit sends one dry run (`dryRun=All`) before its dialog opens. The target of a
scale, a restart, a cordon, a suspend or a trigger (its kind, uid, replica count, the
name of the Job of a trigger, and the notes of its popup: an HPA that targets it, the
Argo CD annotation or label on it) comes from what the host already holds, its detail
and its rows (`live_runtime/write_target.rs`): no request before the dialog. A drain
sends nothing: after its dialog, the host opens `kubectl drain` in the user's terminal
through the exec pipeline (`exec_run::run_drain`, which logs one line: the context, the
Node and the outcome, never the script).
The object an edit is compared with stays in the kd-shell detail host
(`DetailHost::edit_base`), on the engine thread: never in the UI state, an event, the
store or a log. The draft, the patch and the answers' bodies never reach a log (one
line per request: the object, the status and the code) or a `Debug` output, and the
assistant can neither prepare nor send an edit (checked by
`live_runtime/assistant_tests.rs`), nor a scale, a restart, a cordon, a suspend, a
trigger or a drain. In the app, the editor of the YAML tab
(`crates/ui-dioxus/src/edit.rs`) holds the draft in the UI state as an `EditDraft`
(its `Debug` shows the length only) and sends it to the host only in `ReviewEdit`, on
"Check…"; leaving a changed draft asks first, and the draft goes with its object, its
tab or its context.

The only outbound hosts are the API servers of the kubeconfig, the exec plugins (their
own traffic) and, once the user sets it up, the assistant server. Everything the
assistant sends goes through `kd_core::assistant::redact` first (a request body takes
only `Sealed` contents), and the Secrets it reads are metadata only: it never reaches the
values the app shows, nor the YAML tab's read. Its API key lives in
the macOS Keychain, the keyring of a Linux desktop or the Credential Manager of Windows, or
in memory until the app quits when the system cannot save it, behind the `ApiKeyStore`
trait (only `main.rs` asks for the store of the system; tests use `MemoryKeyStore`, but for
those of the Windows store, which make a credential of their own and delete it), and never
reaches a file of the app, a log, a command, an event or a `Debug` output.
