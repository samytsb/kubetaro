//! The protected host without threads: gates, confirmation (the button of the popup:
//! the pending request, still as shown, the gates again), exec and delete answers.

use std::cell::RefCell;

use kd_api::Kind;

use super::*;

fn secret() -> ObjectKey {
    ObjectKey::namespaced(Kind::Secret, "payments", "db")
}

fn pod() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "payments", "api-0")
}

fn exec_action() -> ProtectedAction {
    ProtectedAction::Exec {
        pod: pod(),
        container: "app".to_string(),
        shell: ExecShellChoice::Settings,
        language: "de".to_string(),
    }
}

/// The context of the host.
const CONTEXT: &str = "arn:aws:eks:eu-west-1:123456789012:cluster/payments";

/// Another context with the same cluster name, in another region.
const OTHER_CONTEXT: &str = "arn:aws:eks:us-east-1:123456789012:cluster/payments";

fn confirmed() -> IdentityStatus {
    IdentityStatus::Confirmed {
        user: "arn:aws:iam::123456789012:role/admin".to_string(),
        groups: Vec::new(),
    }
}

/// A live gate: connected, identity confirmed, kubectl found.
fn live<'a>(identity: &'a IdentityStatus, context: &'a str) -> Gate<'a> {
    Gate {
        connected: true,
        identity,
        context: Some(context),
        exec: ExecGate {
            kubectl_found: Some(true),
            path_source: Some("zsh -il (0.4 s)"),
            kubeconfig: &[],
            settings: None,
        },
        delete: None,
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

fn sent(host: &mut ProtectedHost) -> Vec<Event> {
    let sink = Sink(RefCell::new(Vec::new()));
    host.flush(Generation::default(), &sink);
    sink.0.take()
}

fn request(host: &mut ProtectedHost, action: ProtectedAction, gate: &Gate<'_>) -> Vec<Event> {
    let tasks = host.handle(&Command::RequestProtectedAction { action }, gate);
    assert!(tasks.is_empty());
    sent(host)
}

fn unavailable_code(events: &[Event]) -> Option<Code> {
    match events {
        [Event::ActionUnavailable { code, .. }] => Some(*code),
        _ => None,
    }
}

#[test]
fn an_unconfirmed_identity_refuses_both_actions_and_a_blind_confirm_is_stale() {
    let mut host = ProtectedHost::new();
    let identity = IdentityStatus::Unconfirmed;
    let gate = live(&identity, CONTEXT);
    for action in [exec_action(), delete_action()] {
        let events = request(&mut host, action, &gate);
        assert_eq!(
            unavailable_code(&events),
            Some(Code::ProtectedIdentityUnconfirmed)
        );
    }
    let tasks = host.handle(&Command::ConfirmProtectedAction { request: 1 }, &gate);
    assert!(tasks.is_empty());
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::ConfirmationRejected {
            code: Code::ProtectedRequestStale,
            ..
        }]
    ));
}

#[test]
fn gates_refuse_with_their_reason() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let unconfirmed = IdentityStatus::Unavailable;
    let secret = secret();

    // Identity not confirmed.
    let gate = live(&unconfirmed, CONTEXT);
    assert_eq!(
        unavailable_code(&request(&mut host, exec_action(), &gate)),
        Some(Code::ProtectedIdentityUnconfirmed)
    );
    // A delete needs the cluster.
    let mut offline = live(&identity, CONTEXT);
    offline.connected = false;
    assert_eq!(
        unavailable_code(&request(&mut host, delete_action(), &offline)),
        Some(Code::ProtectedOffline)
    );
    // kubectl missing: the command to copy comes with the reason.
    let mut no_kubectl = live(&identity, CONTEXT);
    no_kubectl.exec.kubectl_found = Some(false);
    let events = request(&mut host, exec_action(), &no_kubectl);
    let [Event::ActionUnavailable { code, params, .. }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(*code, Code::ExecKubectlNotFound);
    assert_eq!(
        params.get(param::COMMAND).map(String::as_str),
        Some(
            "kubectl --context=arn:aws:eks:eu-west-1:123456789012:cluster/payments \
             --namespace=payments exec -it api-0 -c app -- sh"
        )
    );
    assert_eq!(
        params.get(param::PATH).map(String::as_str),
        Some("zsh -il (0.4 s)")
    );
    // An exec on a Secret.
    let wrong = ProtectedAction::Exec {
        pod: secret.clone(),
        container: "app".to_string(),
        shell: ExecShellChoice::Sh,
        language: "en".to_string(),
    };
    let gate = live(&identity, CONTEXT);
    assert_eq!(
        unavailable_code(&request(&mut host, wrong, &gate)),
        Some(Code::ProtectedInvalidTarget)
    );
    assert!(host.pending().is_none());
}

#[test]
fn the_popup_recalls_the_action_and_its_button_runs_it_once() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let events = request(&mut host, exec_action(), &gate);
    let [Event::ConfirmationRequired { request }] = events.as_slice() else {
        panic!("{events:?}");
    };
    // The popup recalls the context, the namespace, the object, the action and the
    // identity; nothing to type.
    assert_eq!(request.context, CONTEXT);
    assert_eq!(request.namespace.as_deref(), Some("payments"));
    assert_eq!(request.object, pod());
    assert_eq!(request.action, exec_action());
    assert_eq!(request.identity, "arn:aws:iam::123456789012:role/admin");
    assert_eq!(request.delete, None);
    let id = request.request;

    // Another request number is stale, and the pending one stays.
    let tasks = host.handle(&Command::ConfirmProtectedAction { request: id + 7 }, &gate);
    assert!(tasks.is_empty());
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::ConfirmationRejected {
            code: Code::ProtectedRequestStale,
            ..
        }]
    ));
    assert!(host.pending().is_some());
    let tasks = host.handle(&Command::ConfirmProtectedAction { request: id }, &gate);
    let [
        ProtectedTask::Exec {
            id: exec_id,
            pod: target,
            container,
            language,
            ..
        },
    ] = tasks.as_slice()
    else {
        panic!("{tasks:?}");
    };
    assert_eq!(target, &pod());
    assert_eq!(container, "app");
    // The script speaks the language the UI asked in.
    assert_eq!(*language, Locale::De);
    assert!(host.pending().is_none());
    // The same confirmation again (a double click that got through): stale, nothing
    // runs twice.
    assert!(
        host.handle(&Command::ConfirmProtectedAction { request: id }, &gate)
            .is_empty()
    );
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::ConfirmationRejected {
            code: Code::ProtectedRequestStale,
            ..
        }]
    ));
    host.apply(ProtectedInput::Exec {
        id: *exec_id,
        outcome: ExecOutcome::Launched {
            terminal: "Terminal".to_string(),
        },
    });
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::ExecLaunched { terminal, .. }] if terminal == "Terminal"
    ));

    // Cancel drops the popup: its button then runs nothing.
    let events = self::request(&mut host, exec_action(), &gate);
    let [Event::ConfirmationRequired { request }] = events.as_slice() else {
        panic!("{events:?}");
    };
    let id = request.request;
    assert!(host.pending().is_some());
    host.handle(&Command::CancelProtectedAction, &gate);
    assert!(host.pending().is_none());
    assert!(
        host.handle(&Command::ConfirmProtectedAction { request: id }, &gate)
            .is_empty()
    );
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::ConfirmationRejected {
            code: Code::ProtectedRequestStale,
            ..
        }]
    ));
}

#[test]
fn an_unknown_or_missing_language_runs_the_exec_in_english() {
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    for (code, expected) in [
        ("", Locale::En),
        ("it", Locale::En),
        ("pt-BR", Locale::Pt),
        ("fr", Locale::Fr),
    ] {
        let mut host = ProtectedHost::new();
        let action = ProtectedAction::Exec {
            pod: pod(),
            container: "app".to_string(),
            shell: ExecShellChoice::Settings,
            language: code.to_string(),
        };
        let events = request(&mut host, action, &gate);
        let [Event::ConfirmationRequired { request }] = events.as_slice() else {
            panic!("{events:?}");
        };
        let tasks = host.handle(
            &Command::ConfirmProtectedAction {
                request: request.request,
            },
            &gate,
        );
        assert!(
            matches!(
                tasks.as_slice(),
                [ProtectedTask::Exec { language, .. }] if *language == expected
            ),
            "{code}: {tasks:?}"
        );
    }
}

#[test]
fn a_changed_identity_or_context_makes_the_confirmation_stale() {
    let identity = confirmed();
    let other_role = IdentityStatus::Confirmed {
        user: "arn:aws:iam::123456789012:role/readonly".to_string(),
        groups: Vec::new(),
    };
    // Same cluster name, another full context name.
    let changes = [live(&other_role, CONTEXT), live(&identity, OTHER_CONTEXT)];
    for changed in changes {
        let mut host = ProtectedHost::new();
        let gate = live(&identity, CONTEXT);
        let events = request(&mut host, exec_action(), &gate);
        let [Event::ConfirmationRequired { request }] = events.as_slice() else {
            panic!("{events:?}");
        };
        let tasks = host.handle(
            &Command::ConfirmProtectedAction {
                request: request.request,
            },
            &changed,
        );
        assert!(tasks.is_empty(), "nothing runs as an identity never shown");
        assert_eq!(
            unavailable_code(&sent(&mut host)),
            Some(Code::ProtectedRequestStale)
        );
        assert!(host.pending().is_none(), "the popup must be asked again");
    }
}

#[test]
fn a_full_channel_keeps_the_events_in_order() {
    struct Full;
    impl EventSink for Full {
        fn waiting(&self) -> usize {
            64
        }
        fn try_send(&self, message: EventMessage) -> Option<EventMessage> {
            Some(message)
        }
    }
    let mut host = ProtectedHost::new();
    let identity = IdentityStatus::Unconfirmed;
    host.handle(
        &Command::RequestProtectedAction {
            action: exec_action(),
        },
        &live(&identity, CONTEXT),
    );
    assert!(!host.flush(Generation::default(), &Full));
    assert_eq!(
        unavailable_code(&sent(&mut host)),
        Some(Code::ProtectedIdentityUnconfirmed)
    );
}

const POD_UID: &str = "0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d";

fn delete_action() -> ProtectedAction {
    ProtectedAction::Delete { object: pod() }
}

/// The resolved target of the delete of the Pod `payments/api-0`, owned by a ReplicaSet.
fn pod_target() -> DeleteTarget {
    DeleteTarget {
        group: String::new(),
        version: "v1".to_string(),
        plural: "pods".to_string(),
        namespaced: true,
        namespace: Some("payments".to_string()),
        name: "api-0".to_string(),
        uid: POD_UID.to_string(),
        kind_name: "Pod".to_string(),
        consequences: vec![kd_api::protected::DeleteConsequence::Recreated {
            owner_kind: "ReplicaSet".to_string(),
            owner_name: "api-7d9f8b6c5".to_string(),
        }],
    }
}

/// The action button of the popup of `request`.
fn confirm(host: &mut ProtectedHost, request: u64, gate: &Gate<'_>) -> Vec<ProtectedTask> {
    host.handle(&Command::ConfirmProtectedAction { request }, gate)
}

#[test]
fn a_confirmed_delete_sends_the_uid_its_popup_showed() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let resolved = Ok(pod_target());
    let asking = Gate {
        delete: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let events = request(&mut host, delete_action(), &asking);
    let [Event::ConfirmationRequired { request }] = events.as_slice() else {
        panic!("{events:?}");
    };
    // The popup names the object, its real kind, its uid and what deleting it does.
    assert_eq!(request.context, CONTEXT);
    assert_eq!(request.object, pod());
    let facts = request.delete.as_ref().expect("the delete facts");
    assert_eq!(facts.uid, POD_UID);
    assert_eq!(facts.kind_name, "Pod");
    assert_eq!(facts.consequences, pod_target().consequences);
    assert!(sent(&mut host).is_empty(), "nothing else waits");
    let id = request.request;

    // A confirm carries no resolved target: the one shown is sent.
    let gate = live(&identity, CONTEXT);
    let tasks = confirm(&mut host, id, &gate);
    let [
        ProtectedTask::Delete {
            id: delete_id,
            target,
        },
    ] = tasks.as_slice()
    else {
        panic!("{tasks:?}");
    };
    assert_eq!(target, &pod_target(), "the uid shown, never resolved again");
    assert!(host.pending().is_none());
    // Pressed twice: the second press is stale, one DELETE only.
    assert!(confirm(&mut host, id, &gate).is_empty());
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::ConfirmationRejected {
            code: Code::ProtectedRequestStale,
            ..
        }]
    ));
    // A sent delete cannot be cancelled: its answer still comes.
    host.handle(&Command::CancelProtectedAction, &gate);
    host.apply(ProtectedInput::Delete {
        id: *delete_id,
        result: DeleteResult::Requested,
    });
    assert_eq!(
        sent(&mut host),
        vec![Event::DeleteRequested {
            object: pod(),
            kind_name: "Pod".to_string(),
        }]
    );
    // A second answer of the same delete is ignored.
    host.apply(ProtectedInput::Delete {
        id: *delete_id,
        result: DeleteResult::Requested,
    });
    assert!(sent(&mut host).is_empty());

    // The end of the session: no answer, named after the object.
    self::request(&mut host, delete_action(), &asking);
    let pending = host
        .pending()
        .map(|pending| pending.request)
        .unwrap_or_default();
    let tasks = confirm(&mut host, pending, &gate);
    let [ProtectedTask::Delete { id, .. }] = tasks.as_slice() else {
        panic!("{tasks:?}");
    };
    host.apply(ProtectedInput::Delete {
        id: *id,
        result: DeleteResult::Failed {
            code: Code::DeleteNoAnswer,
            params: Params::new(),
        },
    });
    let events = sent(&mut host);
    let [Event::DeleteFailed { code, params, .. }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(*code, Code::DeleteNoAnswer);
    assert_eq!(params.get(param::KIND).map(String::as_str), Some("Pod"));
    assert_eq!(params.get(param::NAME).map(String::as_str), Some("api-0"));
    assert_eq!(
        params.get(param::NAMESPACE).map(String::as_str),
        Some("payments")
    );
}

#[test]
fn a_delete_refuses_and_goes_stale_like_the_other_protected_actions() {
    let identity = confirmed();
    let resolved = Ok(pod_target());
    let asking = Gate {
        delete: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let gate = live(&identity, CONTEXT);

    // Cancel, then confirm the old request: stale, nothing sent.
    let mut host = ProtectedHost::new();
    request(&mut host, delete_action(), &asking);
    let id = host
        .pending()
        .map(|pending| pending.request)
        .unwrap_or_default();
    host.handle(&Command::CancelProtectedAction, &gate);
    assert!(confirm(&mut host, id, &gate).is_empty());
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::ConfirmationRejected {
            code: Code::ProtectedRequestStale,
            ..
        }]
    ));

    // Another identity, another full context or no context any more between the
    // request and the confirm: nothing sent.
    let other_role = IdentityStatus::Confirmed {
        user: "arn:aws:iam::123456789012:role/readonly".to_string(),
        groups: Vec::new(),
    };
    // The gates run again on the confirm: they come first.
    for (changed, expected) in [
        (live(&other_role, CONTEXT), Code::ProtectedRequestStale),
        (live(&identity, OTHER_CONTEXT), Code::ProtectedRequestStale),
        (
            Gate {
                context: None,
                ..gate
            },
            Code::ProtectedOffline,
        ),
        (
            Gate {
                connected: false,
                ..gate
            },
            Code::ProtectedOffline,
        ),
    ] {
        let mut host = ProtectedHost::new();
        request(&mut host, delete_action(), &asking);
        let id = host
            .pending()
            .map(|pending| pending.request)
            .unwrap_or_default();
        assert!(confirm(&mut host, id, &changed).is_empty(), "{expected}");
        assert_eq!(unavailable_code(&sent(&mut host)), Some(expected));
        assert!(host.pending().is_none());
    }

    // An unconfirmed identity, no connection, an unknown uid: no popup.
    let unconfirmed = IdentityStatus::Unconfirmed;
    let unknown = Err((
        Code::DeleteUidUnknown,
        Params::from([
            (param::KIND.to_string(), "Pod".to_string()),
            (param::NAME.to_string(), "api-0".to_string()),
        ]),
    ));
    let cases = [
        (
            Gate {
                delete: Some(&resolved),
                ..live(&unconfirmed, CONTEXT)
            },
            Code::ProtectedIdentityUnconfirmed,
        ),
        (
            Gate {
                connected: false,
                ..asking
            },
            Code::ProtectedOffline,
        ),
        (
            Gate {
                delete: Some(&unknown),
                ..asking
            },
            Code::DeleteUidUnknown,
        ),
    ];
    for (refusing, expected) in cases {
        let mut host = ProtectedHost::new();
        let events = request(&mut host, delete_action(), &refusing);
        assert_eq!(unavailable_code(&events), Some(expected));
        assert!(host.pending().is_none(), "{expected}: no popup");
    }
    // An owner key is never a target.
    let mut host = ProtectedHost::new();
    let owner = ProtectedAction::Delete {
        object: ObjectKey::namespaced(Kind::Owner, "payments", "api"),
    };
    let events = request(&mut host, owner, &asking);
    assert_eq!(
        unavailable_code(&events),
        Some(Code::ProtectedInvalidTarget)
    );
}

#[test]
fn a_delete_is_sent_only_on_the_object_and_the_uid_its_popup_showed() {
    let identity = confirmed();
    let resolved = Ok(pod_target());
    let asking = Gate {
        delete: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let gate = live(&identity, CONTEXT);
    let mut host = ProtectedHost::new();
    request(&mut host, delete_action(), &asking);
    let pending = host.pending().cloned().expect("a popup");
    let shown = pod_target();
    assert!(still_as_shown(&pending, Some(&shown), &gate));
    // Another uid (a newer object of the same name), another object, or no target kept:
    // not what the popup showed.
    let newer = DeleteTarget {
        uid: "1c2d3e4f-0000-4000-8000-000000000002".to_string(),
        ..pod_target()
    };
    let other = DeleteTarget {
        name: "api-1".to_string(),
        ..pod_target()
    };
    for target in [Some(&newer), Some(&other), None] {
        assert!(!still_as_shown(&pending, target, &gate), "{target:?}");
    }
    // Another identity or context is not what it showed either.
    let other_role = IdentityStatus::Unavailable;
    assert!(!still_as_shown(
        &pending,
        Some(&shown),
        &live(&other_role, CONTEXT)
    ));
    assert!(!still_as_shown(
        &pending,
        Some(&shown),
        &live(&identity, OTHER_CONTEXT)
    ));
    // An exec keeps no target: the context and the identity are enough.
    let mut host = ProtectedHost::new();
    request(&mut host, exec_action(), &gate);
    let pending = host.pending().cloned().expect("a popup");
    assert!(still_as_shown(&pending, None, &gate));
}

#[test]
fn a_delete_never_waits_for_the_kubectl_lookup() {
    let identity = confirmed();
    let resolved = Ok(pod_target());
    // The environment (the PATH and kubectl) is not read yet.
    let early = |delete| Gate {
        exec: ExecGate {
            kubectl_found: None,
            path_source: None,
            kubeconfig: &[],
            settings: None,
        },
        delete,
        ..live(&identity, CONTEXT)
    };
    // A delete: its popup opens and its button sends it.
    let mut host = ProtectedHost::new();
    let events = request(&mut host, delete_action(), &early(Some(&resolved)));
    let [Event::ConfirmationRequired { request: shown }] = events.as_slice() else {
        panic!("{events:?}");
    };
    let tasks = confirm(&mut host, shown.request, &early(None));
    assert!(
        matches!(tasks.as_slice(), [ProtectedTask::Delete { target, .. }] if target.uid == POD_UID),
        "{tasks:?}"
    );
    // An exec runs kubectl: it waits for the lookup.
    let mut host = ProtectedHost::new();
    assert_eq!(
        unavailable_code(&request(&mut host, exec_action(), &early(None))),
        Some(Code::ProtectedIdentityUnconfirmed)
    );
    assert!(host.pending().is_none());
}
