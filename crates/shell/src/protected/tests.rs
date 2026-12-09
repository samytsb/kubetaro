//! The protected host without threads: gates, confirmation, reveal lifetime and
//! navigation, exec answers.

use std::cell::RefCell;

use kd_api::Kind;
use kd_api::protected::{RevealedEncoding, RevealedValue};
use secrecy::SecretString;

use super::*;

const WITNESS: &str = "kd-witness-protected-value";

fn secret() -> ObjectKey {
    ObjectKey::namespaced(Kind::Secret, "payments", "db")
}

fn pod() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "payments", "api-0")
}

fn reveal_action() -> ProtectedAction {
    ProtectedAction::RevealKey {
        secret: secret(),
        key: "password".to_string(),
    }
}

fn exec_action() -> ProtectedAction {
    ProtectedAction::Exec {
        pod: pod(),
        container: "app".to_string(),
        shell: ExecShellChoice::Settings,
        language: "de".to_string(),
    }
}

fn confirmation() -> ConfirmationName {
    ConfirmationName {
        context: "arn:aws:eks:eu-west-1:123456789012:cluster/payments".to_string(),
        short: "payments".to_string(),
        expected: "payments".to_string(),
        ambiguous: false,
    }
}

fn confirmed() -> IdentityStatus {
    IdentityStatus::Confirmed {
        user: "arn:aws:iam::123456789012:role/admin".to_string(),
        groups: Vec::new(),
    }
}

/// A live gate: connected, identity confirmed, kubectl found, the Secret detail open.
fn live<'a>(
    identity: &'a IdentityStatus,
    confirmation: &'a ConfirmationName,
    open: Option<&'a ObjectKey>,
) -> Gate<'a> {
    Gate {
        connected: true,
        identity,
        confirmation: Some(confirmation),
        open_detail: open,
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
    let name = confirmation();
    let open = secret();
    let gate = live(&identity, &name, Some(&open));
    for action in [reveal_action(), exec_action()] {
        let events = request(&mut host, action, &gate);
        assert_eq!(
            unavailable_code(&events),
            Some(Code::ProtectedIdentityUnconfirmed)
        );
    }
    let tasks = host.handle(
        &Command::ConfirmProtectedAction {
            request: 1,
            typed: "x".to_string(),
        },
        &gate,
    );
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
    let name = confirmation();
    let identity = confirmed();
    let unconfirmed = IdentityStatus::Unavailable;
    let secret = secret();

    // Identity not confirmed.
    let gate = live(&unconfirmed, &name, Some(&secret));
    assert_eq!(
        unavailable_code(&request(&mut host, exec_action(), &gate)),
        Some(Code::ProtectedIdentityUnconfirmed)
    );
    // A reveal outside the key list of the open Secret detail.
    let gate = live(&identity, &name, None);
    assert_eq!(
        unavailable_code(&request(&mut host, reveal_action(), &gate)),
        Some(Code::ProtectedInvalidTarget)
    );
    // A reveal needs the cluster.
    let mut offline = live(&identity, &name, Some(&secret));
    offline.connected = false;
    assert_eq!(
        unavailable_code(&request(&mut host, reveal_action(), &offline)),
        Some(Code::ProtectedOffline)
    );
    // kubectl missing: the command to copy comes with the reason.
    let mut no_kubectl = live(&identity, &name, Some(&secret));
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
    let gate = live(&identity, &name, Some(&secret));
    assert_eq!(
        unavailable_code(&request(&mut host, wrong, &gate)),
        Some(Code::ProtectedInvalidTarget)
    );
    assert!(host.pending().is_none());
}

#[test]
fn only_the_exact_name_runs_the_action() {
    let mut host = ProtectedHost::new();
    let name = confirmation();
    let identity = confirmed();
    let gate = live(&identity, &name, None);
    let events = request(&mut host, exec_action(), &gate);
    let [Event::ConfirmationRequired { request }] = events.as_slice() else {
        panic!("{events:?}");
    };
    // The dialog recalls the context, the namespace, the object, the action, the
    // identity, and the name to type with the full name.
    assert_eq!(request.context, name.context);
    assert_eq!(request.expected, "payments");
    assert_eq!(request.short_name, "payments");
    assert!(!request.ambiguous);
    assert_eq!(request.namespace.as_deref(), Some("payments"));
    assert_eq!(request.object, pod());
    assert_eq!(request.action, exec_action());
    assert_eq!(request.identity, "arn:aws:iam::123456789012:role/admin");
    let id = request.request;

    for wrong in ["Payments", "payments ", "pay", name.context.as_str()] {
        let tasks = host.handle(
            &Command::ConfirmProtectedAction {
                request: id,
                typed: wrong.to_string(),
            },
            &gate,
        );
        assert!(tasks.is_empty(), "{wrong}");
        let events = sent(&mut host);
        let [Event::ConfirmationRejected { code, params, .. }] = events.as_slice() else {
            panic!("{events:?}");
        };
        assert_eq!(*code, Code::ProtectedNameMismatch);
        assert_eq!(
            params.get(param::EXPECTED).map(String::as_str),
            Some("payments")
        );
    }
    // Another request number is stale.
    host.handle(
        &Command::ConfirmProtectedAction {
            request: id + 7,
            typed: "payments".to_string(),
        },
        &gate,
    );
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::ConfirmationRejected {
            code: Code::ProtectedRequestStale,
            ..
        }]
    ));
    let tasks = host.handle(
        &Command::ConfirmProtectedAction {
            request: id,
            typed: "payments".to_string(),
        },
        &gate,
    );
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
    host.apply(
        ProtectedInput::Exec {
            id: *exec_id,
            outcome: ExecOutcome::Launched {
                terminal: "Terminal".to_string(),
            },
        },
        0,
    );
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::ExecLaunched { terminal, .. }] if terminal == "Terminal"
    ));

    // Cancel drops the dialog.
    let events = self::request(&mut host, exec_action(), &gate);
    assert!(matches!(
        events.as_slice(),
        [Event::ConfirmationRequired { .. }]
    ));
    assert!(host.pending().is_some());
    host.handle(&Command::CancelProtectedAction, &gate);
    assert!(host.pending().is_none());
}

#[test]
fn an_unknown_or_missing_language_runs_the_exec_in_english() {
    let name = confirmation();
    let identity = confirmed();
    let gate = live(&identity, &name, None);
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
                typed: "payments".to_string(),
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
    let name = confirmation();
    let identity = confirmed();
    let other_role = IdentityStatus::Confirmed {
        user: "arn:aws:iam::123456789012:role/readonly".to_string(),
        groups: Vec::new(),
    };
    // Same short name, another full context name.
    let other_context = ConfirmationName {
        context: "arn:aws:eks:us-east-1:123456789012:cluster/payments".to_string(),
        ..confirmation()
    };
    let changes = [
        live(&other_role, &name, None),
        live(&identity, &other_context, None),
    ];
    for changed in changes {
        let mut host = ProtectedHost::new();
        let gate = live(&identity, &name, None);
        let events = request(&mut host, exec_action(), &gate);
        let [Event::ConfirmationRequired { request }] = events.as_slice() else {
            panic!("{events:?}");
        };
        let tasks = host.handle(
            &Command::ConfirmProtectedAction {
                request: request.request,
                typed: "payments".to_string(),
            },
            &changed,
        );
        assert!(tasks.is_empty(), "nothing runs as an identity never shown");
        assert_eq!(
            unavailable_code(&sent(&mut host)),
            Some(Code::ProtectedRequestStale)
        );
        assert!(host.pending().is_none(), "the dialog must be asked again");
    }
}

fn revealed(host: &mut ProtectedHost, gate: &Gate<'_>, now: UnixMillis) -> u64 {
    let events = request(host, reveal_action(), gate);
    let [Event::ConfirmationRequired { request }] = events.as_slice() else {
        panic!("{events:?}");
    };
    let tasks = host.handle(
        &Command::ConfirmProtectedAction {
            request: request.request,
            typed: "payments".to_string(),
        },
        gate,
    );
    let Some(ProtectedTask::Reveal { id, .. }) = tasks.last() else {
        panic!("{tasks:?}");
    };
    let value = RevealedValue::new(RevealedEncoding::Text, SecretString::from(WITNESS));
    host.apply(
        ProtectedInput::Reveal {
            id: *id,
            result: RevealResult::Revealed(value),
        },
        now,
    );
    *id
}

#[test]
fn a_revealed_value_is_masked_after_30_seconds() {
    let mut host = ProtectedHost::new();
    let name = confirmation();
    let identity = confirmed();
    let secret = secret();
    let gate = live(&identity, &name, Some(&secret));
    revealed(&mut host, &gate, 1_000);
    let events = sent(&mut host);
    let [
        Event::KeyRevealed {
            value,
            expires_at,
            key,
            ..
        },
    ] = events.as_slice()
    else {
        panic!("{events:?}");
    };
    assert_eq!(value.expose(), WITNESS);
    assert_eq!(*expires_at, 31_000);
    assert_eq!(key, "password");
    // The host keeps no value: its Debug form never shows it.
    assert!(!format!("{host:?}").contains(WITNESS));
    assert!(host.tick(30_999).is_empty());
    assert!(sent(&mut host).is_empty());
    host.tick(31_000);
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::RevealHidden {
            reason: HideReason::Expired,
            ..
        }]
    ));
}

#[test]
fn hiding_or_navigating_masks_the_value_and_drops_a_late_one() {
    let mut host = ProtectedHost::new();
    let name = confirmation();
    let identity = confirmed();
    let secret = secret();
    let gate = live(&identity, &name, Some(&secret));
    revealed(&mut host, &gate, 0);
    // Not delivered yet, then hidden: the value never leaves the host.
    host.handle(&Command::HideRevealed, &gate);
    let events = sent(&mut host);
    assert!(
        matches!(
            events.as_slice(),
            [Event::RevealHidden {
                reason: HideReason::Asked,
                ..
            }]
        ),
        "{events:?}"
    );

    revealed(&mut host, &gate, 0);
    sent(&mut host);
    // Another object opened: masked.
    let tasks = host.navigated(Some(&pod()));
    assert!(tasks.is_empty());
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::RevealHidden {
            reason: HideReason::Navigation,
            ..
        }]
    ));

    // A reveal in flight is cancelled by a navigation, and its late answer is dropped.
    let events = request(&mut host, reveal_action(), &gate);
    let [Event::ConfirmationRequired { request }] = events.as_slice() else {
        panic!("{events:?}");
    };
    let tasks = host.handle(
        &Command::ConfirmProtectedAction {
            request: request.request,
            typed: "payments".to_string(),
        },
        &gate,
    );
    let Some(ProtectedTask::Reveal { id, .. }) = tasks.last() else {
        panic!("{tasks:?}");
    };
    assert_eq!(host.navigated(None), [ProtectedTask::CancelReveal]);
    let value = RevealedValue::new(RevealedEncoding::Text, SecretString::from(WITNESS));
    host.apply(
        ProtectedInput::Reveal {
            id: *id,
            result: RevealResult::Revealed(value),
        },
        0,
    );
    assert!(sent(&mut host).is_empty());
}

#[test]
fn reveal_failures_name_the_key() {
    let mut host = ProtectedHost::new();
    let name = confirmation();
    let identity = confirmed();
    let secret = secret();
    let gate = live(&identity, &name, Some(&secret));
    let events = request(&mut host, reveal_action(), &gate);
    let [Event::ConfirmationRequired { request }] = events.as_slice() else {
        panic!("{events:?}");
    };
    let tasks = host.handle(
        &Command::ConfirmProtectedAction {
            request: request.request,
            typed: "payments".to_string(),
        },
        &gate,
    );
    let Some(ProtectedTask::Reveal { id, .. }) = tasks.last() else {
        panic!("{tasks:?}");
    };
    host.apply(
        ProtectedInput::Reveal {
            id: *id,
            result: RevealResult::Failed {
                code: Code::RevealKeyAbsent,
                params: Params::new(),
            },
        },
        0,
    );
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::RevealFailed { code: Code::RevealKeyAbsent, key, .. }] if key == "password"
    ));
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
    let name = confirmation();
    let open = secret();
    host.handle(
        &Command::RequestProtectedAction {
            action: exec_action(),
        },
        &live(&identity, &name, Some(&open)),
    );
    assert!(!host.flush(Generation::default(), &Full));
    assert_eq!(
        unavailable_code(&sent(&mut host)),
        Some(Code::ProtectedIdentityUnconfirmed)
    );
}

#[test]
fn the_protected_flow_is_the_same_for_every_environment() {
    // Every context is production: the environment label (guessed or set by hand)
    // never changes what a protected action asks. The gate has no environment at all;
    // this checks the whole flow on one context of each environment.
    let contexts = [
        ("prod-eu-west", crate::Env::Prod),
        ("staging-eu", crate::Env::Staging),
        ("dev-eu", crate::Env::Dev),
        ("kind-lab", crate::Env::Local),
        ("lab-cluster", crate::Env::Unknown),
    ];
    let identity = confirmed();
    let open = secret();
    let mut flows = Vec::new();
    for (context, env) in contexts {
        assert_eq!(crate::guess_env(context, "10.0.0.1:6443"), env, "{context}");
        let name = ConfirmationName {
            context: context.to_string(),
            short: context.to_string(),
            expected: context.to_string(),
            ambiguous: false,
        };
        let gate = live(&identity, &name, Some(&open));
        let mut flow = Vec::new();
        for action in [exec_action(), reveal_action()] {
            let mut host = ProtectedHost::new();
            let events = request(&mut host, action.clone(), &gate);
            let [Event::ConfirmationRequired { request }] = events.as_slice() else {
                panic!("{context}: {events:?}");
            };
            // The dialog asks for the cluster name, for every context.
            assert_eq!(request.expected, context);
            assert_eq!(request.context, context);
            flow.push(format!(
                "asks {:?} {:?} {:?} as {}",
                request.action, request.namespace, request.ambiguous, request.identity
            ));
            let id = request.request;
            let typed = [
                String::new(),
                context.to_uppercase(),
                format!("{context} "),
                env.as_str().to_string(),
                context.to_string(),
            ];
            for typed in typed {
                let tasks = host.handle(
                    &Command::ConfirmProtectedAction { request: id, typed },
                    &gate,
                );
                let answer = match (tasks.as_slice(), sent(&mut host).as_slice()) {
                    ([], [Event::ConfirmationRejected { code, .. }]) => format!("rejected {code}"),
                    ([ProtectedTask::Exec { container, .. }], []) => format!("exec {container}"),
                    ([ProtectedTask::Reveal { key, .. }], []) => format!("reveal {key}"),
                    other => panic!("{context}: {other:?}"),
                };
                flow.push(answer);
            }
        }
        flows.push(flow);
    }
    let first = &flows[0];
    assert_eq!(
        first
            .iter()
            .filter(|step| step.starts_with("rejected"))
            .count(),
        8,
        "{first:?}"
    );
    for flow in &flows {
        assert_eq!(flow, first);
    }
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

fn confirm(
    host: &mut ProtectedHost,
    request: u64,
    typed: &str,
    gate: &Gate<'_>,
) -> Vec<ProtectedTask> {
    host.handle(
        &Command::ConfirmProtectedAction {
            request,
            typed: typed.to_string(),
        },
        gate,
    )
}

#[test]
fn a_delete_asks_for_the_object_name_and_sends_the_uid_it_showed() {
    let mut host = ProtectedHost::new();
    let name = confirmation();
    let identity = confirmed();
    let resolved = Ok(pod_target());
    let asking = Gate {
        delete: Some(&resolved),
        ..live(&identity, &name, None)
    };
    let events = request(&mut host, delete_action(), &asking);
    let [Event::ConfirmationRequired { request }] = events.as_slice() else {
        panic!("{events:?}");
    };
    // The name to type is the object name; the cluster short name stays for the check.
    assert_eq!(request.expected, "api-0");
    assert_eq!(request.short_name, "payments");
    assert!(!request.ambiguous);
    assert_eq!(request.object, pod());
    let facts = request.delete.as_ref().expect("the delete facts");
    assert_eq!(facts.uid, POD_UID);
    assert_eq!(facts.kind_name, "Pod");
    assert_eq!(facts.consequences, pod_target().consequences);
    assert!(sent(&mut host).is_empty(), "nothing else waits");
    let id = request.request;

    // A confirm carries no resolved target: the one shown is sent.
    let gate = live(&identity, &name, None);
    for wrong in ["payments", " api-0", "API-0", "api-0 "] {
        let tasks = confirm(&mut host, id, wrong, &gate);
        assert!(tasks.is_empty(), "{wrong:?}");
        let events = sent(&mut host);
        let [Event::ConfirmationRejected { code, params, .. }] = events.as_slice() else {
            panic!("{wrong:?}: {events:?}");
        };
        assert_eq!(*code, Code::ProtectedNameMismatch, "{wrong:?}");
        assert_eq!(
            params.get(param::EXPECTED).map(String::as_str),
            Some("api-0")
        );
    }
    let tasks = confirm(&mut host, id, "api-0", &gate);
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
    // A sent delete cannot be cancelled: its answer still comes.
    host.handle(&Command::CancelProtectedAction, &gate);
    host.apply(
        ProtectedInput::Delete {
            id: *delete_id,
            result: DeleteResult::Requested,
        },
        0,
    );
    assert_eq!(
        sent(&mut host),
        vec![Event::DeleteRequested {
            object: pod(),
            kind_name: "Pod".to_string(),
        }]
    );
    // A second answer of the same delete is ignored.
    host.apply(
        ProtectedInput::Delete {
            id: *delete_id,
            result: DeleteResult::Requested,
        },
        0,
    );
    assert!(sent(&mut host).is_empty());

    // The end of the session: no answer, named after the object.
    self::request(&mut host, delete_action(), &asking);
    let pending = host
        .pending()
        .map(|pending| pending.request)
        .unwrap_or_default();
    let tasks = confirm(&mut host, pending, "api-0", &gate);
    let [ProtectedTask::Delete { id, .. }] = tasks.as_slice() else {
        panic!("{tasks:?}");
    };
    host.apply(
        ProtectedInput::Delete {
            id: *id,
            result: DeleteResult::Failed {
                code: Code::DeleteNoAnswer,
                params: Params::new(),
            },
        },
        0,
    );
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
    let name = confirmation();
    let identity = confirmed();
    let resolved = Ok(pod_target());
    let asking = Gate {
        delete: Some(&resolved),
        ..live(&identity, &name, None)
    };
    let gate = live(&identity, &name, None);

    // Cancel, then confirm the old request: stale, nothing sent.
    let mut host = ProtectedHost::new();
    request(&mut host, delete_action(), &asking);
    let id = host
        .pending()
        .map(|pending| pending.request)
        .unwrap_or_default();
    host.handle(&Command::CancelProtectedAction, &gate);
    assert!(confirm(&mut host, id, "api-0", &gate).is_empty());
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::ConfirmationRejected {
            code: Code::ProtectedRequestStale,
            ..
        }]
    ));

    // Another identity, another full context or another cluster short name between the
    // request and the confirm: nothing sent.
    let other_role = IdentityStatus::Confirmed {
        user: "arn:aws:iam::123456789012:role/readonly".to_string(),
        groups: Vec::new(),
    };
    let other_context = ConfirmationName {
        context: "arn:aws:eks:us-east-1:123456789012:cluster/payments".to_string(),
        ..confirmation()
    };
    let other_short = ConfirmationName {
        short: "payments-eu".to_string(),
        expected: "payments-eu".to_string(),
        ..confirmation()
    };
    for changed in [
        live(&other_role, &name, None),
        live(&identity, &other_context, None),
        live(&identity, &other_short, None),
    ] {
        let mut host = ProtectedHost::new();
        request(&mut host, delete_action(), &asking);
        let id = host
            .pending()
            .map(|pending| pending.request)
            .unwrap_or_default();
        assert!(confirm(&mut host, id, "api-0", &changed).is_empty());
        assert_eq!(
            unavailable_code(&sent(&mut host)),
            Some(Code::ProtectedRequestStale)
        );
        assert!(host.pending().is_none());
    }

    // An unconfirmed identity, no connection, an unknown uid: no dialog.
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
                ..live(&unconfirmed, &name, None)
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
        assert!(host.pending().is_none(), "{expected}: no dialog");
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
