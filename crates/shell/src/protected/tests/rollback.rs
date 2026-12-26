//! The popup of the rollback of a Deployment: it is confirmed only once it says the version
//! and what changes, and what is sent is what it said.

use kd_api::rollout::RollbackFacts;

use super::*;

fn deployment() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(kd_api::resources::ResourceId::of("apps", "deployments")),
        "payments",
        "api",
    )
}

fn target() -> WriteTarget {
    WriteTarget {
        group: "apps".to_string(),
        version: "v1".to_string(),
        plural: "deployments".to_string(),
        namespace: Some("payments".to_string()),
        name: "api".to_string(),
        kind_name: "Deployment".to_string(),
        uid: "0b7c1d4e-0000-4000-8000-0000000000b1".to_string(),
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

fn facts() -> RollbackFacts {
    RollbackFacts {
        from: Some(4),
        to: 3,
        replica_set: "api-7c9".to_string(),
        images: vec!["registry.example.io/api:2.2".to_string()],
        ..RollbackFacts::default()
    }
}

fn popup(events: &[Event]) -> ConfirmationRequest {
    match events {
        [Event::ConfirmationRequired { request }] => (**request).clone(),
        other => panic!("{other:?}"),
    }
}

/// "Revenir en arrière…" names no version: the popup says which one it found, and that
/// one is sent.
#[test]
fn a_rollback_is_confirmed_only_once_its_popup_says_the_version() {
    let identity = confirmed();
    let resolved = Ok(target());
    let asking = Gate {
        write: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    let gate = live(&identity, CONTEXT);
    let action = ProtectedAction::Rollback {
        object: deployment(),
        revision: None,
    };
    let ask = Command::RequestProtectedAction {
        action: action.clone(),
    };
    for early in [true, false] {
        let mut host = ProtectedHost::new();
        let tasks = host.handle(&ask, &asking);
        let [
            ProtectedTask::ReadFacts {
                id,
                action: read,
                target: of,
            },
        ] = tasks.as_slice()
        else {
            panic!("{tasks:?}");
        };
        assert_eq!((read, of), (&action, &target()));
        let first = popup(&sent(&mut host));
        assert!(first.write.is_some_and(|facts| facts.rollback.is_none()));
        if early {
            assert!(confirm(&mut host, first.request, &gate).is_empty());
            assert_eq!(
                unavailable_code(&sent(&mut host)),
                Some(Code::ProtectedRequestStale)
            );
            continue;
        }
        host.apply(ProtectedInput::FactsRead {
            id: *id,
            result: Ok(ReadFacts::Rollback(facts())),
        });
        let read = popup(&sent(&mut host));
        assert_ne!(read.request, first.request);
        assert_eq!(read.action, action);
        assert_eq!(
            read.write.and_then(|facts| facts.rollback),
            Some(Box::new(facts()))
        );
        let tasks = confirm(&mut host, read.request, &gate);
        let [ProtectedTask::Write { target, .. }] = tasks.as_slice() else {
            panic!("{tasks:?}");
        };
        assert_eq!(target.rollback, Some(Box::new(facts())));
    }
}

#[test]
fn a_version_that_cannot_be_put_back_closes_the_popup() {
    let identity = confirmed();
    let resolved = Ok(target());
    let asking = Gate {
        write: Some(&resolved),
        ..live(&identity, CONTEXT)
    };
    for code in [
        Code::WriteRolloutPaused,
        Code::WriteRevisionGone,
        Code::WriteRevisionCurrent,
    ] {
        let mut host = ProtectedHost::new();
        let action = ProtectedAction::Rollback {
            object: deployment(),
            revision: Some(2),
        };
        let tasks = host.handle(&Command::RequestProtectedAction { action }, &asking);
        let [ProtectedTask::ReadFacts { id, .. }] = tasks.as_slice() else {
            panic!("{tasks:?}");
        };
        sent(&mut host);
        host.apply(ProtectedInput::FactsRead {
            id: *id,
            result: Err((code, Params::new())),
        });
        assert_eq!(unavailable_code(&sent(&mut host)), Some(code));
        assert!(host.pending().is_none());
    }
}
