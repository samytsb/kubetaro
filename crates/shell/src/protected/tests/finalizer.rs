//! The popup of a finalizer taken away: confirmed only once it says what keeps the object
//! after it; and a forced delete is never a plain one.

use super::*;

fn action() -> ProtectedAction {
    ProtectedAction::RemoveFinalizer {
        object: pod(),
        finalizer: "example.com/cleanup".to_string(),
    }
}

fn target() -> WriteTarget {
    WriteTarget {
        group: String::new(),
        version: "v1".to_string(),
        plural: "pods".to_string(),
        namespace: Some("payments".to_string()),
        name: "api-0".to_string(),
        kind_name: "Pod".to_string(),
        uid: POD_UID.to_string(),
        replicas: None,
        job: None,
        sync: None,
        rollback: None,
        application: None,
        finalizer: None,
        rollout: None,
        policy: None,
        notes: Vec::new(),
    }
}

fn popup(events: &[Event]) -> ConfirmationRequest {
    match events {
        [Event::ConfirmationRequired { request }] => (**request).clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn it_is_confirmed_only_once_its_popup_says_what_stays() {
    let identity = confirmed();
    let resolved = Ok(target());
    let asking = Gate {
        write: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let gate = live(&identity, CONTEXT);
    let mut host = ProtectedHost::new();
    let ask = |host: &mut ProtectedHost| {
        let tasks = host.handle(
            &Command::RequestProtectedAction { action: action() },
            &asking,
        );
        let [ProtectedTask::ReadFacts { id, .. }] = tasks.as_slice() else {
            panic!("{tasks:?}");
        };
        (*id, popup(&sent(host)).request)
    };
    let (_, early) = ask(&mut host);
    assert!(confirm(&mut host, early, &gate).is_empty());
    assert_eq!(
        unavailable_code(&sent(&mut host)),
        Some(Code::ProtectedRequestStale)
    );

    let (id, _) = ask(&mut host);
    let facts = FinalizerFacts {
        finalizer: "example.com/cleanup".to_string(),
        known: None,
        others: 2,
    };
    host.apply(ProtectedInput::FactsRead {
        id,
        result: Ok(ReadFacts::Finalizer(facts.clone())),
    });
    let said = popup(&sent(&mut host));
    assert_eq!(
        said.write
            .as_ref()
            .and_then(|shown| shown.finalizer.as_ref()),
        Some(&facts)
    );
    let tasks = confirm(&mut host, said.request, &gate);
    let [ProtectedTask::Write { target, .. }] = tasks.as_slice() else {
        panic!("{tasks:?}");
    };
    assert_eq!(target.finalizer, Some(facts));

    // It went meanwhile: the popup closes, and says why.
    let (id, _) = ask(&mut host);
    host.apply(ProtectedInput::FactsRead {
        id,
        result: Err((Code::WriteFinalizerGone, Params::new())),
    });
    assert_eq!(
        unavailable_code(&sent(&mut host)),
        Some(Code::WriteFinalizerGone)
    );
    assert!(host.pending().is_none());
}

#[test]
fn a_forced_delete_sends_a_forced_target_only() {
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let forced = Ok(DeleteTarget {
        force: true,
        ..pod_target()
    });
    let asking = Gate {
        delete: Some(&forced),
        ..live(&identity, CONTEXT)
    };
    let mut host = ProtectedHost::new();
    request(
        &mut host,
        ProtectedAction::ForceDelete { object: pod() },
        &asking,
    );
    let pending = host.pending().cloned().expect("a popup");
    let plain = pod_target();
    assert!(!still_as_shown(&pending, Some(&plain), None, None, &gate));
    let tasks = confirm(&mut host, pending.request, &gate);
    let [ProtectedTask::Delete { target, .. }] = tasks.as_slice() else {
        panic!("{tasks:?}");
    };
    assert!(target.force);
}
