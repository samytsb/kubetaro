//! What the dialog is told, without a thread and without a cluster.

use std::cell::RefCell;

use kd_api::incident::{IncidentLine, IncidentObject};
use kd_api::{Kind, ObjectKey};
use kd_core::decode_pod::decode_pod;
use kd_core::model::Interner;
use serde_json::json;

use super::*;

struct Sink(RefCell<Vec<IncidentFacts>>);

impl EventSink for Sink {
    fn waiting(&self) -> usize {
        0
    }

    fn try_send(&self, message: EventMessage) -> Option<EventMessage> {
        if let Event::IncidentUpdated { facts } = message.body {
            self.0.borrow_mut().push(*facts);
        }
        None
    }
}

/// What `host` has to say, if anything.
fn told(host: &mut IncidentHost) -> Option<IncidentFacts> {
    let sink = Sink(RefCell::new(Vec::new()));
    host.flush(Generation::default(), &sink);
    sink.0.into_inner().pop()
}

/// A state with one Pod that crashes.
fn state() -> State {
    let pod = json!({
        "metadata": {
            "name": "api-0", "namespace": "shop",
            "uid": "8b3e0c4a-5d6f-4a71-8c1d-2e3f4a5b6c7d",
            "creationTimestamp": "2026-11-13T18:00:00Z",
        },
        "spec": {"containers": [{"name": "app"}]},
        "status": {"phase": "Running", "containerStatuses": [{
            "name": "app", "ready": false, "restartCount": 3,
            "state": {"waiting": {"reason": "CrashLoopBackOff"}},
            "lastState": {"terminated": {
                "exitCode": 1, "reason": "Error", "finishedAt": "2026-11-13T18:10:00Z",
            }},
        }]},
    });
    let mut state = State::default();
    let pod = decode_pod(&pod.to_string(), &mut Interner::new()).expect("a Pod");
    state.pods.insert(pod.meta.key(Kind::Pod), pod);
    state
}

fn ask(id: u64, name: &str) -> IncidentRequest {
    IncidentRequest::Ask {
        id,
        objects: vec![IncidentObject {
            key: ObjectKey::namespaced(Kind::Pod, "shop", name),
            kind: "Pod".to_string(),
        }],
        since: None,
        until: None,
    }
}

fn wrote(text: &str) -> IncidentLog {
    IncidentLog::Read {
        previous: true,
        lines: vec![IncidentLine {
            at: None,
            text: text.to_string(),
            hidden: 0,
        }],
        more: false,
    }
}

/// The number of the read a task starts.
fn read_id(task: Option<IncidentTask>) -> u64 {
    match task {
        Some(IncidentTask::Read { id, .. }) => id,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_dialog_is_answered_at_once_then_with_the_log() {
    let (mut host, state) = (IncidentHost::new(), state());
    let id = read_id(host.handle(&ask(7, "api-0"), false, true, &state));
    let first = told(&mut host).expect("what the app holds");
    assert_eq!((first.id, first.log), (7, IncidentLog::Reading));
    assert_eq!(told(&mut host), None);
    let log = wrote("out of memory");
    host.apply(IncidentInput {
        id,
        log: log.clone(),
    });
    let facts = told(&mut host).expect("the log");
    assert_eq!((facts.id, facts.log), (7, log));
    assert_eq!(
        facts.container.map(|own| own.pod.name).as_deref(),
        Some("api-0")
    );
}

#[test]
fn a_dialog_that_closed_or_changed_gets_nothing_of_the_read_before() {
    let (mut host, state) = (IncidentHost::new(), state());
    let first = read_id(host.handle(&ask(1, "api-0"), false, true, &state));
    let second = read_id(host.handle(&ask(2, "api-0"), false, true, &state));
    told(&mut host);
    host.apply(IncidentInput {
        id: first,
        log: wrote("old"),
    });
    assert_eq!(told(&mut host), None);
    let leave = IncidentRequest::Leave;
    // Whatever its context: it stops something.
    assert_eq!(
        host.handle(&leave, true, true, &state),
        Some(IncidentTask::Cancel)
    );
    host.apply(IncidentInput {
        id: second,
        log: wrote("late"),
    });
    assert_eq!(told(&mut host), None);
    assert_eq!(host.handle(&leave, false, true, &state), None);
    // A question of the context before asks for nothing.
    assert_eq!(host.handle(&ask(3, "api-0"), true, true, &state), None);
    assert_eq!(told(&mut host), None);
}

#[test]
fn a_dialog_never_waits_for_a_connection() {
    let (mut host, state) = (IncidentHost::new(), state());
    assert_eq!(host.handle(&ask(1, "api-0"), false, false, &state), None);
    assert_eq!(told(&mut host).map(|facts| facts.log), Some(unreachable()));
    host.handle(&ask(2, "api-0"), false, true, &state);
    told(&mut host);
    host.session_ended();
    assert_eq!(told(&mut host).map(|facts| facts.log), Some(unreachable()));
    host.session_ended();
    assert_eq!(told(&mut host), None);
}

#[test]
fn an_object_the_app_does_not_hold_reads_nothing() {
    let (mut host, state) = (IncidentHost::new(), state());
    assert_eq!(host.handle(&ask(1, "gone"), false, true, &state), None);
    let facts = told(&mut host).expect("an answer");
    assert_eq!(
        (facts.log, facts.container),
        (IncidentLog::NoContainer, None)
    );
}

#[test]
fn what_looks_like_a_secret_is_hidden_and_counted() {
    let hidden = hide("password=hunter2 for shop\nBearer abcdefghijklmnop");
    assert_eq!(hidden.count, 2);
    assert!(
        !hidden.text.contains("hunter2") && !hidden.text.contains("abcdefgh"),
        "{hidden:?}"
    );
    let name = "checkout/checkout-api-5b7d9f-k2x9p";
    assert_eq!(
        hide(name),
        Hidden {
            text: name.to_string(),
            count: 0
        }
    );
}
