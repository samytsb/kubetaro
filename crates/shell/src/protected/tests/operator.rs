//! The popups of the requests an operator carries out: the option that changes them, the
//! read that fills the one of a sync, and what each confirmation sends.

use kd_api::protected::{SyncFacts, SyncSource};

use super::*;

const UID: &str = "0b7c1d4e-0000-4000-8000-0000000000a1";

fn application() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(kd_api::resources::ResourceId::of(
            "argoproj.io",
            "applications",
        )),
        "argocd",
        "shop",
    )
}

fn target() -> WriteTarget {
    WriteTarget {
        group: "argoproj.io".to_string(),
        version: "v1alpha1".to_string(),
        plural: "applications".to_string(),
        namespace: Some("argocd".to_string()),
        name: "shop".to_string(),
        kind_name: "Application".to_string(),
        uid: UID.to_string(),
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

fn facts() -> SyncFacts {
    SyncFacts {
        sources: vec![SyncSource {
            repository: "https://git.example.com/shop.git".to_string(),
            target: Some("main".to_string()),
            compared: Some("4f1c2a4".to_string()),
        }],
        prunable: vec!["ConfigMap shop/old".to_string()],
        more: 0,
    }
}

fn sync() -> ProtectedAction {
    ProtectedAction::Sync {
        object: application(),
        prune: false,
    }
}

/// The one popup of `events`.
fn popup(events: &[Event]) -> &ConfirmationRequest {
    match events {
        [Event::ConfirmationRequired { request }] => request,
        other => panic!("{other:?}"),
    }
}

/// A host whose popup of a sync is open: its number, and the number of the read.
fn reading(host: &mut ProtectedHost, gate: &Gate<'_>) -> (u64, u64) {
    let tasks = host.handle(&Command::RequestProtectedAction { action: sync() }, gate);
    let [
        ProtectedTask::ReadFacts {
            id, target: read, ..
        },
    ] = tasks.as_slice()
    else {
        panic!("{tasks:?}");
    };
    assert_eq!(*read, target());
    let events = sent(host);
    let shown = popup(&events);
    assert_eq!(
        shown.write.as_ref().and_then(|facts| facts.sync.clone()),
        None
    );
    (shown.request, *id)
}

fn change(host: &mut ProtectedHost, request: u64, on: bool, gate: &Gate<'_>) -> Vec<Event> {
    let command = Command::ChangeProtectedOption { request, on };
    assert!(is_protected_command(&command) && !is_protected_stop_command(&command));
    assert!(host.handle(&command, gate).is_empty(), "nothing is sent");
    sent(host)
}

#[test]
fn a_sync_is_confirmed_only_once_its_popup_says_what_it_deploys() {
    let identity = confirmed();
    let resolved = Ok(target());
    let asking = Gate {
        write: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let gate = live(&identity, CONTEXT);

    // Confirmed before the Application is read: refused, nothing is sent.
    let mut host = ProtectedHost::new();
    let (first, _) = reading(&mut host, &asking);
    let tasks = host.handle(&Command::ConfirmProtectedAction { request: first }, &gate);
    assert!(tasks.is_empty());
    assert_eq!(
        unavailable_code(&sent(&mut host)),
        Some(Code::ProtectedRequestStale)
    );

    // Read: the popup comes again, with a new number.
    let mut host = ProtectedHost::new();
    let (first, id) = reading(&mut host, &asking);
    host.apply(ProtectedInput::FactsRead {
        id,
        result: Ok(ReadFacts::Sync(facts())),
    });
    let events = sent(&mut host);
    let read = popup(&events).clone();
    assert_ne!(read.request, first);
    assert_eq!(read.action, sync());
    assert_eq!(
        read.write.as_ref().and_then(|facts| facts.sync.clone()),
        Some(facts())
    );
    // The first number no longer confirms anything.
    let old = host.handle(&Command::ConfirmProtectedAction { request: first }, &gate);
    assert!(old.is_empty());
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::ConfirmationRejected { .. }]
    ));

    // The prune: the same popup, its facts too.
    let events = change(&mut host, read.request, true, &gate);
    let pruned = popup(&events).clone();
    assert_ne!(pruned.request, read.request);
    assert_eq!(pruned.action, sync().with_option(true));
    assert_eq!(pruned.write, read.write);
    let tasks = host.handle(
        &Command::ConfirmProtectedAction {
            request: pruned.request,
        },
        &gate,
    );
    let [ProtectedTask::Write { id, action, target }] = tasks.as_slice() else {
        panic!("{tasks:?}");
    };
    assert_eq!(*action, sync().with_option(true));
    assert_eq!(target.sync, Some(facts()));
    host.apply(ProtectedInput::Write {
        id: *id,
        result: EditResult::Failed {
            code: Code::WriteNoAnswer,
            params: Params::new(),
            causes: Vec::new(),
        },
    });
    let events = sent(&mut host);
    let [Event::WriteFailed { params, .. }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(params.get(param::NAME).map(String::as_str), Some("shop"));
}

#[test]
fn the_option_can_change_while_the_application_is_read() {
    let identity = confirmed();
    let resolved = Ok(target());
    let asking = Gate {
        write: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let gate = live(&identity, CONTEXT);
    let mut host = ProtectedHost::new();
    let (first, id) = reading(&mut host, &asking);
    let events = change(&mut host, first, true, &gate);
    let pruned = popup(&events).request;
    host.apply(ProtectedInput::FactsRead {
        id,
        result: Ok(ReadFacts::Sync(facts())),
    });
    let events = sent(&mut host);
    let read = popup(&events);
    assert_ne!(read.request, pruned);
    assert_eq!(read.action, sync().with_option(true));
    // A number that is not the pending one changes nothing.
    let events = change(&mut host, first, false, &gate);
    assert!(matches!(
        events.as_slice(),
        [Event::ConfirmationRejected {
            code: Code::ProtectedRequestStale,
            ..
        }]
    ));
}

#[test]
fn a_read_that_fails_closes_the_popup_and_a_late_one_opens_nothing() {
    let identity = confirmed();
    let resolved = Ok(target());
    let asking = Gate {
        write: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let gate = live(&identity, CONTEXT);
    let mut host = ProtectedHost::new();
    let (first, id) = reading(&mut host, &asking);
    host.apply(ProtectedInput::FactsRead {
        id,
        result: Err((Code::WriteSyncRunning, Params::new())),
    });
    assert_eq!(
        unavailable_code(&sent(&mut host)),
        Some(Code::WriteSyncRunning)
    );
    assert!(host.pending().is_none());
    let tasks = host.handle(&Command::ConfirmProtectedAction { request: first }, &gate);
    assert!(tasks.is_empty());
    sent(&mut host);

    // Closed, or replaced by another popup: the answer opens nothing.
    let (_, id) = reading(&mut host, &asking);
    host.handle(&Command::CancelProtectedAction, &gate);
    host.apply(ProtectedInput::FactsRead {
        id,
        result: Ok(ReadFacts::Sync(facts())),
    });
    assert!(sent(&mut host).is_empty());
    let (_, id) = reading(&mut host, &asking);
    request(&mut host, exec_action(), &gate);
    host.apply(ProtectedInput::FactsRead {
        id,
        result: Ok(ReadFacts::Sync(facts())),
    });
    assert!(sent(&mut host).is_empty());
    assert_eq!(
        host.pending().map(|pending| pending.action.clone()),
        Some(exec_action())
    );
}

#[test]
fn a_hard_refresh_is_chosen_in_the_popup_and_other_actions_have_no_option() {
    let identity = confirmed();
    let resolved = Ok(target());
    let asking = Gate {
        write: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let gate = live(&identity, CONTEXT);
    let refresh = ProtectedAction::Refresh {
        object: application(),
        hard: false,
    };
    let mut host = ProtectedHost::new();
    let events = request(&mut host, refresh.clone(), &asking);
    let soft = popup(&events).request;
    let events = change(&mut host, soft, true, &gate);
    let hard = popup(&events).clone();
    assert_eq!(hard.action, refresh.with_option(true));
    let tasks = host.handle(
        &Command::ConfirmProtectedAction {
            request: hard.request,
        },
        &gate,
    );
    assert!(matches!(
        tasks.as_slice(),
        [ProtectedTask::Write {
            action: ProtectedAction::Refresh { hard: true, .. },
            ..
        }]
    ));

    // The popup of an exec has none: it stays as it is.
    let events = request(&mut host, exec_action(), &gate);
    let exec = popup(&events).request;
    let events = change(&mut host, exec, true, &gate);
    assert!(matches!(
        events.as_slice(),
        [Event::ConfirmationRejected { .. }]
    ));
    assert!(host.pending().is_some());
}
