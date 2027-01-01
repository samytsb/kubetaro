//! When the way of a request is read, without a thread and without a cluster: the answers
//! come from a fake API server, read here and now.

use std::cell::RefCell;

use kd_api::freshness::Freshness;
use kd_api::reach::{BreakKind, http_routes, ingresses, services};
use kd_api::resources::{KindCategory, ResourceKind};
use kd_api::{Kind, Scope};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::model::{Condition, ConditionStatus, Meta, Pairs, Pod, Sym};
use kd_core::reach::{GatewayVersions, read, read_workloads};
use serde_json::{Value, json};

use super::*;

const NOW: UnixMillis = 1_800_000_000_000;
const SERVICE: &str = "/api/v1/namespaces/shop/services/web";
const SLICES: &str = "/apis/discovery.k8s.io/v1/namespaces/shop/endpointslices";
const POLICIES: &str = "/apis/networking.k8s.io/v1/namespaces/shop/networkpolicies";
const DEPLOYMENTS: &str = "/apis/apps/v1/namespaces/shop/deployments";
const STATEFUL_SETS: &str = "/apis/apps/v1/namespaces/shop/statefulsets";

fn web() -> ObjectKey {
    ObjectKey::namespaced(Kind::Resource(services()), "shop", "web")
}

struct Sink(RefCell<Vec<Event>>);

impl EventSink for Sink {
    fn waiting(&self) -> usize {
        0
    }

    fn try_send(&self, message: EventMessage) -> Option<EventMessage> {
        self.0.borrow_mut().push(message.body);
        None
    }
}

/// What was said since the last call, each about the Service `web`: `reading`, `gone`,
/// `unread`, `whole`, or the name of the first break.
fn said(host: &mut ReachHost) -> Vec<String> {
    let sink = Sink(RefCell::new(Vec::new()));
    host.flush(Generation::default(), &sink);
    let word = |state: ReachState| match state {
        ReachState::Reading => "reading".to_string(),
        ReachState::Gone => "gone".to_string(),
        ReachState::Unread { .. } => "unread".to_string(),
        ReachState::Read { reach } => match reach.breaks.first().map(|found| &found.what) {
            None => "whole".to_string(),
            Some(BreakKind::NoPodSelected) => "no pod".to_string(),
            Some(BreakKind::NoPodReady) => "not ready".to_string(),
            Some(BreakKind::ScaledToZero { .. }) => "scaled to 0".to_string(),
            Some(other) => format!("{other:?}"),
        },
    };
    sink.0
        .take()
        .into_iter()
        .map(|event| match event {
            Event::ReachUpdated { object, state } => {
                assert_eq!(object, web());
                word(state)
            }
            other => panic!("{other:?}"),
        })
        .collect()
}

fn state(pods: &[bool]) -> State {
    let mut state = State::new();
    for (index, ready) in pods.iter().enumerate() {
        state.upsert_pod(Pod {
            meta: Meta {
                name: Sym::from(format!("web-{index}").as_str()),
                namespace: Some(Sym::from("shop")),
                labels: Pairs(vec![(Sym::from("app"), Sym::from("web"))]),
                ..Meta::default()
            },
            conditions: vec![Condition {
                condition_type: Sym::from("Ready"),
                status: if *ready {
                    ConditionStatus::True
                } else {
                    ConditionStatus::False
                },
                ..Condition::default()
            }],
            ..Pod::default()
        });
    }
    let scope = Scope {
        kind: Kind::Pod,
        namespace: None,
    };
    state.set_freshness(scope, Freshness::Live);
    state
}

fn list(items: &Value) -> FakeResponse {
    FakeResponse::json(200, &json!({"metadata": {}, "items": items}).to_string())
}

/// The Service `web`, without a ready address, and a Deployment scaled to 0.
fn cluster() -> FakeApiServer {
    let server = FakeApiServer::new();
    let service = json!({"kind": "Service", "metadata": {"name": "web"},
        "spec": {"type": "ClusterIP", "selector": {"app": "web"}, "ports": []}});
    let deployment = json!([{"metadata": {"name": "web"}, "spec": {"replicas": 0,
        "template": {"metadata": {"labels": {"app": "web"}}}}}]);
    for (path, response) in [
        (SERVICE, FakeResponse::json(200, &service.to_string())),
        (SLICES, list(&json!([]))),
        (POLICIES, list(&json!([]))),
        (DEPLOYMENTS, list(&deployment)),
        (STATEFUL_SETS, list(&json!([]))),
    ] {
        server.always(RouteMatch::get(path), response);
    }
    server
}

/// One host, its cluster and the Pods it sees.
struct Desk {
    host: ReachHost,
    server: FakeApiServer,
    state: State,
}

impl Desk {
    fn new(pods: &[bool]) -> Desk {
        let mut host = ReachHost::new();
        assert_eq!(host.navigated(Some(&web())), None);
        Desk {
            host,
            server: cluster(),
            state: state(pods),
        }
    }

    fn tick(&mut self, now: UnixMillis) -> Option<ReachTask> {
        self.host.tick(now, true, &self.state, &KindList::default())
    }

    /// The answer of the cluster to `task`.
    fn answer(&self, task: ReachTask) -> ReachInput {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("a runtime");
        runtime.block_on(async {
            match task {
                ReachTask::Read {
                    id,
                    start,
                    versions,
                    refused,
                } => ReachInput::Read {
                    id,
                    outcome: read(&self.server, &start, &versions, &refused).await,
                },
                ReachTask::Workloads {
                    id,
                    namespaces,
                    refused,
                } => ReachInput::Workloads {
                    id,
                    workloads: read_workloads(&self.server, &namespaces, &refused).await,
                },
                ReachTask::Cancel => panic!("nothing to answer"),
            }
        })
    }

    /// Runs the read due at `now` to its end; how many tasks it took.
    fn run(&mut self, now: UnixMillis) -> usize {
        let mut task = self.tick(now);
        let mut tasks = 0;
        while let Some(next) = task {
            tasks += 1;
            let input = self.answer(next);
            task = self.host.apply(input, &self.state, now);
        }
        tasks
    }
}

#[test]
fn the_way_is_read_once_when_a_service_opens_and_not_again_when_it_is_whole() {
    let mut other = ReachHost::new();
    let secret = ObjectKey::namespaced(Kind::Secret, "shop", "token");
    assert_eq!(other.navigated(Some(&secret)), None);
    assert_eq!(
        other.tick(NOW, true, &state(&[]), &KindList::default()),
        None
    );

    let mut desk = Desk::new(&[true]);
    let slice = json!([{"metadata": {"name": "web-1",
        "labels": {"kubernetes.io/service-name": "web"}},
        "endpoints": [{"addresses": ["10.0.0.1"], "conditions": {"ready": true}}]}]);
    desk.server = FakeApiServer::new();
    desk.server.always(RouteMatch::get(SLICES), list(&slice));
    desk.server.always(
        RouteMatch::get(SERVICE),
        FakeResponse::json(
            200,
            &json!({"kind": "Service", "spec": {"selector": {"app": "web"}}}).to_string(),
        ),
    );
    desk.server
        .always(RouteMatch::get(POLICIES), list(&json!([])));
    assert_eq!(desk.run(NOW), 1, "no workload to read");
    assert_eq!(said(&mut desk.host), ["reading", "whole"]);
    assert_eq!(desk.run(NOW + 10 * AGAIN_MS), 0);
    // The same detail again, as when its tab changes: nothing.
    assert_eq!(desk.host.navigated(Some(&web())), None);
    assert_eq!(desk.run(NOW + 20 * AGAIN_MS), 0);
    // The Ingress of the namespace has its own way.
    let ingress = ObjectKey::namespaced(Kind::Resource(ingresses()), "shop", "shop");
    assert_eq!(desk.host.navigated(Some(&ingress)), None);
    assert!(desk.tick(NOW + 20 * AGAIN_MS).is_some());
}

/// The Gateway API is asked in the version of the kinds the cluster serves, and the workloads
/// in the namespace of the Service an HTTPRoute sends to.
#[test]
fn an_http_route_is_read_in_its_version_and_its_services_where_they_are() {
    const ROUTE: &str = "/apis/gateway.networking.k8s.io/v1beta1/namespaces/web/httproutes/shop";
    let id = http_routes();
    let kinds = KindList {
        kinds: vec![ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: "HTTPRoute".to_string(),
            group: "gateway.networking.k8s.io".to_string(),
            version: "v1beta1".to_string(),
            plural: "httproutes".to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Network,
            dedicated_page: false,
        }],
        ..KindList::default()
    };
    assert_ne!(GatewayVersions::served(&kinds), GatewayVersions::default());

    let mut desk = Desk::new(&[]);
    let route = json!({"kind": "HTTPRoute", "metadata": {"name": "shop"}, "spec": {"rules": [
        {"backendRefs": [{"name": "web", "namespace": "shop", "port": 80}]}]}});
    let route = FakeResponse::json(200, &route.to_string());
    desk.server.always(RouteMatch::get(ROUTE), route);
    let start = ObjectKey::namespaced(Kind::Resource(id), "web", "shop");
    desk.host.navigated(Some(&start));
    let task = desk.host.tick(NOW, true, &desk.state, &kinds);
    let input = desk.answer(task.expect("a read"));
    let next = desk.host.apply(input, &desk.state, NOW);
    assert!(desk.server.requests().iter().any(|sent| sent.path == ROUTE));
    match next {
        Some(ReachTask::Workloads { namespaces, .. }) => assert_eq!(namespaces, ["shop"]),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_workloads_are_read_before_anything_is_said_of_a_selector_without_a_pod() {
    let mut desk = Desk::new(&[]);
    let read = desk.tick(NOW).expect("a read");
    let input = desk.answer(read);
    let next = desk.host.apply(input, &desk.state, NOW);
    assert!(
        matches!(next, Some(ReachTask::Workloads { .. })),
        "{next:?}"
    );
    assert_eq!(said(&mut desk.host), ["reading"], "not `no pod` yet");
    // One read at a time, however long it takes.
    assert_eq!(desk.tick(NOW + 10 * AGAIN_MS), None);
    let input = desk.answer(next.expect("the workloads"));
    assert_eq!(desk.host.apply(input, &desk.state, NOW), None);
    assert_eq!(said(&mut desk.host), ["scaled to 0"]);
}

#[test]
fn while_something_is_wrong_the_way_is_read_again_every_30_seconds() {
    let mut desk = Desk::new(&[false]);
    assert_eq!(desk.run(NOW), 1);
    assert_eq!(said(&mut desk.host), ["reading", "not ready"]);
    assert_eq!(desk.tick(NOW + AGAIN_MS - 1), None);
    assert_eq!(desk.run(NOW + AGAIN_MS), 1);
    assert_eq!(said(&mut desk.host), ["not ready"]);
}

#[test]
fn a_clock_set_back_does_not_hold_the_next_read() {
    let mut desk = Desk::new(&[false, false]);
    assert_eq!(desk.run(NOW), 1);
    said(&mut desk.host);
    let before = NOW - 3_600_000;
    desk.state = state(&[false]);
    assert_eq!(desk.run(before), 1);
    assert_eq!(said(&mut desk.host), ["not ready", "not ready"]);
}

/// "lu à HH:MM" is the time of the last read: a Pod that changes reads nothing.
#[test]
fn a_pod_that_changes_leaves_the_time_of_the_read() {
    let read_at = |desk: &mut Desk| {
        let sink = Sink(RefCell::new(Vec::new()));
        desk.host.flush(Generation::default(), &sink);
        match sink.0.take().pop() {
            Some(Event::ReachUpdated {
                state: ReachState::Read { reach },
                ..
            }) => reach.read_at,
            other => panic!("{other:?}"),
        }
    };
    let mut desk = Desk::new(&[false, false]);
    desk.run(NOW);
    assert_eq!(read_at(&mut desk), NOW);
    let later = NOW + READ_INTERVAL_MS + PODS_CHECK_MS;
    desk.state = state(&[false]);
    assert_eq!(desk.tick(later), None);
    assert_eq!(read_at(&mut desk), NOW);
    assert_eq!(desk.run(later + SETTLE_MS), 1);
    assert_eq!(read_at(&mut desk), later + SETTLE_MS);
}

#[test]
fn the_pods_change_what_is_said_at_once_and_the_way_is_read_again_a_moment_later() {
    let mut desk = Desk::new(&[false, false]);
    desk.run(NOW);
    said(&mut desk.host);
    // A Pod of another Service: nothing.
    let mut now = NOW + READ_INTERVAL_MS;
    assert_eq!(desk.tick(now), None);
    assert!(said(&mut desk.host).is_empty());
    // One of them went.
    now += PODS_CHECK_MS;
    desk.state = state(&[false]);
    assert_eq!(desk.tick(now), None);
    assert_eq!(said(&mut desk.host), ["not ready"]);
    // Another change does not put the read off.
    desk.state = state(&[false, false, false]);
    assert_eq!(desk.tick(now + SETTLE_MS - 1), None);
    assert_eq!(said(&mut desk.host), ["not ready"]);
    assert_eq!(desk.run(now + SETTLE_MS), 1);
    said(&mut desk.host);
    // The last Pod went: the workloads are read before a word is said.
    now += 2 * READ_INTERVAL_MS;
    desk.state = state(&[]);
    assert_eq!(desk.tick(now), None);
    assert!(said(&mut desk.host).is_empty());
    assert_eq!(desk.run(now + SETTLE_MS), 2);
    assert_eq!(said(&mut desk.host), ["scaled to 0"]);
}

#[test]
fn a_change_of_the_service_or_a_confirmed_action_reads_the_way_again() {
    let mut desk = Desk::new(&[false]);
    desk.run(NOW);
    let mut now = NOW + READ_INTERVAL_MS;
    let other = ObjectKey::namespaced(Kind::Resource(services()), "shop", "api");
    desk.host.kind_feed(&KindFeed::Delete(other), now);
    assert_eq!(desk.tick(now + SETTLE_MS), None);
    desk.host.kind_feed(&KindFeed::Delete(web()), now);
    assert_eq!(desk.tick(now + SETTLE_MS - 1), None);
    assert_eq!(desk.run(now + SETTLE_MS), 1);
    now += 2 * READ_INTERVAL_MS;
    desk.host.acted(now);
    said(&mut desk.host);
    desk.server = FakeApiServer::new();
    assert_eq!(desk.run(now + SETTLE_MS), 1);
    assert_eq!(said(&mut desk.host), ["gone"]);
    assert_eq!(desk.tick(now + 10 * AGAIN_MS), None, "gone: nothing to ask");
}

#[test]
fn a_right_that_is_missing_is_not_asked_again_and_a_failure_is() {
    let answer = |status: u16| {
        let mut desk = Desk::new(&[]);
        desk.server = FakeApiServer::new();
        desk.server.always(
            RouteMatch::get(SERVICE),
            FakeResponse::kube_status(status, "Reason", "no"),
        );
        desk.run(NOW);
        assert_eq!(said(&mut desk.host), ["reading", "unread"]);
        desk.tick(NOW + AGAIN_MS).is_some()
    };
    assert!(!answer(403));
    assert!(answer(500));
}

#[test]
fn a_refused_start_is_asked_once_while_its_detail_is_open() {
    let mut desk = Desk::new(&[]);
    desk.server = FakeApiServer::new();
    let refused = FakeResponse::kube_status(403, "Forbidden", "no");
    desk.server.always(RouteMatch::get(SERVICE), refused);
    desk.run(NOW);
    // Somebody acts on it: the way is read again, and says the same without asking.
    let now = NOW + READ_INTERVAL_MS;
    desk.host.acted(now);
    assert_eq!(desk.run(now + SETTLE_MS), 1);
    assert_eq!(said(&mut desk.host), ["reading", "unread", "unread"]);
    assert_eq!(desk.server.requests().len(), 1);
    // Another detail, then this one again: it is asked again.
    desk.host.navigated(None);
    desk.host.navigated(Some(&web()));
    desk.run(now + AGAIN_MS);
    assert_eq!(desk.server.requests().len(), 2);
}

#[test]
fn leaving_cancels_the_read_and_a_new_session_reads_again() {
    let mut desk = Desk::new(&[false]);
    let read = desk.tick(NOW).expect("a read");
    let late = desk.answer(read);
    assert_eq!(desk.host.navigated(None), Some(ReachTask::Cancel));
    said(&mut desk.host);
    assert_eq!(desk.host.apply(late, &desk.state, NOW), None);
    assert!(said(&mut desk.host).is_empty());

    let mut desk = Desk::new(&[false]);
    let kinds = KindList::default();
    let offline = desk.host.tick(NOW, false, &desk.state, &kinds);
    assert_eq!(offline, None);
    let read = desk.tick(NOW).expect("a read");
    let lost = desk.answer(read);
    desk.host.session_ended();
    assert_eq!(desk.host.apply(lost, &desk.state, NOW), None);
    assert_eq!(said(&mut desk.host), ["reading"]);
    assert_eq!(desk.run(NOW + READ_INTERVAL_MS), 1);
    assert_eq!(said(&mut desk.host), ["not ready"]);
}
