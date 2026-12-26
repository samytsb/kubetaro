//! The protected host without threads: gates, confirmation (the button of the popup:
//! the pending request, still as shown, the gates again), exec, delete, edit, scale,
//! restart, trigger and drain answers.

use std::cell::RefCell;

use kd_api::Kind;

use super::*;

mod application;
mod create;
mod finalizer;
mod group;
mod operator;
mod rollback;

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
        edit: None,
        write: None,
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
    // kubectl missing, and no connection for the app to open the shell itself: the
    // command to copy comes with the reason.
    let mut no_kubectl = live(&identity, CONTEXT);
    no_kubectl.connected = false;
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
        force: false,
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
    assert!(still_as_shown(&pending, Some(&shown), None, None, &gate));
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
        assert!(
            !still_as_shown(&pending, target, None, None, &gate),
            "{target:?}"
        );
    }
    // Another identity or context is not what it showed either.
    let other_role = IdentityStatus::Unavailable;
    assert!(!still_as_shown(
        &pending,
        Some(&shown),
        None,
        None,
        &live(&other_role, CONTEXT)
    ));
    assert!(!still_as_shown(
        &pending,
        Some(&shown),
        None,
        None,
        &live(&identity, OTHER_CONTEXT)
    ));
    // An exec keeps no target: the context and the identity are enough.
    let mut host = ProtectedHost::new();
    request(&mut host, exec_action(), &gate);
    let pending = host.pending().cloned().expect("a popup");
    assert!(still_as_shown(&pending, None, None, None, &gate));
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

fn config_map() -> ObjectKey {
    ObjectKey::namespaced(Kind::ConfigMap, "payments", "settings")
}

/// The target of an edit of the ConfigMap, as `edit_target::resolve` gives it.
fn edit_target() -> EditTarget {
    EditTarget {
        group: String::new(),
        version: "v1".to_string(),
        plural: "configmaps".to_string(),
        namespace: Some("payments".to_string()),
        name: "settings".to_string(),
        kind_name: "ConfigMap".to_string(),
        uid: "cm-uid-1".to_string(),
        resource_version: "17".to_string(),
        secret: false,
        plan: kd_core::edit::EditPlan {
            patch: serde_json::json!({"data": {"mode": "slow"}}),
            changes: vec![kd_api::EditChange {
                path: "data.mode".to_string(),
                kind: kd_api::edit::EditChangeKind::Changed,
                before: Some("fast".to_string()),
                after: Some("slow".to_string()),
                masked: false,
            }],
            more: 0,
        },
    }
}

fn review(host: &mut ProtectedHost, gate: &Gate<'_>) -> Vec<ProtectedTask> {
    let command = Command::ReviewEdit {
        object: config_map(),
        draft: kd_api::EditDraft::new("data:\n  mode: slow\n".to_string()),
    };
    host.handle(&command, gate)
}

fn check_id(tasks: &[ProtectedTask]) -> u64 {
    match tasks {
        [ProtectedTask::EditCheck { id, target }] => {
            assert_eq!(target, &edit_target());
            *id
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_edit_opens_its_popup_only_after_its_dry_run_and_its_button_sends_it_once() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let resolved = Ok(edit_target());
    let asking = Gate {
        edit: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let gate = live(&identity, CONTEXT);
    // The review sends the dry run only: no popup yet.
    let id = check_id(&review(&mut host, &asking));
    assert!(sent(&mut host).is_empty());
    assert!(host.pending().is_none());
    host.apply(ProtectedInput::EditCheck {
        id,
        result: EditResult::Accepted,
    });
    let events = sent(&mut host);
    let [Event::ConfirmationRequired { request }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(
        request.action,
        ProtectedAction::Edit {
            object: config_map()
        }
    );
    assert_eq!(request.delete, None);
    let facts = request.edit.as_ref().expect("the edit facts");
    assert_eq!(facts.uid, "cm-uid-1");
    assert_eq!(facts.resource_version, "17");
    assert_eq!(facts.changes, edit_target().plan.changes);
    // The button sends the one PATCH of the target the popup showed; a second press is
    // stale.
    let confirm = Command::ConfirmProtectedAction {
        request: request.request,
    };
    let tasks = host.handle(&confirm, &gate);
    let [ProtectedTask::Edit { id, target }] = tasks.as_slice() else {
        panic!("{tasks:?}");
    };
    assert_eq!(target, &edit_target());
    assert!(host.handle(&confirm, &gate).is_empty());
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::ConfirmationRejected {
            code: Code::ProtectedRequestStale,
            ..
        }]
    ));
    host.apply(ProtectedInput::Edit {
        id: *id,
        result: EditResult::Failed {
            code: Code::EditConflict,
            params: Params::new(),
            causes: Vec::new(),
        },
    });
    let events = sent(&mut host);
    let [Event::EditFailed { code, params, .. }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(*code, Code::EditConflict);
    assert_eq!(
        params.get(param::NAME).map(String::as_str),
        Some("settings")
    );
    assert_eq!(
        params.get(param::KIND).map(String::as_str),
        Some("ConfigMap")
    );
}

#[test]
fn a_refused_draft_a_cancel_and_the_gates_send_no_edit() {
    let identity = confirmed();
    // A refused draft: `EditRejected`, nothing sent, the draft stays in the UI.
    let mut host = ProtectedHost::new();
    let refused = Err((Code::EditNoChange, Params::new()));
    let gate = Gate {
        edit: Some(&refused),
        ..live(&identity, CONTEXT)
    };
    assert!(review(&mut host, &gate).is_empty());
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::EditRejected {
            code: Code::EditNoChange,
            ..
        }]
    ));
    // A target the edit can never have, or no cluster: the action is unavailable.
    let invalid = Err((Code::ProtectedInvalidTarget, Params::new()));
    let resolved = Ok(edit_target());
    for gate in [
        Gate {
            edit: Some(&invalid),
            ..live(&identity, CONTEXT)
        },
        Gate {
            connected: false,
            edit: Some(&resolved),
            ..live(&identity, CONTEXT)
        },
    ] {
        assert!(review(&mut host, &gate).is_empty());
        assert!(matches!(
            sent(&mut host).as_slice(),
            [Event::ActionUnavailable { .. }]
        ));
    }
    // An edit is never asked with `RequestProtectedAction`: it needs its draft.
    let gate = live(&identity, CONTEXT);
    let events = request(
        &mut host,
        ProtectedAction::Edit {
            object: config_map(),
        },
        &gate,
    );
    assert_eq!(
        unavailable_code(&events),
        Some(Code::ProtectedInvalidTarget)
    );
    // A cancel forgets the dry run in flight: its answer opens no popup.
    let asking = Gate {
        edit: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let id = check_id(&review(&mut host, &asking));
    host.handle(&Command::CancelProtectedAction, &gate);
    host.apply(ProtectedInput::EditCheck {
        id,
        result: EditResult::Accepted,
    });
    assert!(sent(&mut host).is_empty());
    assert!(host.pending().is_none());
    // A failed dry run comes back to the editor with its causes.
    let id = check_id(&review(&mut host, &asking));
    let cause = kd_api::EditCause {
        field: Some("data[mode]".to_string()),
        reason: Some("FieldValueInvalid".to_string()),
        message: None,
    };
    host.apply(ProtectedInput::EditCheck {
        id,
        result: EditResult::Failed {
            code: Code::EditInvalid,
            params: Params::new(),
            causes: vec![cause.clone()],
        },
    });
    let events = sent(&mut host);
    let [Event::EditRejected { code, causes, .. }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(*code, Code::EditInvalid);
    assert_eq!(causes, &vec![cause]);
    assert!(host.pending().is_none());
}

#[test]
fn an_edit_is_sent_only_on_the_resource_version_its_popup_showed() {
    let identity = confirmed();
    let resolved = Ok(edit_target());
    let asking = Gate {
        edit: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let gate = live(&identity, CONTEXT);
    let mut host = ProtectedHost::new();
    let id = check_id(&review(&mut host, &asking));
    host.apply(ProtectedInput::EditCheck {
        id,
        result: EditResult::Accepted,
    });
    let pending = host.pending().cloned().expect("a popup");
    let shown = edit_target();
    assert!(still_as_shown(&pending, None, Some(&shown), None, &gate));
    let newer = EditTarget {
        resource_version: "18".to_string(),
        ..edit_target()
    };
    for target in [Some(&newer), None] {
        assert!(
            !still_as_shown(&pending, None, target, None, &gate),
            "{target:?}"
        );
    }
}

fn deployment() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(kd_api::resources::ResourceId::of("apps", "deployments")),
        "payments",
        "api",
    )
}

/// The uid of the Deployment `payments/api`.
const DEPLOYMENT_UID: &str = "0b7c1d4e-0000-4000-8000-000000000003";

/// The resolved target of a scale or a restart of the Deployment `payments/api`: three
/// replicas, an HPA, and Argo CD.
fn deployment_target() -> WriteTarget {
    WriteTarget {
        group: "apps".to_string(),
        version: "v1".to_string(),
        plural: "deployments".to_string(),
        namespace: Some("payments".to_string()),
        name: "api".to_string(),
        kind_name: "Deployment".to_string(),
        uid: DEPLOYMENT_UID.to_string(),
        replicas: Some(3),
        job: None,
        sync: None,
        rollback: None,
        application: None,
        finalizer: None,
        rollout: None,
        policy: None,
        notes: vec![
            kd_api::protected::WriteNote::Autoscaler {
                name: "api".to_string(),
            },
            kd_api::protected::WriteNote::ArgoCd {
                application: Some("shop".to_string()),
            },
        ],
    }
}

fn scale_action(replicas: u32) -> ProtectedAction {
    ProtectedAction::Scale {
        object: deployment(),
        replicas,
    }
}

#[test]
fn a_confirmed_scale_or_restart_sends_the_uid_its_popup_showed_once() {
    let identity = confirmed();
    let resolved = Ok(deployment_target());
    let asking = Gate {
        write: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let gate = live(&identity, CONTEXT);
    let restart = ProtectedAction::Restart {
        object: deployment(),
    };
    for action in [scale_action(5), restart] {
        let mut host = ProtectedHost::new();
        let events = request(&mut host, action.clone(), &asking);
        let [Event::ConfirmationRequired { request: shown }] = events.as_slice() else {
            panic!("{events:?}");
        };
        // The popup recalls the action, the replicas held and the notes; no request.
        assert_eq!(shown.action, action);
        assert_eq!(shown.context, CONTEXT);
        assert!(shown.delete.is_none() && shown.edit.is_none());
        let facts = shown.write.as_ref().expect("the write facts");
        assert_eq!(facts.kind_name, "Deployment");
        assert_eq!(facts.uid, DEPLOYMENT_UID);
        assert_eq!(facts.replicas, Some(3));
        assert_eq!(facts.notes, deployment_target().notes);

        // A confirm carries no resolved target: the one shown is sent, once.
        let tasks = confirm(&mut host, shown.request, &gate);
        let [
            ProtectedTask::Write {
                id,
                action: asked,
                target,
            },
        ] = tasks.as_slice()
        else {
            panic!("{tasks:?}");
        };
        assert_eq!(asked, &action);
        assert_eq!(target, &deployment_target());
        assert!(confirm(&mut host, shown.request, &gate).is_empty());
        assert!(matches!(
            sent(&mut host).as_slice(),
            [Event::ConfirmationRejected {
                code: Code::ProtectedRequestStale,
                ..
            }]
        ));
        // A sent write cannot be cancelled: its answer comes, once.
        host.handle(&Command::CancelProtectedAction, &gate);
        host.apply(ProtectedInput::Write {
            id: *id,
            result: EditResult::Accepted,
        });
        assert_eq!(
            sent(&mut host),
            vec![Event::WriteApplied {
                action: action.clone(),
                kind_name: "Deployment".to_string(),
                job: None,
            }]
        );
        host.apply(ProtectedInput::Write {
            id: *id,
            result: EditResult::Accepted,
        });
        assert!(sent(&mut host).is_empty());
    }

    // No answer at the end of the session: named after the workload.
    let mut host = ProtectedHost::new();
    request(&mut host, scale_action(0), &asking);
    let pending = host
        .pending()
        .map(|pending| pending.request)
        .unwrap_or_default();
    let tasks = confirm(&mut host, pending, &gate);
    let [ProtectedTask::Write { id, .. }] = tasks.as_slice() else {
        panic!("{tasks:?}");
    };
    host.apply(ProtectedInput::Write {
        id: *id,
        result: EditResult::Failed {
            code: Code::ScaleNoAnswer,
            params: Params::new(),
            causes: Vec::new(),
        },
    });
    let events = sent(&mut host);
    let [Event::WriteFailed { code, params, .. }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(*code, Code::ScaleNoAnswer);
    assert_eq!(
        params.get(param::KIND).map(String::as_str),
        Some("Deployment")
    );
    assert_eq!(params.get(param::NAME).map(String::as_str), Some("api"));
    assert_eq!(
        params.get(param::NAMESPACE).map(String::as_str),
        Some("payments")
    );
}

#[test]
fn a_scale_or_restart_refuses_like_a_delete_and_sends_nothing() {
    let identity = confirmed();
    let resolved = Ok(deployment_target());
    let mut host = ProtectedHost::new();
    // Offline, an unknown uid, a wrong kind, too many replicas: refused with the reason,
    // no popup.
    let offline = Gate {
        connected: false,
        write: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    assert_eq!(
        unavailable_code(&request(&mut host, scale_action(5), &offline)),
        Some(Code::ProtectedOffline)
    );
    let unknown = Err((Code::ProtectedUidUnknown, Params::new()));
    let no_uid = Gate {
        write: Some(&unknown),
        ..live(&identity, CONTEXT)
    };
    assert_eq!(
        unavailable_code(&request(&mut host, scale_action(5), &no_uid)),
        Some(Code::ProtectedUidUnknown)
    );
    let asking = Gate {
        write: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let daemon_set = ObjectKey::namespaced(
        Kind::Resource(kd_api::resources::ResourceId::of("apps", "daemonsets")),
        "payments",
        "agent",
    );
    for action in [
        scale_action(kd_api::protected::MAX_REPLICAS + 1),
        ProtectedAction::Scale {
            object: daemon_set,
            replicas: 2,
        },
        ProtectedAction::Restart { object: pod() },
    ] {
        assert_eq!(
            unavailable_code(&request(&mut host, action.clone(), &asking)),
            Some(Code::ProtectedInvalidTarget),
            "{action:?}"
        );
    }
    // A request whose target was not resolved opens no popup.
    assert_eq!(
        unavailable_code(&request(
            &mut host,
            scale_action(5),
            &live(&identity, CONTEXT)
        )),
        Some(Code::ProtectedInvalidTarget)
    );
    assert!(host.pending().is_none());

    // The popup shown, then the session goes offline, or another uid is held: the
    // confirm sends nothing.
    request(&mut host, scale_action(5), &asking);
    let pending = host.pending().cloned().expect("a popup");
    let shown = deployment_target();
    let gate = live(&identity, CONTEXT);
    assert!(still_as_shown(&pending, None, None, Some(&shown), &gate));
    let newer = WriteTarget {
        uid: "0b7c1d4e-0000-4000-8000-000000000009".to_string(),
        ..deployment_target()
    };
    for target in [Some(&newer), None] {
        assert!(
            !still_as_shown(&pending, None, None, target, &gate),
            "{target:?}"
        );
    }
    let mut offline = live(&identity, CONTEXT);
    offline.connected = false;
    assert!(confirm(&mut host, pending.request, &offline).is_empty());
    assert_eq!(
        unavailable_code(&sent(&mut host)),
        Some(Code::ProtectedOffline)
    );
}

fn node() -> ObjectKey {
    ObjectKey::cluster(
        Kind::Resource(kd_api::resources::ResourceId::of("", "nodes")),
        "worker-1",
    )
}

fn drain_action() -> ProtectedAction {
    ProtectedAction::Drain {
        object: node(),
        language: "fr".to_string(),
    }
}

#[test]
fn a_drain_runs_kubectl_like_an_exec_and_needs_no_connection() {
    let identity = confirmed();
    // It waits for the kubectl lookup, like an exec.
    let mut host = ProtectedHost::new();
    let mut looking = live(&identity, CONTEXT);
    looking.exec.kubectl_found = None;
    assert_eq!(
        unavailable_code(&request(&mut host, drain_action(), &looking)),
        Some(Code::ProtectedIdentityUnconfirmed)
    );
    // kubectl missing: the drain command to copy comes with the reason.
    let mut no_kubectl = live(&identity, CONTEXT);
    no_kubectl.exec.kubectl_found = Some(false);
    let events = request(&mut host, drain_action(), &no_kubectl);
    let [Event::ActionUnavailable { code, params, .. }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(*code, Code::ExecKubectlNotFound);
    assert_eq!(
        params.get(param::COMMAND).map(String::as_str),
        Some(
            "kubectl --context=arn:aws:eks:eu-west-1:123456789012:cluster/payments \
             drain worker-1 --ignore-daemonsets --delete-emptydir-data"
        )
    );
    // A node name read as an option is refused.
    let option = ProtectedAction::Drain {
        object: ObjectKey::cluster(node().kind, "--force"),
        language: "fr".to_string(),
    };
    assert_eq!(
        unavailable_code(&request(&mut host, option, &live(&identity, CONTEXT))),
        Some(Code::ExecInvalidArgument)
    );
    assert!(host.pending().is_none());

    // Offline: the popup opens all the same (kubectl talks to the cluster), and its
    // button runs the drain once, in the language asked.
    let mut offline = live(&identity, CONTEXT);
    offline.connected = false;
    let events = request(&mut host, drain_action(), &offline);
    let [Event::ConfirmationRequired { request: shown }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert!(shown.write.is_none() && shown.delete.is_none() && shown.edit.is_none());
    let tasks = confirm(&mut host, shown.request, &offline);
    let [
        ProtectedTask::Drain {
            id,
            node: drained,
            language,
        },
    ] = tasks.as_slice()
    else {
        panic!("{tasks:?}");
    };
    assert_eq!((drained, *language), (&node(), Locale::Fr));
    assert!(confirm(&mut host, shown.request, &offline).is_empty());
    sent(&mut host);
    host.apply(ProtectedInput::Exec {
        id: *id,
        outcome: ExecOutcome::Launched {
            terminal: "Terminal".to_string(),
        },
    });
    assert_eq!(
        sent(&mut host),
        vec![Event::ExecLaunched {
            pod: node(),
            container: String::new(),
            terminal: "Terminal".to_string(),
        }]
    );
}

#[test]
fn a_trigger_sends_the_job_its_popup_named() {
    let identity = confirmed();
    let cron_job = ObjectKey::namespaced(
        Kind::Resource(kd_api::resources::ResourceId::of("batch", "cronjobs")),
        "payments",
        "backup",
    );
    let target = WriteTarget {
        group: "batch".to_string(),
        version: "v1".to_string(),
        plural: "cronjobs".to_string(),
        namespace: Some("payments".to_string()),
        name: "backup".to_string(),
        kind_name: "CronJob".to_string(),
        uid: "0b7c1d4e-0000-4000-8000-0000000000c1".to_string(),
        replicas: None,
        job: Some("backup-manual-tq6nvk".to_string()),
        sync: None,
        rollback: None,
        application: None,
        finalizer: None,
        rollout: None,
        policy: None,
        notes: Vec::new(),
    };
    let resolved = Ok(target.clone());
    let asking = Gate {
        write: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let gate = live(&identity, CONTEXT);
    let trigger = ProtectedAction::Trigger { object: cron_job };
    let mut host = ProtectedHost::new();
    let events = request(&mut host, trigger.clone(), &asking);
    let [Event::ConfirmationRequired { request: shown }] = events.as_slice() else {
        panic!("{events:?}");
    };
    let facts = shown.write.as_ref().expect("the write facts");
    assert_eq!(facts.job.as_deref(), Some("backup-manual-tq6nvk"));

    // Another name held now (the clock moved): the popup is no longer what it showed.
    let pending = host.pending().cloned().expect("a popup");
    let later = WriteTarget {
        job: Some("backup-manual-tq6nw0".to_string()),
        sync: None,
        rollback: None,
        application: None,
        finalizer: None,
        rollout: None,
        policy: None,
        ..target.clone()
    };
    assert!(!still_as_shown(&pending, None, None, Some(&later), &gate));
    assert!(still_as_shown(&pending, None, None, Some(&target), &gate));

    // Offline: nothing is sent.
    let mut offline = live(&identity, CONTEXT);
    offline.connected = false;
    assert!(confirm(&mut host, shown.request, &offline).is_empty());
    sent(&mut host);
    request(&mut host, trigger.clone(), &asking);
    let pending = host
        .pending()
        .map(|pending| pending.request)
        .unwrap_or_default();
    let tasks = confirm(&mut host, pending, &gate);
    let [
        ProtectedTask::Write {
            id,
            target: sent_target,
            ..
        },
    ] = tasks.as_slice()
    else {
        panic!("{tasks:?}");
    };
    assert_eq!(sent_target, &target);
    sent(&mut host);
    host.apply(ProtectedInput::Write {
        id: *id,
        result: EditResult::Accepted,
    });
    assert_eq!(
        sent(&mut host),
        vec![Event::WriteApplied {
            action: trigger,
            kind_name: "CronJob".to_string(),
            job: Some("backup-manual-tq6nvk".to_string()),
        }]
    );
}

/// The request number and the facts of the popup of an exec.
fn exec_popup(
    host: &mut ProtectedHost,
    shell: ExecShellChoice,
    gate: &Gate<'_>,
) -> (u64, ExecFacts) {
    let action = ProtectedAction::Exec {
        pod: pod(),
        container: "app".to_string(),
        shell,
        language: "en".to_string(),
    };
    let events = request(host, action, gate);
    let [Event::ConfirmationRequired { request }] = events.as_slice() else {
        panic!("{events:?}");
    };
    (
        request.request,
        request.exec.clone().expect("the facts of an exec"),
    )
}

#[test]
fn a_shell_opens_in_the_app_or_in_the_terminal_as_the_button_says() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let (id, facts) = exec_popup(&mut host, ExecShellChoice::Bash, &gate);
    assert_eq!(facts.program.as_deref(), Some("bash"));
    assert!(facts.in_app() && facts.in_terminal());
    let tasks = host.handle(&Command::OpenShell { request: id }, &gate);
    let [
        ProtectedTask::Shell {
            id: task,
            pod: target,
            container,
            program,
        },
    ] = tasks.as_slice()
    else {
        panic!("{tasks:?}");
    };
    assert_eq!(
        (target, container.as_str(), program.as_str()),
        (&pod(), "app", "bash")
    );
    // The popup closes; the tab of the shell says the rest.
    host.apply(ProtectedInput::Shell { id: *task });
    assert_eq!(sent(&mut host), vec![Event::ShellOpened { pod: pod() }]);
    // The same button again: stale, as for any popup.
    assert!(
        host.handle(&Command::OpenShell { request: id }, &gate)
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
fn each_place_of_a_shell_needs_its_own_things() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();

    // No kubectl: the app opens the shell by itself, the terminal cannot.
    let mut no_kubectl = live(&identity, CONTEXT);
    no_kubectl.exec.kubectl_found = Some(false);
    let (id, facts) = exec_popup(&mut host, ExecShellChoice::Sh, &no_kubectl);
    assert!(facts.in_app() && !facts.in_terminal());
    let confirm = Command::ConfirmProtectedAction { request: id };
    assert!(host.handle(&confirm, &no_kubectl).is_empty());
    assert_eq!(
        unavailable_code(&sent(&mut host)),
        Some(Code::ExecKubectlNotFound)
    );

    // Not connected: kubectl still may be.
    let mut offline = live(&identity, CONTEXT);
    offline.connected = false;
    let (id, facts) = exec_popup(&mut host, ExecShellChoice::Sh, &offline);
    assert!(!facts.in_app() && facts.in_terminal());
    assert!(
        host.handle(&Command::OpenShell { request: id }, &offline)
            .is_empty()
    );
    assert_eq!(
        unavailable_code(&sent(&mut host)),
        Some(Code::ProtectedOffline)
    );

    // A `kubectl debug` with the template of the settings: only kubectl knows it. So for one
    // the app would add itself, without a connection.
    let settings = Settings {
        exec_shell: crate::settings::ExecShell::KubectlDebug("kubectl debug {pod}".to_string()),
        ..Settings::default()
    };
    let mut template = live(&identity, CONTEXT);
    template.exec.settings = Some(&settings);
    for gate in [&template, &offline] {
        for shell in [
            ExecShellChoice::KubectlDebug,
            ExecShellChoice::DebugRestricted,
        ] {
            let (_, facts) = exec_popup(&mut host, shell, gate);
            assert_eq!((facts.program.as_deref(), &facts.debug), (None, &None));
            assert!(!facts.in_app() && facts.in_terminal());
        }
    }
}

#[test]
fn the_button_of_a_shell_confirms_nothing_else() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let events = request(&mut host, drain_action(), &gate);
    let [Event::ConfirmationRequired { request }] = events.as_slice() else {
        panic!("{events:?}");
    };
    let command = Command::OpenShell {
        request: request.request,
    };
    assert!(host.handle(&command, &gate).is_empty());
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::ConfirmationRejected {
            code: Code::ProtectedRequestStale,
            ..
        }]
    ));
    assert!(
        host.pending().is_some(),
        "the drain still waits for its own button"
    );
}

mod debug_shell;
