//! One reading gives the problems of the live session, says what it does not know, and asks for
//! no more than it needs.

use std::collections::BTreeMap;
use std::time::Duration;

use kd_api::chain::Certainty;
use kd_api::clusters::{ClusterGap, ClusterNodes, ClusterPart, GapWhy};
use kd_api::issues::{ISSUES_INTERVAL_MS, Issue, IssueId, IssueReason, IssueSeverity};
use kd_api::overview::DeletingObject;
use kd_api::{Code, Kind, UnixMillis};
use serde::Deserialize;
use serde_json::{Value, json};

use super::*;
use crate::decode_meta::METADATA_MEDIA_TYPE;
use crate::engine::{DEFAULT_EVENT_CAPACITY, Engine, EngineConfig};
use crate::issues::resource_key;
use crate::live::TransportError;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use crate::model::time::parse_rfc3339_millis;
use crate::model::{Delta, DeltaOp};
use crate::overview::probe::{Probe, ProbeOutcome, read_once};
use crate::watch::ListScheduler;

/// The lists of a cluster: what the live session watches, and what a reading asks for.
type Lists = BTreeMap<(Kind, Option<String>), Vec<Value>>;

/// A cluster written once, served to a reading and replayed to an engine.
#[derive(Default)]
struct Cluster {
    now: UnixMillis,
    lists: Lists,
    /// The rows of the tables: the path, the columns, the rows.
    tables: Vec<(&'static str, Vec<&'static str>, Vec<Value>)>,
    deleting: Vec<(String, String)>,
}

/// The raw clusters of the end-to-end tests (`tests/fixtures/e2e`).
#[derive(Deserialize)]
struct Raw {
    now: String,
    watches: Vec<RawWatch>,
}

#[derive(Deserialize)]
struct RawWatch {
    kind: Kind,
    #[serde(default)]
    namespace: Option<String>,
    #[serde(default)]
    items: Vec<Value>,
}

/// When the live session has computed its list.
const LATER: UnixMillis = 2 * ISSUES_INTERVAL_MS;

const NODES: &str = "/api/v1/nodes";
const DEPLOYMENTS: &str = "/apis/apps/v1/deployments";
const CLAIMS: &str = "/api/v1/persistentvolumeclaims";
const NAMESPACES: &str = "/api/v1/namespaces";
const PODS: &str = "/api/v1/pods";
const SECRETS: &str = "/api/v1/namespaces/payments/secrets";
const ESO: &str = "/apis/external-secrets.io/v1";

fn collection(kind: Kind, namespace: Option<&str>) -> String {
    let (root, plural) = match kind {
        Kind::Pod => ("/api/v1", "pods"),
        Kind::Secret => ("/api/v1", "secrets"),
        Kind::ConfigMap => ("/api/v1", "configmaps"),
        Kind::Event => ("/api/v1", "events"),
        Kind::ExternalSecret => ("/apis/external-secrets.io/v1", "externalsecrets"),
        Kind::SecretStore => ("/apis/external-secrets.io/v1", "secretstores"),
        Kind::ClusterSecretStore => ("/apis/external-secrets.io/v1", "clustersecretstores"),
        Kind::Owner | Kind::Resource(_) => panic!("not a watched kind"),
    };
    namespace.map_or_else(
        || format!("{root}/{plural}"),
        |namespace| format!("{root}/namespaces/{namespace}/{plural}"),
    )
}

/// A list as the API server writes it: the objects of the built-in kinds carry neither their
/// `kind` nor their `apiVersion`, but in metadata form.
fn list_body(kind: &str, items: &[Value]) -> String {
    let mut items = items.to_vec();
    for item in &mut items {
        if let (true, Some(object)) = (item["apiVersion"] == "v1", item.as_object_mut()) {
            object.remove("kind");
            object.remove("apiVersion");
        }
    }
    json!({"kind": kind, "apiVersion": "v1", "metadata": {}, "items": items}).to_string()
}

/// The kinds of External Secrets that a cluster serves, as its discovery gives them.
fn eso_kinds(plurals: &[&str]) -> FakeResponse {
    let kinds: Vec<Value> = plurals
        .iter()
        .map(|plural| {
            json!({"name": plural, "singularName": "", "kind": plural, "verbs": ["list", "watch"],
                "namespaced": *plural != "clustersecretstores"})
        })
        .collect();
    let list = json!({"kind": "APIResourceList", "apiVersion": "v1",
        "groupVersion": "external-secrets.io/v1", "resources": kinds});
    FakeResponse::json(200, &list.to_string())
}

fn heads_response(items: &[Value]) -> FakeResponse {
    FakeResponse::json(200, &list_body("PartialObjectMetadataList", items))
        .content_type(METADATA_MEDIA_TYPE)
}

fn table_body(columns: &[&str], rows: &[Value]) -> String {
    let columns: Vec<Value> = columns
        .iter()
        .map(|name| json!({"name": name, "type": "string", "format": "", "description": "", "priority": 0}))
        .collect();
    json!({
        "kind": "Table", "apiVersion": "meta.k8s.io/v1", "metadata": {},
        "columnDefinitions": columns, "rows": rows,
    })
    .to_string()
}

impl Cluster {
    /// All is well, and nothing runs but one Pod.
    fn quiet() -> Cluster {
        let mut cluster = Cluster {
            now: parse_rfc3339_millis("2025-11-14T08:00:00Z").expect("a time"),
            ..Cluster::default()
        };
        for kind in [
            Kind::Pod,
            Kind::ExternalSecret,
            Kind::SecretStore,
            Kind::ClusterSecretStore,
            Kind::Event,
        ] {
            cluster.lists.insert((kind, None), Vec::new());
        }
        cluster.add(Kind::Pod, pod("web-1", "shop", json!({"running": {}})));
        cluster.tables = vec![
            (
                NODES,
                vec!["Name", "Status"],
                vec![
                    json!({"cells": ["node-a", "Ready"]}),
                    json!({"cells": ["node-b", "Ready,SchedulingDisabled"]}),
                ],
            ),
            (
                DEPLOYMENTS,
                vec!["Name", "Ready", "Up-to-date", "Available"],
                vec![row("web", "shop", &["1/1", "1", "1"])],
            ),
            (
                CLAIMS,
                vec!["Name", "Status"],
                vec![row("data", "shop", &["Bound"])],
            ),
        ];
        cluster
    }

    /// One of the raw clusters of the end-to-end tests.
    fn fixture(name: &str) -> Cluster {
        let path = format!("{}/tests/fixtures/e2e/{name}", env!("CARGO_MANIFEST_DIR"));
        let raw: Raw = serde_saphyr::from_str(&std::fs::read_to_string(path).expect("a fixture"))
            .expect("valid");
        let mut cluster = Cluster::quiet();
        cluster.now = parse_rfc3339_millis(&raw.now).expect("a time");
        for watch in raw.watches {
            let key = (watch.kind, watch.namespace);
            cluster.lists.entry(key).or_default().extend(watch.items);
        }
        cluster
    }

    fn add(&mut self, kind: Kind, object: Value) {
        self.lists.entry((kind, None)).or_default().push(object);
    }

    /// Replaces the rows of a table.
    fn rows(&mut self, path: &str, rows: Vec<Value>) {
        let table = self.tables.iter_mut().find(|table| table.0 == path);
        table.expect("a table").2 = rows;
    }

    fn serve(&self) -> FakeApiServer {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::get("/version"),
            FakeResponse::json(200, r#"{"gitVersion":"v1.31.4-eks-7f9249a"}"#),
        );
        server.always(
            RouteMatch::get(ESO),
            eso_kinds(&["externalsecrets", "secretstores", "clustersecretstores"]),
        );
        for ((kind, namespace), items) in &self.lists {
            let path = collection(*kind, namespace.as_deref());
            let response = match kind {
                Kind::Secret | Kind::ConfigMap => heads_response(items),
                kind => {
                    FakeResponse::json(200, &list_body(&format!("{}List", kind.as_str()), items))
                }
            };
            server.always(RouteMatch::get(&path), response);
        }
        for (path, columns, rows) in &self.tables {
            server.always(
                RouteMatch::get(path),
                FakeResponse::json(200, &table_body(columns, rows)),
            );
        }
        let namespaces: Vec<Value> = std::iter::once(json!({"metadata": {"name": "shop"}}))
            .chain(
                self.deleting
                    .iter()
                    .map(|(name, at)| json!({"metadata": {"name": name, "deletionTimestamp": at}})),
            )
            .collect();
        server.always(RouteMatch::get(NAMESPACES), heads_response(&namespaces));
        server
    }

    /// The problems the live session shows: the same lists through its engine, its own periodic
    /// readings, the Namespaces of their table.
    async fn live(&self, server: &FakeApiServer) -> Engine {
        let config = EngineConfig {
            store_path: None,
            event_capacity: DEFAULT_EVENT_CAPACITY,
        };
        let (mut engine, _handles) = Engine::new(config, self.now).expect("an engine");
        let mut deltas = Vec::new();
        for ((kind, namespace), items) in &self.lists {
            let mut push = |op: DeltaOp, object: Option<&Value>| {
                deltas.push(Delta {
                    seq: deltas.len() as u64 + 1,
                    at_ms: self.now,
                    kind: *kind,
                    namespace: namespace.clone(),
                    op,
                    object: object.map(|item| serde_json::value::to_raw_value(item).expect("JSON")),
                    error: None,
                });
            };
            push(DeltaOp::InitStarted, None);
            items
                .iter()
                .for_each(|item| push(DeltaOp::InitApplied, Some(item)));
            push(DeltaOp::InitDone, None);
        }
        engine.replay(&deltas);
        let lists = ListScheduler::new(1);
        for probe in [
            Probe::Nodes,
            Probe::Deployments,
            Probe::PersistentVolumeClaims,
        ] {
            engine.apply_overview_reading(&ProbeOutcome {
                probe,
                at: self.now,
                result: read_once(server, &lists, probe).await,
            });
        }
        let deleting = self.deleting.iter().map(|(name, at)| DeletingObject {
            key: resource_key("", "namespaces", None, name),
            at: parse_rfc3339_millis(at).expect("a time"),
        });
        engine.note_deleting_namespaces(deleting.collect());
        engine.tick(self.now + LATER);
        engine
    }
}

fn pod(name: &str, namespace: &str, state: Value) -> Value {
    json!({
        "apiVersion": "v1", "kind": "Pod",
        "metadata": {
            "name": name, "namespace": namespace, "creationTimestamp": "2025-11-14T06:00:00Z",
            "labels": {"pod-template-hash": "7c9f"},
            "ownerReferences": [{
                "apiVersion": "apps/v1", "kind": "ReplicaSet", "controller": true,
                "uid": "00000000-0000-4000-8000-0000000000aa",
                "name": format!("{}-7c9f", name.split('-').next().unwrap_or(name)),
            }],
        },
        "spec": {"containers": [{"name": "app", "image": "registry.example/app:1"}]},
        "status": {
            "phase": "Running",
            "containerStatuses": [{
                "name": "app", "image": "registry.example/app:1", "restartCount": 3,
                "ready": state.get("running").is_some(), "state": state,
            }],
        },
    })
}

fn waiting(reason: &str) -> Value {
    json!({"waiting": {"reason": reason, "message": "said by the kubelet"}})
}

fn row(name: &str, namespace: &str, cells: &[&str]) -> Value {
    let cells: Vec<&str> = std::iter::once(name).chain(cells.iter().copied()).collect();
    json!({"cells": cells, "object": {
        "kind": "PartialObjectMetadata", "apiVersion": "meta.k8s.io/v1",
        "metadata": {"name": name, "namespace": namespace},
    }})
}

/// The one of the end-to-end tests where a store is refused, with every other sort of problem.
fn troubled() -> Cluster {
    let mut cluster = Cluster::fixture("s1-key-missing-sync-failed.yaml");
    for name in ["web-1", "web-2"] {
        let list = cluster.lists.get_mut(&(Kind::Pod, None)).expect("Pods");
        list.retain(|own| own["metadata"]["name"] != name);
        list.push(pod(name, "shop", waiting("CrashLoopBackOff")));
    }
    cluster.add(
        Kind::Pod,
        pod("orders-1", "orders", waiting("ImagePullBackOff")),
    );
    cluster.add(
        Kind::Event,
        json!({
            "apiVersion": "v1", "kind": "Event", "type": "Warning", "reason": "BackOff",
            "metadata": {"name": "web-1.1", "namespace": "shop"},
            "involvedObject": {"kind": "Pod", "namespace": "shop", "name": "web-1"},
            "message": "Back-off restarting failed container", "count": 7,
            "firstTimestamp": "2025-11-14T06:30:00Z", "lastTimestamp": "2025-11-14T07:59:00Z",
        }),
    );
    cluster.rows(
        NODES,
        vec![
            json!({"cells": ["node-a", "Ready"]}),
            json!({"cells": ["node-c", "NotReady"]}),
        ],
    );
    cluster.rows(
        DEPLOYMENTS,
        vec![
            // Told by its Pods already.
            row("web", "shop", &["0/2", "2", "0"]),
            row("ledger", "ledger", &["1/3", "3", "1"]),
        ],
    );
    cluster.rows(CLAIMS, vec![row("scratch", "batch", &["Pending"])]);
    cluster.deleting = vec![
        ("legacy".to_string(), "2025-11-14T07:00:00Z".to_string()),
        ("leaving".to_string(), "2025-11-14T07:59:30Z".to_string()),
    ];
    cluster
}

/// What says that two problems are the same one. The live session dates what the cluster does
/// not with the time it first saw it: a reading says nothing.
type Told = (
    IssueId,
    IssueSeverity,
    IssueReason,
    Vec<IssueId>,
    u32,
    u32,
    Option<UnixMillis>,
);

fn told(issue: &Issue) -> Told {
    let since = issue.since.filter(|_| !issue.since_observed);
    (
        issue.id.clone(),
        issue.severity,
        issue.reason,
        issue.members.clone(),
        issue.affected.count,
        issue.warnings,
        since,
    )
}

fn reach() -> Reach {
    Reach {
        namespace: Some("shop".to_string()),
        others: Vec::new(),
        cap: 50,
    }
}

async fn facts(server: &FakeApiServer) -> ClusterFacts {
    let version = version(server).await.expect("it answers");
    read(server, version, Ok(Some("v1")), &reach()).await
}

fn gap(part: ClusterPart, why: GapWhy) -> ClusterGap {
    ClusterGap {
        part,
        why,
        within: Vec::new(),
    }
}

fn forbidden() -> FakeResponse {
    FakeResponse::kube_status(403, "Forbidden", "no")
}

// ---------------------------------------------------------------- the same problems

#[tokio::test(start_paused = true)]
async fn a_reading_gives_the_problems_of_the_live_session() {
    let clusters = [
        ("every sort", troubled(), 7),
        (
            "a refused store",
            Cluster::fixture("s1-key-missing-sync-failed.yaml"),
            1,
        ),
        (
            "a key that is not mapped",
            Cluster::fixture("s2-key-unmapped.yaml"),
            1,
        ),
        (
            "a Secret that does not exist",
            Cluster::fixture("s3-secret-absent.yaml"),
            1,
        ),
        ("nothing", Cluster::quiet(), 0),
    ];
    for (name, cluster, at_least) in clusters {
        let server = cluster.serve();
        let live = cluster.live(&server).await;
        let list = live.issue_list();
        let facts = facts(&server).await;
        let now = cluster.now + LATER;
        assert_eq!(facts.state.undecoded, live.state().undecoded, "{name}");
        let own: Vec<Told> = facts
            .issues(now)
            .iter()
            .filter(|issue| issue.severity.is_open())
            .map(told)
            .collect();
        let shown: Vec<Told> = list.open.iter().map(told).collect();
        assert!(own.len() >= at_least, "{name}: {own:#?}");
        // The order of two problems nothing else tells apart follows their age, which only the
        // live session has.
        let sorted = |mut all: Vec<Told>| {
            all.sort_by(|a, b| a.0.cmp(&b.0));
            all
        };
        assert_eq!(sorted(own), sorted(shown), "{name}");
        let reading = facts.reading(now);
        assert_eq!(reading.critical, list.counts.critical, "{name}");
        assert_eq!(reading.attention, list.counts.needs_attention, "{name}");
        assert_eq!(reading.gaps, Vec::new(), "{name}");
        assert_eq!(reading.quiet(), at_least == 0, "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_page_gets_the_worst_three_and_the_numbers() {
    let cluster = troubled();
    let reading = facts(&cluster.serve()).await.reading(cluster.now);
    assert_eq!(reading.version.as_deref(), Some("v1.31.4-eks-7f9249a"));
    let nodes = ClusterNodes {
        total: 2,
        not_ready: 1,
    };
    assert_eq!(reading.nodes, Some(nodes));
    assert_eq!(reading.worst.len(), 3);
    assert!(reading.problems() > 3);
    let critical = |issue: &Issue| issue.severity == IssueSeverity::Critical;
    assert!(reading.worst.iter().all(critical));
    assert!(reading.worst.iter().all(|issue| issue.chain.is_none()));
    assert_eq!(reading.at, cluster.now);
    let debug = format!("{reading:?}");
    assert!(!debug.contains("web"), "{debug}");
}

/// Nothing writes the Secrets of a cluster without External Secrets: the missing one is the cause,
/// as in the live session, and unlike where they cannot be read.
#[tokio::test(start_paused = true)]
async fn a_secret_missing_without_external_secrets_is_a_certain_cause() {
    let cluster = Cluster::fixture("s3-secret-absent.yaml");
    let server = cluster.serve();
    let reach = Reach {
        namespace: Some("payments".to_string()),
        ..reach()
    };
    for (eso, certainty) in [
        (Ok(None), Certainty::Certain),
        (Err(GapWhy::Failed), Certainty::Probable),
    ] {
        let facts = read(&server, None, eso, &reach).await;
        let issues = facts.issues(cluster.now);
        let cause = issues[0].chain_cause.as_ref().expect("a cause");
        assert_eq!(cause.object.kind, Kind::Secret);
        assert_eq!(cause.certainty, certainty, "{eso:?}");
    }
}

// ---------------------------------------------------------------- what is asked

#[tokio::test(start_paused = true)]
async fn a_cluster_where_all_is_well_is_asked_for_no_secret() {
    let server = Cluster::quiet().serve();
    let reading = facts(&server).await.reading(0);
    assert!(reading.quiet());
    let paths: Vec<String> = server.requests().into_iter().map(|own| own.path).collect();
    let secret = |path: &String| path.ends_with("/secrets") || path.ends_with("/configmaps");
    assert!(!paths.iter().any(secret), "{paths:?}");
    assert!(server.requests().iter().all(|own| own.method == "GET"));
}

#[tokio::test(start_paused = true)]
async fn the_secrets_are_asked_for_their_metadata_where_a_problem_is() {
    let cluster = troubled();
    let server = cluster.serve();
    facts(&server).await;
    server.assert_accept(SECRETS, METADATA_MEDIA_TYPE);
    assert_eq!(server.requests_to(SECRETS).len(), 1);
    // The live session does not watch these ones: they hold no ExternalSecret.
    for namespace in ["orders", "ledger", "batch"] {
        let path = format!("/api/v1/namespaces/{namespace}/secrets");
        assert!(server.requests_to(&path).is_empty(), "{namespace}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_whole_secret_is_never_kept() {
    let cluster = Cluster::fixture("s1-key-missing-sync-failed.yaml");
    let server = cluster.serve();
    let whole = json!({"kind": "SecretList", "apiVersion": "v1", "metadata": {}, "items": [
        {"metadata": {"name": "db", "namespace": "payments"}, "data": {"password": "a2Qtd2l0bmVzcw=="}},
    ]});
    server.always(
        RouteMatch::get(SECRETS),
        FakeResponse::json(200, &whole.to_string()),
    );
    let facts = facts(&server).await;
    assert!(facts.state.secrets.is_empty());
    assert_eq!(server.requests_to(SECRETS).len(), 1);
    assert!(facts.reading(cluster.now).problems() > 0);
}

// ---------------------------------------------------------------- what is not known

#[tokio::test(start_paused = true)]
async fn what_is_refused_is_a_gap_and_never_a_zero() {
    let server = Cluster::quiet().serve();
    for path in [NODES, CLAIMS] {
        server.always(RouteMatch::get(path), forbidden());
    }
    let reading = facts(&server).await.reading(0);
    assert_eq!(
        reading.gaps,
        vec![
            gap(ClusterPart::Nodes, GapWhy::Forbidden),
            gap(ClusterPart::PersistentVolumeClaims, GapWhy::Forbidden),
        ]
    );
    assert_eq!(reading.nodes, None);
    assert_eq!(reading.problems(), 0);
    assert!(!reading.quiet() && !reading.blank);
}

#[tokio::test(start_paused = true)]
async fn the_pods_are_read_where_the_account_may_list_them() {
    let mut cluster = Cluster::quiet();
    let own = vec![pod("web-1", "shop", waiting("CrashLoopBackOff"))];
    cluster
        .lists
        .insert((Kind::Pod, Some("shop".to_string())), own);
    let server = cluster.serve();
    server.always(RouteMatch::get(PODS), forbidden());
    let reading = facts(&server).await.reading(cluster.now);
    assert_eq!(reading.critical, 1);
    let expected = ClusterGap {
        within: vec!["shop".to_string()],
        ..gap(ClusterPart::Pods, GapWhy::Forbidden)
    };
    assert_eq!(reading.gaps, vec![expected]);
}

#[tokio::test(start_paused = true)]
async fn a_list_that_is_too_long_counts_up_to_there() {
    let cluster = Cluster::quiet();
    let server = cluster.serve();
    let crashing = pod("web-1", "shop", waiting("CrashLoopBackOff"));
    let page = json!({"kind": "PodList", "metadata": {"continue": "more"}, "items": [crashing]});
    server.always(
        RouteMatch::get(PODS),
        FakeResponse::json(200, &page.to_string()),
    );
    let reading = facts(&server).await.reading(cluster.now);
    assert_eq!(reading.critical, 1);
    assert_eq!(reading.gaps, vec![gap(ClusterPart::Pods, GapWhy::TooMuch)]);
}

#[tokio::test(start_paused = true)]
async fn a_list_that_does_not_end_does_not_stop_the_others() {
    let server = Cluster::quiet().serve();
    server.always(RouteMatch::get(PODS), FakeResponse::hang());
    server.always(RouteMatch::get(NAMESPACES), FakeResponse::hang());
    let started = tokio::time::Instant::now();
    let reading = facts(&server).await.reading(0);
    assert!(started.elapsed() <= READ_DEADLINE + Duration::from_secs(1));
    assert_eq!(
        reading.gaps,
        vec![
            gap(ClusterPart::Pods, GapWhy::Timeout),
            gap(ClusterPart::Namespaces, GapWhy::Timeout),
        ]
    );
    assert!(reading.nodes.is_some() && !reading.blank);
}

#[tokio::test(start_paused = true)]
async fn a_cluster_where_nothing_can_be_read_says_so() {
    let server = FakeApiServer::new();
    for path in [
        PODS,
        NODES,
        CLAIMS,
        DEPLOYMENTS,
        NAMESPACES,
        "/api/v1/events",
        "/api/v1/namespaces/shop/pods",
        "/api/v1/namespaces/shop/events",
    ] {
        server.always(RouteMatch::get(path), forbidden());
    }
    let reading = read(&server, None, Ok(None), &reach()).await.reading(0);
    assert!(reading.blank && !reading.quiet());
    assert_eq!(reading.problems(), 0);
    assert_eq!(reading.gaps.len(), 5);
}

/// External Secrets can be installed without one of its kinds of store: nothing of it is missing.
#[tokio::test(start_paused = true)]
async fn a_kind_of_store_that_the_cluster_does_not_serve_is_no_gap() {
    let cluster = Cluster::quiet();
    let server = cluster.serve();
    let served = [
        collection(Kind::ExternalSecret, None),
        collection(Kind::SecretStore, None),
    ];
    let absent = collection(Kind::ClusterSecretStore, None);
    server.always(
        RouteMatch::get(ESO),
        eso_kinds(&["externalsecrets", "secretstores"]),
    );
    server.always(
        RouteMatch::get(&absent),
        FakeResponse::kube_status(404, "NotFound", "the server could not find it"),
    );
    let reading = facts(&server).await.reading(cluster.now);
    assert_eq!(reading.gaps, Vec::new());
    assert!(reading.quiet());
    assert!(
        served
            .iter()
            .all(|path| server.requests_to(path).len() == 1)
    );
    // When the cluster does not say what it serves, each kind is asked for.
    server.always(
        RouteMatch::get(ESO),
        FakeResponse::kube_status(500, "InternalError", "no"),
    );
    let reading = facts(&server).await.reading(cluster.now);
    assert_eq!(
        reading.gaps,
        vec![gap(ClusterPart::SecretStores, GapWhy::Failed)]
    );
}

#[tokio::test(start_paused = true)]
async fn external_secrets_the_app_cannot_tell_are_a_gap() {
    let server = Cluster::quiet().serve();
    let facts = read(&server, None, Err(GapWhy::Failed), &reach()).await;
    let reading = facts.reading(0);
    assert_eq!(
        reading.gaps,
        vec![gap(ClusterPart::ExternalSecrets, GapWhy::Failed)]
    );
    assert!(!reading.quiet() && !reading.blank);
    let asked = server.requests_to("/apis/external-secrets.io/v1/externalsecrets");
    assert!(asked.is_empty());
}

// ---------------------------------------------------------------- the first request

#[tokio::test(start_paused = true)]
async fn a_cluster_that_does_not_answer_is_asked_nothing_more() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get("/version"),
        FakeResponse::fail(TransportError::Unreachable {
            server: "https://eks.example".to_string(),
            reason: "connection refused".to_string(),
        }),
    );
    assert_eq!(version(&server).await, Err(Code::WatchUnreachable));
    let refused = FakeApiServer::new();
    refused.always(
        RouteMatch::get("/version"),
        FakeResponse::kube_status(401, "Unauthorized", "who are you"),
    );
    assert!(version(&refused).await.is_err());
    let silent = FakeApiServer::new();
    silent.always(RouteMatch::get("/version"), forbidden());
    assert_eq!(version(&silent).await, Ok(None));
}
