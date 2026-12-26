//! The engine: decoders, store, relation graph, "Why?" chain rules and tables, and the
//! live modules (kubeconfig, auth, transport, watches) that kd-shell wires together.
//! No UI dependency.
//!
//! Module map:
//! - [`model`]: compact types, interner, state (and `StateFixture` for tests);
//! - [`decode_pod`]: Pod decoder;
//! - [`decode_eso`]: ExternalSecret, SecretStore, ClusterSecretStore;
//! - [`decode_meta`]: Secrets and ConfigMaps (sanitized metadata), Events;
//! - [`store`]: SQLite snapshot, journal, overview history (and the recorded-delta
//!   reader and recorder of the tests);
//! - [`chain`]: relation graph and "Why?" rules;
//! - [`detail`]: the detail view of one object, from the state;
//! - [`yaml`]: the read-only YAML text of one object;
//! - [`table`]: rows, filter, sort, freeze, published views, ESO KPIs;
//! - [`engine`]: wiring and channels;
//! - [`live`]: the contract of the v0.1 live path, and its modules: [`kubeconfig`],
//!   [`auth`], [`transport`], [`watch`], [`identity`], [`pod_logs`], [`secret_values`]
//!   (the full read of one Secret, on the user's request: "Show values" and the YAML
//!   tab), [`helm`] (the releases of Helm, from the labels of its Secrets, and the content
//!   of one revision on request), [`delete`] (one `DELETE` of one object, after
//!   confirmation), [`edit`] (the merge patch of an edited YAML tab and its two `PATCH`
//!   requests: the dry run, then the one confirmed), [`workload`] (the one merge
//!   `PATCH` of a scale, a restart, a cordon or a suspend, after confirmation),
//!   [`trigger`] (the read of a CronJob and the one `POST` of its Job, after
//!   confirmation), [`operate`] (the refresh, the sync, the resync and the renewal an
//!   operator carries out, after confirmation; [`confirmed`] sends them), [`rollout`]
//!   (the versions of a Deployment and its rollback, after confirmation),
//!   [`exec_script`] (the exec and drain scripts and their quoting) and
//!   [`port_forward`]
//!   (one `kubectl port-forward` as a managed child process), [`exec_stream`] and
//!   [`terminal`] (the shell of the panel: the WebSocket to the program in the container,
//!   and the screen it draws). The live host in kd-shell wires them to the [`engine`].
//! - [`incident`]: what the incident report reads: the warnings and the failing container
//!   the state holds, and the last log lines, with the redaction of [`assistant`].
//! - [`assistant`]: the cluster assistant's client of an OpenAI-compatible server, its SSE
//!   decoder, its read-only tools and the redaction of everything it sends.
//!
//! Most modules depend only on `model` and `kd-api`, and `engine` wires them together.
//! The exceptions are `overview` (store, table, and the live modules for its periodic
//! LISTs), `resources` (kinds, table, the live modules) and `discovery` (kinds, live).
//! The live modules depend only on `live`, `model`, `decode_meta` (metadata media type
//! check) and `kd-api`.

// kube-core needs k8s-openapi with one version feature (`latest`) to build; no
// k8s-openapi type is used (hand-written minimal types instead).
use k8s_openapi as _;

pub mod model;

pub mod decode_pod;

pub mod decode_eso;

pub mod decode_meta;

pub mod store;

pub mod changes;

pub mod chain;

pub mod detail;

pub mod yaml;

pub mod table;

pub mod engine;

pub mod live;

pub mod kubeconfig;

pub mod auth;

pub mod transport;

pub mod watch;

pub mod identity;

pub mod pod_logs;

pub mod workload_pods;

// The generic browser: discovery, the per-kind hooks of the six groups,
// and the `Table` lists, watches and details of any kind.
pub mod discovery;

pub mod kinds;

pub mod resources;

pub mod secret_values;

// The releases of Helm: their list from the labels of its Secrets, the content of one
// revision on the user's request.
pub mod helm;

pub mod delete;

pub mod edit;

pub mod workload;

pub mod trigger;

pub mod confirmed;

pub mod operate;

pub mod application;
pub mod application_set;
pub mod argo_rollout;

pub mod rollout;

// The way of a request to a Service or through an Ingress, and where it stops.
pub mod reach;

// Why an object that is being deleted is still there, and one finalizer taken away.
pub mod deletion;

// Why a workload does not get the Pods it should: the road of a scale-up.
pub mod scaling;

pub mod create;

pub mod exec_script;

pub mod assistant;

// One `kubectl port-forward` as a managed child process (argv, process group, states).
pub mod port_forward;

// The shell the app opens in a container: the stream to its program, and its screen.
pub mod exec_stream;

// The files of a container: their listing and their copies, over the same stream.
pub mod pod_files;

// The container added to a Pod for a shell beside an image that has none.
pub mod debug_container;

pub mod terminal;

// The cluster overview: the dashboard summary, the periodic readings of the live host
// and the local history of the counters.
pub mod overview;
// What Pods and Nodes use: the reading of metrics-server and its last hour.
pub mod usage;
// The same over the past, as the Prometheus of the cluster kept it.
pub mod usage_history;
// The issue list of the Issues screen: failing objects grouped by root cause, from the
// state and the readings, merged on the certain causes of their chains.
pub mod issues;

pub mod incident;
// The rights the RBAC of the cluster gives: who can do something, and what an account can.
pub mod access_rights;
// What the workloads ask for beside what they used over 7 days, and the values proposed.
pub mod sizing;
// What Trivy Operator and the policy engines wrote about what runs.
pub mod scans;
// What the NetworkPolicies let through between two Pods, and around one.
pub mod talk;
// What to settle before the cluster goes to another version of Kubernetes.
pub mod upgrade;
// Two namespaces side by side, of one cluster or of two: what is on one side only, and what
// differs.
pub mod compare;
// The rules of Kyverno and of Gatekeeper: who breaks them, and what the app changes in them.
pub mod compliance;
// A cluster that is not open, read once: its version, its Nodes and its problems.
pub mod clusters;
