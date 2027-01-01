//! When the policies are read, without a thread: the readings run over an in-process fake.

use std::cell::RefCell;

use kd_api::freshness::Freshness;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::resources::{KindList, ResourceId};
use kd_api::talk::{SideState, TalkAnswer, TalkPass};
use kd_api::{Kind, Scope};
use kd_core::engine::EngineChannels;
use kd_core::kinds::builtin_kinds;
use kd_core::live::TransportError;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::model::Interner;
use kd_core::talk::{read, read_pods};
use serde_json::{Value, json};

use super::*;

const NOW: UnixMillis = 1_800_000_000_000;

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

fn pod(namespace: &str, name: &str) -> Value {
    json!({
        "kind": "Pod",
        "metadata": {
            "namespace": namespace, "name": name, "creationTimestamp": "2026-11-01T00:00:00Z",
            "uid": "11111111-2222-3333-4444-555555555555", "labels": {"app": name},
        },
        "spec": {"nodeName": "node-a", "containers": [{"name": "main"}]},
        "status": {"phase": "Running", "podIP": "10.0.0.1", "hostIP": "192.168.0.1"},
    })
}

fn end(namespace: &str, name: &str) -> Option<TalkEnd> {
    Some(TalkEnd::Object {
        key: ObjectKey::namespaced(Kind::Pod, namespace, name),
    })
}

/// `web` of `shop` to `api` of `payments`.
fn between() -> Command {
    Command::AskTalk {
        query: TalkQuery::Between {
            from: end("shop", "web"),
            to: end("payments", "api"),
            port: None,
        },
    }
}

fn around(namespace: &str, name: &str) -> Command {
    Command::AskTalk {
        query: TalkQuery::Around {
            who: end(namespace, name),
        },
    }
}

/// `payments` lets nobody in.
fn server() -> FakeApiServer {
    let server = FakeApiServer::new();
    let closed = json!({
        "metadata": {"namespace": "payments", "name": "closed"},
        "spec": {"podSelector": {}, "policyTypes": ["Ingress"]},
    });
    for (namespace, pod_name, policies) in
        [("shop", "web", vec![]), ("payments", "api", vec![closed])]
    {
        let list = json!({"kind": "List", "metadata": {}, "items": policies});
        let own = json!({"kind": "Namespace", "metadata": {"name": namespace}});
        let policies = "/apis/networking.k8s.io/v1/namespaces";
        for (path, body) in [
            (format!("{policies}/{namespace}/networkpolicies"), list),
            (format!("/api/v1/namespaces/{namespace}"), own),
            (
                format!("/api/v1/namespaces/{namespace}/pods/{pod_name}"),
                pod(namespace, pod_name),
            ),
        ] {
            server.always(
                RouteMatch::get(&path),
                FakeResponse::json(200, &body.to_string()),
            );
        }
    }
    server
}

struct Bench {
    host: TalkHost,
    kinds: KindHost,
    state: State,
    server: FakeApiServer,
    now: UnixMillis,
}

impl Bench {
    fn new() -> Self {
        let mut state = State::default();
        let mut interner = Interner::default();
        for pod in [pod("shop", "web"), pod("payments", "api")] {
            let pod = kd_core::decode_pod::decode_pod(&pod.to_string(), &mut interner);
            state.upsert_pod(pod.expect("a Pod"));
        }
        let everywhere = Scope {
            kind: Kind::Pod,
            namespace: None,
        };
        state.set_freshness(everywhere, Freshness::Live);
        Bench {
            host: TalkHost::new(),
            kinds: kinds(Some(NOW)),
            state,
            server: server(),
            now: NOW,
        }
    }

    fn tick(&mut self, connected: bool) -> Option<TalkTask> {
        let sees = Sees {
            state: &self.state,
            kinds: &self.kinds,
        };
        self.host.tick(connected, sees, self.now)
    }

    fn holds(&self) -> bool {
        self.host.holds(Sees {
            state: &self.state,
            kinds: &self.kinds,
        })
    }

    fn send(&mut self, command: &Command) -> Option<TalkTask> {
        assert_eq!(self.host.handle(command, false, self.now), None);
        self.tick(true)
    }

    /// Runs `task`; the one that comes next, if any.
    fn run(&mut self, task: TalkTask) -> Option<TalkTask> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let (id, facts) = match task {
            TalkTask::Read { id, wanted, others } => {
                (id, runtime.block_on(read(&self.server, &wanted, &others)))
            }
            TalkTask::ReadPods { id, pods } => {
                (id, runtime.block_on(read_pods(&self.server, &pods)))
            }
            TalkTask::Cancel => panic!("nothing to run"),
        };
        self.host.apply(TalkInput { id, facts });
        self.tick(true)
    }

    /// Runs `task` without a network.
    fn cut(&mut self, task: &TalkTask) {
        let away = FakeApiServer::new();
        let none = TransportError::Unreachable {
            server: "https://cluster.test".to_string(),
            reason: "no route".to_string(),
        };
        for request in [
            "/apis/networking.k8s.io/v1/namespaces/shop/networkpolicies",
            "/apis/networking.k8s.io/v1/namespaces/payments/networkpolicies",
            "/api/v1/namespaces/shop",
            "/api/v1/namespaces/payments",
            "/api/v1/namespaces/shop/pods/web",
            "/api/v1/namespaces/payments/pods/api",
        ] {
            away.always(RouteMatch::get(request), FakeResponse::fail(none.clone()));
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let (id, facts) = match task {
            TalkTask::Read { id, wanted, others } => {
                (*id, runtime.block_on(read(&away, wanted, others)))
            }
            TalkTask::ReadPods { id, pods } => (*id, runtime.block_on(read_pods(&away, pods))),
            TalkTask::Cancel => panic!("nothing to run"),
        };
        let sees = Sees {
            state: &self.state,
            kinds: &self.kinds,
        };
        assert!(self.host.cut(TalkInput { id, facts }, sees));
    }

    /// Runs `task` and those after it; how many there were.
    fn run_all(&mut self, task: Option<TalkTask>) -> usize {
        let mut next = task;
        let mut ran = 0;
        while let Some(task) = next {
            next = self.run(task);
            ran += 1;
            assert!(ran < 10, "it never ends");
        }
        ran
    }

    /// The last report sent, if any.
    fn report(&mut self) -> Option<TalkReport> {
        let sink = Sink(RefCell::new(Vec::new()));
        self.host.flush(Generation::default(), &sink);
        match sink.0.take().as_slice() {
            [] => None,
            [Event::TalkUpdated { report }] => Some((**report).clone()),
            other => panic!("{other:?}"),
        }
    }
}

fn kinds(discovered_at: Option<UnixMillis>) -> KindHost {
    let list = KindList {
        kinds: builtin_kinds(),
        discovered_at,
        failure: None,
        namespaces: None,
    };
    KindHost::new(&EngineChannels::new(8), list, true)
}

fn passes(report: &TalkReport) -> TalkPass {
    match &report.answer {
        Some(TalkAnswer::Between(between)) => between.passes,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_question_reads_the_policies_then_the_pods_and_once() {
    let mut bench = Bench::new();
    assert_eq!(bench.tick(true), None);
    assert_eq!(bench.report(), None);
    assert_eq!(bench.send(&Command::RefreshTalk), None);
    assert!(bench.server.requests().is_empty());

    let task = bench.send(&between());
    let waiting = bench.report().expect("a report");
    assert!(waiting.reading && waiting.answer.is_none() && waiting.read_at.is_none());
    assert_eq!(waiting.choices.len(), 2);
    assert!(matches!(task, Some(TalkTask::Read { .. })));
    assert_eq!(bench.run_all(task), 2);
    let read = bench.report().expect("a report");
    assert!(!read.reading);
    assert_eq!(
        (passes(&read), read.read_at),
        (TalkPass::Nothing, Some(NOW))
    );
    let asked = bench.server.requests().len();
    assert_eq!(asked, 6);

    // Around one of the two: what was read answers at once.
    assert_eq!(bench.send(&around("payments", "api")), None);
    let report = bench.report().expect("a report");
    assert!(matches!(report.answer, Some(TalkAnswer::Around(_))));
    assert_eq!(bench.server.requests().len(), asked);
    // Nothing is said twice.
    assert_eq!(bench.tick(true), None);
    assert_eq!(bench.report(), None);
}

#[test]
fn another_end_reads_only_what_misses() {
    let mut bench = Bench::new();
    let task = bench.send(&around("shop", "web"));
    assert_eq!(bench.run_all(task), 2);
    assert_eq!(bench.server.requests().len(), 3);
    bench.report();
    bench.now += 1_000;
    let task = bench.send(&between());
    // Not the answer to the question before.
    let waiting = bench.report().expect("a report");
    assert!(waiting.reading && waiting.answer.is_none());
    assert_eq!(bench.run_all(task), 2);
    assert_eq!(bench.server.requests().len(), 6);
    // It is as old as its oldest part.
    assert_eq!(bench.report().expect("a report").read_at, Some(NOW));
}

#[test]
fn refresh_reads_again_and_answers_meanwhile() {
    let mut bench = Bench::new();
    let task = bench.send(&between());
    bench.run_all(task);
    bench.report();

    bench.now += FRESH_MS - 1;
    assert_eq!(bench.send(&between()), None);
    bench.report();
    bench.now += 1;
    let task = bench.send(&between());
    let report = bench.report().expect("a report");
    assert!(report.reading);
    assert_eq!(
        (passes(&report), report.read_at),
        (TalkPass::Nothing, Some(NOW))
    );
    bench.run_all(task);
    let report = bench.report().expect("a report");
    assert_eq!(report.read_at, Some(bench.now));

    bench.now += 1;
    let task = bench.send(&Command::RefreshTalk);
    assert!(task.is_some());
    // One at a time.
    assert_eq!(bench.send(&Command::RefreshTalk), None);
    assert_eq!(bench.run_all(task), 2);
    assert_eq!(bench.report().expect("a report").read_at, Some(bench.now));
}

#[test]
fn offline_an_answer_stays_with_its_time_and_a_new_question_is_asked() {
    let mut bench = Bench::new();
    let task = bench.send(&between());
    bench.run_all(task);
    bench.report();
    assert!(!bench.holds(), "nothing is due");

    bench.now += 60_000;
    assert_eq!(
        bench.host.handle(&Command::RefreshTalk, false, bench.now),
        None
    );
    assert!(bench.holds());
    assert_eq!(bench.tick(false), None);
    let report = bench.report().expect("a report");
    assert_eq!((report.reading, report.read_at), (false, Some(NOW)));
    assert_eq!(passes(&report), TalkPass::Nothing);

    let task = bench.tick(true);
    assert!(bench.report().expect("a report").reading);
    bench.run_all(task);
    let report = bench.report().expect("a report");
    assert_eq!(report.read_at, Some(bench.now));

    // What it needs was never read: asking replaces nothing.
    let elsewhere = around("web", "front");
    assert_eq!(bench.host.handle(&elsewhere, false, bench.now), None);
    assert!(!bench.holds());
}

#[test]
fn closing_the_page_stops_the_reading() {
    let mut bench = Bench::new();
    let Some(TalkTask::Read { id, .. }) = bench.send(&between()) else {
        panic!("a reading");
    };
    // Whatever its context: it only stops.
    let left = bench.host.handle(&Command::LeaveTalk, true, NOW);
    assert_eq!(left, Some(TalkTask::Cancel));
    bench.host.apply(TalkInput {
        id,
        facts: TalkFacts::default(),
    });
    assert_eq!(bench.tick(true), None);
    assert_eq!(bench.report(), None);
    // A question of another context asks nothing.
    assert_eq!(bench.host.handle(&between(), true, NOW), None);
    assert_eq!(bench.tick(true), None);
    assert!(!bench.host.is_open());
}

#[test]
fn it_waits_for_the_connection_and_for_the_pods() {
    let mut bench = Bench::new();
    let state = std::mem::take(&mut bench.state);
    assert_eq!(bench.host.handle(&between(), false, NOW), None);
    assert_eq!(bench.tick(false), None);
    let report = bench.report().expect("a report");
    assert!(report.reading && report.choices.is_empty());

    let task = bench.tick(true);
    assert!(task.is_some());
    // The session ends: the reading never answers, and starts again.
    bench.host.session_ended();
    assert_eq!(bench.tick(false), None);
    let task = bench.tick(true);
    assert!(task.is_some());
    bench.run_all(task);
    bench.report();
    // The Pods come: the answer is worked out again.
    bench.state = state;
    let task = bench.tick(true);
    assert!(matches!(task, Some(TalkTask::ReadPods { .. })));
    bench.run_all(task);
    let report = bench.report().expect("a report");
    assert_eq!(
        (passes(&report), report.choices.len()),
        (TalkPass::Nothing, 2)
    );
}

#[test]
fn the_kinds_of_the_cluster_are_read_once_known() {
    let mut bench = Bench::new();
    bench.kinds = kinds(None);
    let task = bench.send(&between());
    bench.run_all(task);
    assert!(bench.report().expect("a report").kinds_unknown);
    bench.kinds = kinds(Some(NOW));
    let task = bench.send(&between());
    assert!(matches!(task, Some(TalkTask::Read { .. })));
    bench.run_all(task);
    assert!(!bench.report().expect("a report").kinds_unknown);
}

#[test]
fn an_address_alone_reads_nothing() {
    let mut bench = Bench::new();
    let query = TalkQuery::Between {
        from: Some(TalkEnd::Address {
            address: [203, 0, 113, 7].into(),
        }),
        to: None,
        port: None,
    };
    assert_eq!(bench.send(&Command::AskTalk { query }), None);
    let report = bench.report().expect("a report");
    assert!(!report.reading && report.answer.is_none() && report.read_at.is_none());
    assert!(bench.server.requests().is_empty());
}

#[test]
fn a_pod_that_goes_away_does_not_read_for_ever() {
    let mut bench = Bench::new();
    let mut task = bench.send(&between());
    let mut ran = 0;
    while let Some(next) = task {
        ran += 1;
        // Another Pod takes its place each time.
        let mut interner = Interner::default();
        bench.state = State::default();
        for pod in [pod("shop", "web"), pod("payments", "api")] {
            let mut pod = pod;
            pod["metadata"]["ownerReferences"] = json!([{
                "kind": "ReplicaSet", "name": "web-7d9f8b6c5d", "controller": true,
                "uid": "11111111-2222-3333-4444-555555555555",
            }]);
            pod["metadata"]["name"] = json!(format!("web-7d9f8b6c5d-{ran}"));
            let pod = kd_core::decode_pod::decode_pod(&pod.to_string(), &mut interner);
            bench.state.upsert_pod(pod.expect("a Pod"));
        }
        let kind = Kind::Resource(ResourceId::of("apps", "deployments"));
        let web = |namespace: &str| {
            Some(TalkEnd::Object {
                key: ObjectKey::namespaced(kind, namespace, "web"),
            })
        };
        bench.host.query = Some(TalkQuery::Between {
            from: web("shop"),
            to: web("payments"),
            port: None,
        });
        task = bench.run(next);
        assert!(ran <= READINGS, "it never ends");
    }
    assert!(!bench.report().expect("a report").reading);
}

/// Without the right to list the Pods of the cluster, the app follows its namespaces one by one.
#[test]
fn the_pods_of_another_namespace_change_the_answer_when_they_come() {
    let mut bench = Bench::new();
    let mut pods = std::mem::take(&mut bench.state).pods;
    let api = pods.remove(&ObjectKey::namespaced(Kind::Pod, "payments", "api"));
    let lists = |bench: &mut Bench, namespace: &str, pod: Option<kd_core::model::Pod>| {
        bench.state.upsert_pod(pod.expect("a Pod"));
        let scope = Scope {
            kind: Kind::Pod,
            namespace: Some(namespace.to_string()),
        };
        bench.state.set_freshness(scope, Freshness::Live);
    };
    lists(&mut bench, "shop", pods.into_values().next());
    let task = bench.send(&between());
    bench.run_all(task);
    let report = bench.report().expect("a report");
    let Some(TalkAnswer::Between(answer)) = &report.answer else {
        panic!("{report:?}");
    };
    let read = ChainRead::Loading;
    assert_eq!(answer.to.state, SideState::Unread { read });

    lists(&mut bench, "payments", api);
    let task = bench.tick(true);
    assert!(matches!(task, Some(TalkTask::ReadPods { .. })), "{task:?}");
    bench.run_all(task);
    assert_eq!(
        passes(&bench.report().expect("a report")),
        TalkPass::Nothing
    );
}

#[test]
fn a_reading_that_the_network_cuts_leaves_the_answer_on_the_page() {
    let mut bench = Bench::new();
    let task = bench.send(&between());
    bench.run_all(task);
    bench.report();
    bench.now += 60_000;
    let task = bench.send(&Command::RefreshTalk);
    // Whatever part was cut.
    let task = bench.run(task.expect("a reading"));
    bench.cut(&task.expect("the Pods"));
    assert!(bench.holds());
    assert_eq!(bench.tick(false), None);
    let kept = bench.report().expect("a report");
    assert_eq!((kept.read_at, kept.reading), (Some(NOW), false));
    assert_eq!(passes(&kept), TalkPass::Nothing);
    // Hours later, the part that was read is as old as the rest.
    bench.now += 3 * 3_600_000;
    let task = bench.tick(true);
    assert!(matches!(task, Some(TalkTask::Read { .. })), "{task:?}");
    bench.run_all(task);
    let read = bench.report().expect("a report");
    assert_eq!((read.read_at, read.reading), (Some(bench.now), false));

    // So it is when the watches say first that the network is away.
    let task = bench.send(&Command::RefreshTalk);
    let task = bench.run(task.expect("a reading"));
    assert!(matches!(task, Some(TalkTask::ReadPods { .. })), "{task:?}");
    bench.host.session_ended();
    let task = bench.tick(true);
    assert!(matches!(task, Some(TalkTask::Read { .. })), "{task:?}");
}

#[test]
fn a_first_reading_that_the_network_cuts_says_why_and_is_read_again() {
    let mut bench = Bench::new();
    let mut task = bench.send(&between());
    let mut ran = 0;
    while let Some(asked) = task {
        bench.cut(&asked);
        // Nothing answers the question yet: it goes on until something does.
        task = (!bench.holds()).then(|| bench.tick(true)).flatten();
        ran += 1;
        assert!(ran < 5, "it never ends");
    }
    bench.tick(false);
    let said = bench.report().expect("a report");
    assert!(!said.reading && !said.gaps.is_empty(), "{said:?}");
    assert!(said.nothing_read, "the page was only tried");
    assert!(bench.holds(), "or it would be read again and again");
    assert_eq!(bench.tick(false), None);
    let task = bench.tick(true);
    assert!(task.is_some(), "the network is back");
    bench.run_all(task);
    let read = bench.report().expect("a report");
    assert_eq!((passes(&read), read.gaps.len()), (TalkPass::Nothing, 0));
    assert!(!read.nothing_read);
}
