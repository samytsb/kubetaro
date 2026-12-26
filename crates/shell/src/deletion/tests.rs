//! When what keeps an object is read, without a thread and without a cluster: the answers
//! come from a fake API server, read here and now.

use std::cell::RefCell;

use kd_api::Kind;
use kd_api::deletion::STUCK_AFTER_MS;
use kd_api::resources::{KindCategory, ResourceId};
use kd_core::deletion::read;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::json;

use super::*;

/// 2026-12-26T10:00:00Z, when the object had to go.
const DUE: UnixMillis = 1_798_279_200_000;
const PATH: &str = "/apis/example.com/v1/namespaces/shop/widgets/blue";

fn blue() -> ObjectKey {
    let id = ResourceId::of("example.com", "widgets");
    ObjectKey::namespaced(Kind::Resource(id), "shop", "blue")
}

fn widgets() -> ResourceKind {
    let id = ResourceId::of("example.com", "widgets");
    ResourceKind {
        id,
        kind: Kind::Resource(id),
        name: "Widget".to_string(),
        group: "example.com".to_string(),
        version: "v1".to_string(),
        plural: "widgets".to_string(),
        namespaced: true,
        can_list: true,
        can_watch: true,
        category: KindCategory::Custom,
        dedicated_page: false,
    }
}

fn deleting() -> Seen {
    Seen {
        deleting: true,
        kind: Some(widgets()),
        warning: None,
    }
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

/// What was said since the last call, each about [`blue`].
fn said(host: &mut DeletionHost) -> Vec<&'static str> {
    let sink = Sink(RefCell::new(Vec::new()));
    host.flush(Generation::default(), &sink);
    sink.0
        .take()
        .into_iter()
        .map(|event| match event {
            Event::DeletionUpdated { object, state } => {
                assert_eq!(object, blue());
                match state {
                    DeletionState::Reading => "reading",
                    DeletionState::Gone => "gone",
                    DeletionState::Unread { .. } => "unread",
                    DeletionState::Read { deletion } if deletion.stuck => "stuck",
                    DeletionState::Read { .. } => "waits",
                }
            }
            other => panic!("{other:?}"),
        })
        .collect()
}

fn cluster(response: FakeResponse) -> FakeApiServer {
    let server = FakeApiServer::new();
    server.always(RouteMatch::get(PATH), response);
    server
}

/// The object `blue`, that a finalizer keeps.
fn kept() -> FakeResponse {
    let object = json!({"kind": "Widget", "metadata": {"name": "blue", "namespace": "shop",
        "uid": "0b7c1d4e-0000-4000-8000-0000000000a1", "resourceVersion": "7",
        "deletionTimestamp": "2026-12-26T10:00:00Z", "deletionGracePeriodSeconds": 0,
        "finalizers": ["example.com/cleanup"]}});
    FakeResponse::json(200, &object.to_string())
}

/// One host with the detail of [`blue`] open, and its cluster.
struct Desk {
    host: DeletionHost,
    server: FakeApiServer,
    state: State,
}

impl Desk {
    fn new(response: FakeResponse) -> Desk {
        let mut host = DeletionHost::new();
        assert_eq!(host.navigated(Some(&blue())), None);
        Desk {
            host,
            server: cluster(response),
            state: State::new(),
        }
    }

    fn tick(&mut self, now: UnixMillis, seen: Seen) -> Option<DeletionTask> {
        let kinds = KindList::default();
        self.host.follow(now, true, &self.state, Some(seen), &kinds)
    }

    /// Runs the read due at `now` to its end; whether there was one.
    fn run(&mut self, now: UnixMillis, seen: Seen) -> bool {
        let Some(DeletionTask::Read {
            id,
            object,
            kind,
            kinds,
            refused,
        }) = self.tick(now, seen)
        else {
            return false;
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("a runtime");
        let outcome = runtime.block_on(read(&self.server, &object, &kind, &kinds, &refused));
        self.host
            .apply(DeletionInput { id, outcome }, &self.state, now);
        true
    }
}

#[test]
fn an_object_nobody_deletes_costs_no_request() {
    let mut desk = Desk::new(kept());
    for step in 0..10 {
        assert!(!desk.run(DUE + step * AGAIN_MS, Seen::default()));
    }
    assert!(said(&mut desk.host).is_empty());
    assert!(desk.server.requests().is_empty());
}

#[test]
fn it_is_read_when_its_deletion_is_seen_and_then_every_30_seconds() {
    let mut desk = Desk::new(kept());
    let now = DUE + STUCK_AFTER_MS - 5_000;
    assert!(desk.run(now, deleting()));
    assert_eq!(said(&mut desk.host), ["reading", "waits"]);
    assert!(!desk.host.can_remove(&blue(), "example.com/cleanup"));
    // Two minutes passed: said again without a request.
    assert!(!desk.run(now + 5_000, deleting()));
    assert_eq!(said(&mut desk.host), ["stuck"]);
    assert_eq!(desk.server.requests().len(), 1);
    assert!(desk.host.can_remove(&blue(), "example.com/cleanup"));
    assert!(!desk.host.can_remove(&blue(), "example.com/other"));
    assert_eq!(desk.host.dead_node(&blue()), None);
    // Nothing new: nothing is said.
    assert!(!desk.run(now + 10_000, deleting()));
    assert!(said(&mut desk.host).is_empty());
    assert!(desk.run(now + AGAIN_MS, deleting()));
    // A confirmed action: read again once the cluster settled.
    let acted = now + AGAIN_MS + 5_000;
    desk.host.acted(acted);
    assert!(!desk.run(acted, deleting()));
    assert!(desk.run(acted + SETTLE_MS, deleting()));
}

#[test]
fn an_object_that_went_is_not_read_again_until_a_new_one_is_deleted() {
    let gone = FakeResponse::kube_status(404, "NotFound", "not found");
    let mut desk = Desk::new(gone);
    assert!(desk.run(DUE, deleting()));
    assert_eq!(said(&mut desk.host), ["reading", "gone"]);
    // The detail still holds the object that went.
    assert!(!desk.run(DUE + 10 * AGAIN_MS, deleting()));
    assert!(said(&mut desk.host).is_empty());
    // A new one of its name, then its deletion.
    desk.server = cluster(kept());
    assert!(!desk.run(DUE + 11 * AGAIN_MS, Seen::default()));
    assert!(desk.run(DUE + 12 * AGAIN_MS, deleting()));
    assert_eq!(said(&mut desk.host), ["reading", "stuck"]);
}

#[test]
fn a_missing_right_is_asked_again_only_by_another_session() {
    let mut desk = Desk::new(FakeResponse::kube_status(403, "Forbidden", "no"));
    assert!(desk.run(DUE, deleting()));
    assert_eq!(said(&mut desk.host), ["reading", "unread"]);
    assert!(!desk.run(DUE + 10 * AGAIN_MS, deleting()));
    desk.host.session_ended();
    assert!(desk.run(DUE + 11 * AGAIN_MS, deleting()));
}

#[test]
fn another_detail_cancels_the_read_and_drops_its_answer() {
    let mut desk = Desk::new(kept());
    let task = desk.tick(DUE, deleting());
    let Some(DeletionTask::Read { id, .. }) = task else {
        panic!("{task:?}");
    };
    said(&mut desk.host);
    assert_eq!(desk.host.navigated(None), Some(DeletionTask::Cancel));
    let outcome = ReadOutcome::Gone;
    desk.host
        .apply(DeletionInput { id, outcome }, &desk.state, DUE);
    assert!(said(&mut desk.host).is_empty());
    // Offline, nothing is read.
    assert_eq!(desk.host.navigated(Some(&blue())), None);
    let kinds = KindList::default();
    let offline = desk
        .host
        .follow(DUE, false, &desk.state, Some(deleting()), &kinds);
    assert_eq!(offline, None);
}
