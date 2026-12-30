//! The page "All my clusters" over in-process fake clusters: nothing before a click, one approval
//! at a time and only for who asks one, a failure that stays on its row, and no connection left
//! open once a cluster is said to be read.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use kd_api::Code;
use kd_api::clusters::{ClusterPart, GapWhy};
use kd_api::connection::ConnectionState;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::live::{ApiRequest, ApiResponse, ApiTransport, BoxFuture, TransportError};
use serde_json::{Value, json};

use super::Backend;
use super::clusters_io::run_on;
use super::tests::{Fixture, STEP, serve, serve_events};
use crate::clusters::{ClusterReadings, ClusterState, ClusterStates, ClusterStep, MAX_AT_ONCE};
use crate::live::LiveConfig;

/// Every cluster, told apart by the token of the request.
struct Many {
    clusters: BTreeMap<String, FakeApiServer>,
}

impl ApiTransport for Many {
    fn send(&self, request: ApiRequest) -> BoxFuture<'_, Result<ApiResponse, TransportError>> {
        let token = request.headers().get(http::header::AUTHORIZATION);
        let name = token
            .and_then(|token| token.to_str().ok()?.strip_prefix("Bearer token-of-"))
            .unwrap_or_default();
        match self.clusters.get(name) {
            Some(server) => server.send(request),
            None => Box::pin(async {
                Err(TransportError::Unreachable {
                    server: "https://gone.test".to_string(),
                    reason: "no route".to_string(),
                })
            }),
        }
    }
}

/// How a context of the test gets its credentials.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Auth {
    Token,
    Plugin,
}

struct Page {
    fixture: Fixture,
    config: LiveConfig,
    backend: Arc<Many>,
    readings: ClusterReadings,
    told: Arc<(Mutex<u64>, Condvar)>,
}

fn crashing(name: &str) -> Value {
    json!({
        "metadata": {"name": name, "namespace": "shop", "creationTimestamp": "2025-11-14T06:00:00Z"},
        "spec": {"containers": [{"name": "app", "image": "registry.test/app:1"}]},
        "status": {"phase": "Running", "containerStatuses": [{
            "name": "app", "image": "registry.test/app:1", "restartCount": 9, "ready": false,
            "state": {"waiting": {"reason": "CrashLoopBackOff"}},
        }]},
    })
}

/// A cluster that answers everything a reading asks, with these Pods.
fn cluster(user: &str, pods: &[Value]) -> FakeApiServer {
    let server = FakeApiServer::new();
    let review = json!({
        "kind": "SelfSubjectReview", "apiVersion": "authentication.k8s.io/v1",
        "status": {"userInfo": {"username": user, "groups": ["system:authenticated"]}},
    });
    server.always(
        RouteMatch::post("/apis/authentication.k8s.io/v1/selfsubjectreviews"),
        FakeResponse::json(201, &review.to_string()),
    );
    serve(&server, "/api/v1/pods", "PodList", "v1", pods);
    serve_events(&server, &[]);
    for group in [
        "/apis/external-secrets.io",
        "/apis/argoproj.io/v1alpha1",
        "/apis/cert-manager.io/v1",
    ] {
        server.always(
            RouteMatch::get(group),
            FakeResponse::kube_status(404, "NotFound", "no such group"),
        );
    }
    let table = |columns: &[&str], rows: Value| {
        let columns: Vec<Value> = columns.iter().map(|name| json!({"name": name})).collect();
        json!({"kind": "Table", "apiVersion": "meta.k8s.io/v1", "metadata": {},
               "columnDefinitions": columns, "rows": rows})
    };
    let ok = |path: &str, body: Value| {
        server.always(
            RouteMatch::get(path),
            FakeResponse::json(200, &body.to_string()),
        );
    };
    ok("/version", json!({"gitVersion": "v1.33.1"}));
    ok(
        "/api/v1/nodes",
        table(&["Name", "Status"], json!([{"cells": ["node-a", "Ready"]}])),
    );
    ok(
        "/apis/apps/v1/deployments",
        table(&["Name", "Ready", "Up-to-date", "Available"], json!([])),
    );
    ok(
        "/api/v1/persistentvolumeclaims",
        table(&["Name", "Status"], json!([])),
    );
    let heads = json!({"kind": "PartialObjectMetadataList", "apiVersion": "meta.k8s.io/v1",
                       "metadata": {}, "items": []});
    // Where a Pod waits, the names of what it may wait for: never a value.
    for path in [
        "/api/v1/namespaces",
        "/api/v1/namespaces/shop/secrets",
        "/api/v1/namespaces/shop/configmaps",
    ] {
        server.always(
            RouteMatch::get(path),
            FakeResponse::json(200, &heads.to_string())
                .content_type("application/json;as=PartialObjectMetadataList;v=v1;g=meta.k8s.io"),
        );
    }
    server
}

impl Page {
    /// A page of these contexts. The plugin of each runs `plugin` first, after it left a mark.
    fn new(contexts: &[(&str, Auth, Option<FakeApiServer>)], plugin: &str) -> Page {
        let fixture = Fixture::new();
        let (ran, waits) = (fixture.root().join("ran"), fixture.root().join("waits"));
        fixture.set_plugin(&format!(
            "echo $1 >> '{}'\nWAITS='{}'\n{plugin}\necho \"{{\\\"apiVersion\\\":\\\"client.authentication.k8s.io/v1\\\",\
             \\\"kind\\\":\\\"ExecCredential\\\",\\\"status\\\":{{\\\"token\\\":\\\"token-of-$1\\\"}}}}\"\n",
            ran.display(),
            waits.display()
        ));
        let mut text = String::from("apiVersion: v1\nkind: Config\nclusters:\n");
        for (name, _, _) in contexts {
            text += &format!("- {{name: {name}, cluster: {{server: 'https://{name}.test'}}}}\n");
        }
        text += "contexts:\n";
        for (name, _, _) in contexts {
            text += &format!(
                "- {{name: {name}, context: {{cluster: {name}, user: {name}, namespace: shop}}}}\n"
            );
        }
        text += "users:\n";
        for (name, auth, _) in contexts {
            text += &match auth {
                Auth::Token => format!("- {{name: {name}, user: {{token: token-of-{name}}}}}\n"),
                Auth::Plugin => format!(
                    "- {{name: {name}, user: {{exec: {{apiVersion: client.authentication.k8s.io/v1, \
                     command: kd-fake-plugin, args: [{name}], interactiveMode: Never}}}}}}\n"
                ),
            };
        }
        let kubeconfig: PathBuf = fixture.root().join("kubeconfig");
        std::fs::write(&kubeconfig, text).expect("kubeconfig");
        let mut config = fixture.config(None);
        config.kubeconfig_flags = vec![kubeconfig];
        let clusters = contexts
            .iter()
            .filter_map(|(name, _, server)| Some((name.to_string(), server.clone()?)))
            .collect();
        let backend = Arc::new(Many { clusters });
        let told = Arc::new((Mutex::new(0), Condvar::new()));
        let (tell, transport) = (Arc::clone(&told), Arc::clone(&backend));
        let readings = ClusterReadings::over(
            move || {
                *tell.0.lock().expect("told") += 1;
                tell.1.notify_all();
            },
            Arc::new(move |orders, shared| {
                let transport = Arc::clone(&transport) as Arc<dyn ApiTransport>;
                run_on(orders, shared, Backend::InProcess(transport));
            }),
        );
        Page {
            fixture,
            config,
            backend,
            readings,
            told,
        }
    }

    fn read(&self, contexts: &[&str]) {
        let contexts = contexts.iter().map(ToString::to_string).collect();
        self.readings.read(self.config.clone(), contexts);
    }

    /// Waits until `wanted` holds.
    fn wait(&self, wanted: impl Fn(&ClusterStates) -> bool) -> ClusterStates {
        let deadline = Instant::now() + STEP;
        let mut told = self.told.0.lock().expect("told");
        loop {
            let states = self.readings.states();
            if wanted(&states) {
                return states;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "{states:?}");
            told = self.told.1.wait_timeout(told, left).expect("told").0;
        }
    }

    /// Waits until nothing is being read any more.
    fn rest(&self) -> ClusterStates {
        self.wait(|states| !states.values().any(|state| state.step.is_busy()))
    }

    /// Waits for the request of approval of `context`, the only one: its fingerprint.
    fn approval(&self, context: &str) -> String {
        let states = self.wait(|states| {
            let asked = approvals(states);
            assert!(asked.len() <= 1, "one at a time: {asked:?}");
            asked.iter().any(|(name, _)| name == context)
        });
        approvals(&states).remove(0).1
    }

    /// The contexts whose plugin ran, in order.
    fn ran(&self) -> Vec<String> {
        let ran = std::fs::read_to_string(self.fixture.root().join("ran"));
        ran.map_or_else(
            |_| Vec::new(),
            |text| text.lines().map(str::to_string).collect(),
        )
    }

    /// Who holds the way to the clusters. A connection is one more.
    fn holders(&self) -> usize {
        Arc::strong_count(&self.backend)
    }

    /// Waits until no connection is open.
    fn closes(&self, before: usize) {
        let deadline = Instant::now() + STEP;
        while self.holders() != before {
            assert!(Instant::now() < deadline, "{} held", self.holders());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn asked(&self, name: &str) -> usize {
        self.backend.clusters[name].requests().len()
    }
}

/// The contexts that wait for an approval, with its fingerprint.
fn approvals(states: &ClusterStates) -> Vec<(String, String)> {
    let waiting = states.iter().filter_map(|(name, state)| match &state.step {
        ClusterStep::Approval(request) => {
            assert_eq!(&request.context, name);
            Some((name.clone(), request.fingerprint.clone()))
        }
        _ => None,
    });
    waiting.collect()
}

fn critical(state: &ClusterState) -> Option<u32> {
    state.reading.as_ref().map(|reading| reading.critical)
}

#[test]
fn nothing_runs_before_a_click_and_each_cluster_is_read_once() {
    let page = Page::new(
        &[
            ("a", Auth::Token, Some(cluster("jane", &[]))),
            ("b", Auth::Token, Some(cluster("jane", &[crashing("web")]))),
            ("c", Auth::Token, Some(cluster("ops", &[]))),
        ],
        "",
    );
    let before = page.holders();
    assert!(page.readings.states().is_empty());
    // Nothing to stop, and no thread for it.
    page.readings.stop();
    page.readings.keep(Vec::new());
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(page.asked("a") + page.asked("b") + page.asked("c"), 0);
    assert!(format!("{:?}", page.readings).contains("clusters: 0"));

    page.read(&["a", "b"]);
    let states = page.rest();
    let first = states["a"].reading.as_ref().expect("read");
    assert_eq!(first.gaps, Vec::new());
    assert!(first.quiet());
    assert_eq!(first.version.as_deref(), Some("v1.33.1"));
    assert_eq!(first.nodes.map(|nodes| nodes.total), Some(1));
    assert_eq!(states["a"].user.as_deref(), Some("jane"));
    let second = states["b"].reading.as_ref().expect("read");
    assert_eq!((second.critical, second.worst.len()), (1, 1));
    assert_eq!(page.asked("c"), 0, "nobody asked for it");
    // The thread keeps the way to them, and no connection.
    page.closes(before + 1);
    for name in ["a", "b"] {
        let server = &page.backend.clusters[name];
        assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
        for request in server.requests() {
            let review = request.path.ends_with("/selfsubjectreviews");
            assert!(review || request.method == "GET", "{}", request.path);
            assert!(request.query_value("watch").is_none(), "{}", request.path);
            if ["/secrets", "/configmaps"]
                .iter()
                .any(|end| request.path.ends_with(end))
            {
                let accept = request.accept().unwrap_or_default();
                assert!(accept.contains("as=PartialObjectMetadataList"), "{accept}");
            }
        }
    }
    // It is never read again by itself.
    let asked = page.asked("a");
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(page.asked("a"), asked);
    page.read(&["a"]);
    page.rest();
    assert_eq!(page.asked("a"), 2 * asked);
}

#[test]
fn the_connection_is_closed_before_the_cluster_is_said_to_be_read() {
    let page = Page::new(&[("a", Auth::Token, Some(cluster("jane", &[])))], "");
    let before = page.holders();
    let backend = Arc::downgrade(&page.backend);
    let held = Arc::new(Mutex::new((None, None)));
    let seen = Arc::clone(&held);
    let transport = Arc::clone(&page.backend);
    let slot: Arc<Mutex<Option<ClusterReadings>>> = Arc::default();
    let own = Arc::clone(&slot);
    // Who holds the way to the cluster while it is read, then when it is said to be read.
    let readings = ClusterReadings::over(
        move || {
            let own = own.lock().expect("slot");
            let Some(state) = own.as_ref().map(ClusterReadings::states) else {
                return;
            };
            let count = backend
                .upgrade()
                .map(|backend| Arc::strong_count(&backend) - 1);
            let mut seen = seen.lock().expect("seen");
            if state["a"].reading.is_some() {
                seen.1 = count;
            } else if state["a"].step == ClusterStep::Reading {
                seen.0 = count;
            }
        },
        Arc::new(move |orders, shared| {
            let transport = Arc::clone(&transport) as Arc<dyn ApiTransport>;
            run_on(orders, shared, Backend::InProcess(transport));
        }),
    );
    *slot.lock().expect("slot") = Some(readings.clone());
    readings.read(page.config.clone(), vec!["a".to_string()]);
    let deadline = Instant::now() + STEP;
    while held.lock().expect("held").1.is_none() {
        assert!(Instant::now() < deadline, "never read");
        std::thread::sleep(Duration::from_millis(5));
    }
    // Four stay for as long as the task: the runner of this test, the one of its thread, the
    // task and what it connects with. The connection and who tells its steps are gone.
    let (reading, read) = *held.lock().expect("held");
    assert_eq!((reading, read), (Some(before + 6), Some(before + 4)));
    readings.close();
}

#[test]
fn plugins_are_approved_one_at_a_time_and_never_run_before() {
    let server = || Some(cluster("ops", &[]));
    let page = Page::new(
        &[
            ("p1", Auth::Plugin, server()),
            ("p2", Auth::Plugin, server()),
            ("p3", Auth::Plugin, server()),
            ("t", Auth::Token, server()),
        ],
        "",
    );
    let before = page.holders();
    page.read(&["p1", "p2", "p3", "t"]);
    let fingerprint = page.approval("p1");
    // The one that needs no plugin does not wait for the answer.
    page.wait(|states| states["t"].reading.is_some());
    let states = page.readings.states();
    for waiting in ["p2", "p3"] {
        assert_eq!(states[waiting].step, ClusterStep::Waiting { sign_in: true });
    }
    // Not the plugin that was shown.
    page.readings.approve("0".repeat(64));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(page.ran(), Vec::<String>::new());
    assert_eq!(page.asked("p1"), 0, "and nothing is contacted");

    page.readings.approve(fingerprint);
    page.wait(|states| critical(&states["p1"]).is_some());
    page.approval("p2");
    assert_eq!(page.ran(), ["p1"]);
    // Refused: it is not read, and the next one is asked.
    page.readings.skip("p2".to_string());
    let fingerprint = page.approval("p3");
    page.readings.approve(fingerprint);
    let states = page.rest();
    assert_eq!(states["p2"], ClusterState::default());
    assert_eq!(page.asked("p2"), 0);
    assert_eq!(page.ran(), ["p1", "p3"]);
    page.closes(before + 1);

    // Those that are approved already come first, whatever the order of the page.
    page.read(&["p2", "p3", "p1"]);
    page.approval("p2");
    assert_eq!(page.ran(), ["p1", "p3", "p3", "p1"]);
    page.readings.stop();
    let states = page.rest();
    assert!(critical(&states["p1"]).is_some(), "what was read stays");
    assert!(critical(&states["p2"]).is_none());
}

#[test]
fn a_failure_stays_on_its_row_and_what_was_read_before_too() {
    let server = cluster("jane", &[crashing("web")]);
    let page = Page::new(
        &[
            ("gone", Auth::Token, None),
            ("here", Auth::Token, Some(server.clone())),
        ],
        "",
    );
    page.read(&["gone", "here", "not-in-the-kubeconfig"]);
    let states = page.rest();
    let failure = |states: &ClusterStates, name: &str| match &states[name].step {
        ClusterStep::Failed { failure, .. } => failure.clone(),
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(failure(&states, "gone").code, Code::WatchUnreachable);
    assert_eq!(
        failure(&states, "not-in-the-kubeconfig").code,
        Code::AuthContextNotFound
    );
    assert_eq!(critical(&states["here"]), Some(1));
    // It stops answering: the row says so, and still has its last reading.
    server.always(
        RouteMatch::get("/version"),
        FakeResponse::fail(TransportError::Unreachable {
            server: "https://here.test".to_string(),
            reason: "no route".to_string(),
        }),
    );
    page.read(&["here"]);
    let states = page.rest();
    let failed = failure(&states, "here");
    assert_eq!(failed.code, Code::WatchUnreachable);
    assert_eq!(
        failed.params.get("server").map(String::as_str),
        Some("https://here.test")
    );
    assert_eq!(critical(&states["here"]), Some(1));
    // It answers, and not who the user is: nothing was watched, and nothing asks it again.
    server.always(
        RouteMatch::post("/apis/authentication.k8s.io/v1/selfsubjectreviews"),
        FakeResponse::kube_status(500, "InternalError", "etcd is gone"),
    );
    page.read(&["here"]);
    let failed = failure(&page.rest(), "here");
    assert_eq!(failed.code, Code::ReadFailed);
    assert_eq!(failed.params.get("status").map(String::as_str), Some("500"));
}

#[test]
fn a_login_that_waits_can_be_skipped_and_its_plugin_stops() {
    let server = || Some(cluster("ops", &[]));
    let page = Page::new(
        &[
            ("p1", Auth::Plugin, server()),
            ("p2", Auth::Plugin, server()),
        ],
        "if [ $1 = p1 ]; then\n\
         echo 'open https://sso.test/device' >&2\n\
         while :; do echo wait >> \"$WAITS\"; /bin/sleep 0.2; done\nfi",
    );
    let before = page.holders();
    page.read(&["p1", "p2"]);
    let fingerprint = page.approval("p1");
    page.readings.approve(fingerprint);
    let shown = |state: &ConnectionState| match state {
        ConnectionState::Interactive { url, .. } => url.is_some(),
        ConnectionState::Connecting { stderr_tail, .. } => !stderr_tail.is_empty(),
        _ => false,
    };
    page.wait(
        |states| matches!(&states["p1"].step, ClusterStep::Connecting(state) if shown(state)),
    );
    page.readings.skip("p1".to_string());
    page.approval("p2");
    assert_eq!(page.readings.states()["p1"].step, ClusterStep::Rest);
    let waits = || std::fs::read_to_string(page.fixture.root().join("waits")).unwrap_or_default();
    std::thread::sleep(Duration::from_millis(300));
    let said = waits();
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(waits(), said, "the login still waits");
    assert_eq!(page.asked("p1"), 0);
    // The app quits: nothing is left.
    page.readings.close();
    page.closes(before);
}

#[test]
fn two_clusters_are_read_at_a_time_at_most() {
    let names = ["a", "b", "c", "d", "e"];
    let clusters: Vec<(&str, Auth, Option<FakeApiServer>)> = names
        .iter()
        .map(|name| {
            let server = cluster("jane", &[]);
            // Each reading stays there until the deadline of its test says enough.
            server.always(RouteMatch::get("/api/v1/nodes"), FakeResponse::hang());
            (*name, Auth::Token, Some(server))
        })
        .collect();
    let page = Page::new(&clusters, "");
    page.read(&names);
    let reading = |states: &ClusterStates| {
        let reading = states
            .values()
            .filter(|own| own.step == ClusterStep::Reading);
        reading.count()
    };
    page.wait(|states| reading(states) == MAX_AT_ONCE);
    std::thread::sleep(Duration::from_millis(100));
    let states = page.readings.states();
    assert_eq!(reading(&states), MAX_AT_ONCE, "{states:?}");
    let waiting = ClusterStep::Waiting { sign_in: false };
    assert_eq!(states.values().filter(|own| own.step == waiting).count(), 3);
    let contacted = names.iter().filter(|name| page.asked(name) > 0).count();
    assert_eq!(contacted, MAX_AT_ONCE);
    // One that is taken out of the page is forgotten; the others go on.
    let kept: Vec<String> = ["b", "c", "d", "e"].map(String::from).to_vec();
    page.readings.keep(kept);
    page.wait(|states| !states.contains_key("a") && reading(states) == MAX_AT_ONCE);
    page.readings.stop();
    assert!(page.rest().values().all(|own| own.reading.is_none()));
}

#[test]
fn what_may_not_be_listed_is_missing_and_nothing_is_written() {
    let server = cluster("jane", &[]);
    server.always(
        RouteMatch::get("/api/v1/nodes"),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    let page = Page::new(&[("a", Auth::Token, Some(server))], "");
    let stored = page.fixture.stored_bytes();
    page.read(&["a"]);
    let states = page.rest();
    let reading = states["a"].reading.as_ref().expect("read");
    assert_eq!(reading.gaps.len(), 1);
    let gap = &reading.gaps[0];
    assert_eq!((gap.part, gap.why), (ClusterPart::Nodes, GapWhy::Forbidden));
    assert_eq!((reading.problems(), reading.quiet()), (0, false));
    assert_eq!(page.fixture.stored_bytes(), stored);
}
