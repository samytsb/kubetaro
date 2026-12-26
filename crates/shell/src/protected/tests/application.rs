//! The popup of an Argo CD Application that goes back to a version: it is confirmed only
//! once it says the version, its prune is off until it is turned on in it, and what is sent
//! is what it said.

use kd_api::application::DeployedVersion;

use super::*;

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
        uid: "0b7c1d4e-0000-4000-8000-0000000000a1".to_string(),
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

fn facts() -> ApplicationRollback {
    let version = |id| DeployedVersion {
        id,
        ..DeployedVersion::default()
    };
    ApplicationRollback {
        from: version(14),
        to: version(12),
    }
}

fn action() -> ProtectedAction {
    ProtectedAction::RollBackApplication {
        object: application(),
        version: 12,
        prune: false,
    }
}

fn popup(events: &[Event]) -> ConfirmationRequest {
    match events {
        [Event::ConfirmationRequired { request }] => (**request).clone(),
        other => panic!("{other:?}"),
    }
}

/// The host with the popup of [`action`] open, and the number of its read.
fn asked(resolved: &Result<WriteTarget, (Code, Params)>) -> (ProtectedHost, u64, u64) {
    let identity = confirmed();
    let gate = Gate {
        write: Some(resolved),
        ..live(&identity, CONTEXT)
    };
    let mut host = ProtectedHost::new();
    let tasks = host.handle(&Command::RequestProtectedAction { action: action() }, &gate);
    let [ProtectedTask::ReadFacts { id, .. }] = tasks.as_slice() else {
        panic!("{tasks:?}");
    };
    let id = *id;
    let first = popup(&sent(&mut host));
    assert!(first.write.is_some_and(|facts| facts.application.is_none()));
    (host, id, first.request)
}

#[test]
fn it_is_confirmed_only_once_its_popup_says_the_version() {
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let resolved = Ok(target());
    let (mut host, _, early) = asked(&resolved);
    assert!(confirm(&mut host, early, &gate).is_empty());
    assert_eq!(
        unavailable_code(&sent(&mut host)),
        Some(Code::ProtectedRequestStale)
    );

    let (mut host, read, _) = asked(&resolved);
    host.apply(ProtectedInput::FactsRead {
        id: read,
        result: Ok(ReadFacts::Application(facts())),
    });
    let said = popup(&sent(&mut host));
    assert_eq!(said.action, action(), "the prune is off");
    assert_eq!(
        said.write.and_then(|facts| facts.application),
        Some(Box::new(facts()))
    );
    // Turned on in the popup: the same popup, with a new number, and nothing is read again.
    let tasks = host.handle(
        &Command::ChangeProtectedOption {
            request: said.request,
            on: true,
        },
        &gate,
    );
    assert!(tasks.is_empty(), "{tasks:?}");
    let pruning = popup(&sent(&mut host));
    assert_ne!(pruning.request, said.request);
    let tasks = confirm(&mut host, pruning.request, &gate);
    let [ProtectedTask::Write { target, action, .. }] = tasks.as_slice() else {
        panic!("{tasks:?}");
    };
    assert_eq!(target.application, Some(Box::new(facts())));
    assert_eq!(action.option(), Some(true));
}

#[test]
fn a_refusal_closes_the_popup_and_sends_nothing() {
    let resolved = Ok(target());
    for code in [
        Code::WriteAutoSync,
        Code::WriteBeingDeleted,
        Code::WriteRevisionGone,
        Code::WriteRevisionNoSource,
        Code::WriteRevisionCurrent,
        Code::WriteSyncRunning,
    ] {
        let (mut host, read, request) = asked(&resolved);
        host.apply(ProtectedInput::FactsRead {
            id: read,
            result: Err((code, Params::new())),
        });
        assert_eq!(unavailable_code(&sent(&mut host)), Some(code));
        assert!(host.pending().is_none());
        let identity = confirmed();
        assert!(confirm(&mut host, request, &live(&identity, CONTEXT)).is_empty());
    }
}
