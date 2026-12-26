//! Fixture data of the protected actions and of the values of a Secret, for the tests
//! and their headless renders: an EKS context connected with a confirmed identity, the
//! Secret `payments/db-credentials` of [`crate::fixture::secret_detail`] and the Pod of
//! [`crate::fixture::pod_detail`]. The Secret values are fake (witness strings).

use kd_api::connection::{ConnectionState, IdentityStatus};
use kd_api::debug_shell::{DebugFacts, DebugRead};
use kd_api::detail::{DetailTab, KeyList};
use kd_api::protected::{
    ConfirmationRequest, DeleteConsequence, DeleteFacts, ExecFacts, ExecShellChoice,
    ProtectedAction, SyncFacts, WriteFacts, WriteNote,
};
use kd_api::resources::ResourceId;
use kd_api::secret_values::{RevealedEncoding, RevealedValue, SecretValue};
use kd_api::{Code, Kind, ObjectKey, Params, codes::param};
use secrecy::SecretString;

use std::time::Instant;

use super::{ConfirmButton, ConfirmPopup};
use crate::fixture::{DETAIL_APP_CONTAINER, DETAIL_NAMESPACE};
use crate::secret_values::{SecretValuesData, ValuesState};
use crate::source::Fixture;
use crate::state::{CLICK_GUARD, Clock, UiState};

/// The context of the fixtures: an EKS ARN.
pub const CONTEXT: &str = "arn:aws:eks:eu-west-1:123456789012:cluster/payments";

/// The confirmed identity.
pub const IDENTITY: &str = "arn:aws:iam::123456789012:role/platform-oncall";

/// A fake value of the key `password` (never a real secret).
pub const FAKE_VALUE: &str = "kd-fake-value-s3cr3t";

/// A fake value of the key `username`.
pub const FAKE_USERNAME: &str = "kd-fake-user";

/// The Secret of the fixtures.
pub fn secret_key() -> ObjectKey {
    ObjectKey::namespaced(Kind::Secret, DETAIL_NAMESPACE, "db-credentials")
}

/// The Pod of the fixtures.
pub fn exec_pod() -> ObjectKey {
    crate::fixture::detail_pod()
}

/// A Secret value of `text` (fixtures and tests only).
pub fn value(encoding: RevealedEncoding, text: &str) -> RevealedValue {
    RevealedValue::new(encoding, SecretString::from(text.to_string()))
}

/// The key `key` and its value `text`.
pub fn secret_value(key: &str, encoding: RevealedEncoding, text: &str) -> SecretValue {
    SecretValue {
        key: key.to_string(),
        value: value(encoding, text),
    }
}

/// The popup of an exec into the app container of the Pod.
pub fn exec_confirmation(request: u64) -> ConfirmationRequest {
    let action = ProtectedAction::Exec {
        pod: exec_pod(),
        container: DETAIL_APP_CONTAINER.to_string(),
        shell: ExecShellChoice::Settings,
        language: "fr".to_string(),
    };
    ConfirmationRequest {
        exec: Some(ExecFacts {
            program: Some(String::from("sh")),
            debug: None,
            connected: true,
            kubectl: true,
        }),
        ..confirmation(request, action)
    }
}

/// The popup of a debug container beside the app container of the Pod, whose read gave `pod`.
pub fn debug_confirmation(request: u64, pod: DebugRead) -> ConfirmationRequest {
    let action = ProtectedAction::Exec {
        pod: exec_pod(),
        container: DETAIL_APP_CONTAINER.to_string(),
        shell: ExecShellChoice::KubectlDebug,
        language: "fr".to_string(),
    };
    ConfirmationRequest {
        exec: Some(ExecFacts {
            program: None,
            debug: Some(DebugFacts {
                restricted: false,
                pod,
            }),
            connected: true,
            kubectl: true,
        }),
        ..confirmation(request, action)
    }
}

/// The popup of `action`, request `request`.
pub fn confirmation(request: u64, action: ProtectedAction) -> ConfirmationRequest {
    ConfirmationRequest {
        request,
        context: CONTEXT.to_string(),
        namespace: action.namespace().map(str::to_string),
        object: action.object().clone(),
        action,
        identity: IDENTITY.to_string(),
        delete: None,
        edit: None,
        write: None,
        exec: None,
    }
}

/// `ui` with the popup of request `request` open for as long as its guard (the clock
/// set there), "Annuler" focused, nothing sent: its action button takes a press.
pub fn popup_open(mut ui: UiState, request: u64) -> UiState {
    let opened = Instant::now();
    ui.clock = Clock::Fixed(opened + CLICK_GUARD);
    ui.protected.popup = ConfirmPopup {
        request: Some(request),
        opened_at: Some(opened),
        focus: Some(ConfirmButton::Cancel),
        ..ConfirmPopup::default()
    };
    ui
}

/// The uid shown in the delete popups of the fixtures.
pub const DELETE_UID: &str = "6f1c2a9e-3b4d-4e5f-8a7b-9c0d1e2f3a4b";

/// The popup of the delete of `object` (its Kubernetes kind `kind_name`), with what
/// deleting it does.
pub fn delete_confirmation(
    request: u64,
    object: ObjectKey,
    kind_name: &str,
    consequences: Vec<DeleteConsequence>,
) -> ConfirmationRequest {
    let action = ProtectedAction::Delete {
        object: object.clone(),
    };
    ConfirmationRequest {
        delete: Some(DeleteFacts {
            kind_name: kind_name.to_string(),
            uid: DELETE_UID.to_string(),
            consequences,
        }),
        ..confirmation(request, action)
    }
}

/// The uid shown in the scale and restart popups of the fixtures.
pub const WRITE_UID: &str = "0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d";

/// The Deployment `payments/api`.
pub fn deployment() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("apps", "deployments")),
        DETAIL_NAMESPACE,
        "api",
    )
}

/// The popup of the scale of [`deployment`] to `replicas`, the app holding `held`
/// replicas and `notes` about it.
pub fn scale_confirmation(
    request: u64,
    held: Option<u32>,
    replicas: u32,
    notes: Vec<WriteNote>,
) -> ConfirmationRequest {
    let action = ProtectedAction::Scale {
        object: deployment(),
        replicas,
    };
    ConfirmationRequest {
        write: Some(WriteFacts {
            kind_name: "Deployment".to_string(),
            uid: WRITE_UID.to_string(),
            replicas: held,
            job: None,
            sync: None,
            rollback: None,
            application: None,
            finalizer: None,
            rollout: None,
            policy: None,
            notes,
        }),
        ..confirmation(request, action)
    }
}

/// The popup of the restart of [`deployment`].
pub fn restart_confirmation(request: u64) -> ConfirmationRequest {
    let action = ProtectedAction::Restart {
        object: deployment(),
    };
    ConfirmationRequest {
        write: Some(WriteFacts {
            kind_name: "Deployment".to_string(),
            uid: WRITE_UID.to_string(),
            replicas: Some(3),
            job: None,
            sync: None,
            rollback: None,
            application: None,
            finalizer: None,
            rollout: None,
            policy: None,
            notes: Vec::new(),
        }),
        ..confirmation(request, action)
    }
}

/// The Pod `payments/api-0`, owned by nothing.
pub fn bare_pod() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, DETAIL_NAMESPACE, "api-0")
}

/// The Pod `payments/api-7d9f8b6c5-x2x4k`, managed by the ReplicaSet `api-7d9f8b6c5`.
pub fn owned_pod() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, DETAIL_NAMESPACE, "api-7d9f8b6c5-x2x4k")
}

/// The consequences of deleting [`owned_pod`].
pub fn owned_pod_consequences() -> Vec<DeleteConsequence> {
    vec![DeleteConsequence::Recreated {
        owner_kind: "ReplicaSet".to_string(),
        owner_name: "api-7d9f8b6c5".to_string(),
    }]
}

/// The Namespace `payments` (cluster-scoped).
pub fn namespace_object() -> ObjectKey {
    ObjectKey::cluster(
        Kind::Resource(kd_api::resources::ResourceId::of("", "namespaces")),
        DETAIL_NAMESPACE,
    )
}

/// The consequences of deleting [`namespace_object`].
pub fn namespace_consequences() -> Vec<DeleteConsequence> {
    vec![DeleteConsequence::Namespace {
        name: DETAIL_NAMESPACE.to_string(),
    }]
}

/// A fixture showing `detail`, connected to [`CONTEXT`] as [`IDENTITY`].
pub fn live_fixture(detail: kd_api::DetailView) -> Fixture {
    let mut fixture = crate::fixture::detail_fixture(detail);
    let connection = &mut fixture.status.connection;
    connection.context = Some(CONTEXT.to_string());
    connection.state = ConnectionState::Connected;
    connection.identity = IdentityStatus::Confirmed {
        user: IDENTITY.to_string(),
        groups: Vec::new(),
    };
    fixture
}

/// The live fixture of the Secret detail (keys `password` and `username`).
pub fn secret_fixture() -> Fixture {
    live_fixture(crate::fixture::secret_detail(KeyList::Known(vec![
        "password".to_string(),
        "username".to_string(),
    ])))
}

/// The UI state of the Secret detail, on its Overview tab.
pub fn secret_ui() -> UiState {
    crate::fixture::detail_ui(secret_key(), DetailTab::Overview)
}

/// The Secret fixture in `state` ("Afficher les valeurs" pressed, then the answer).
pub fn values_fixture(state: ValuesState) -> Fixture {
    let mut fixture = secret_fixture();
    fixture.data.secret_values = Some(SecretValuesData {
        secret: secret_key(),
        state,
    });
    fixture
}

/// The Secret fixture with its values shown: `password` as `text` in `encoding`, then
/// `username` as [`FAKE_USERNAME`].
pub fn shown_fixture(encoding: RevealedEncoding, text: &str) -> Fixture {
    values_fixture(ValuesState::Shown {
        values: vec![
            secret_value("password", encoding, text),
            secret_value("username", RevealedEncoding::Text, FAKE_USERNAME),
        ],
    })
}

/// The `kubectl auth can-i` command of a refused read of the Secret.
pub const CAN_I_COMMAND: &str = "kubectl auth can-i get secrets --namespace=payments --context=arn:aws:eks:eu-west-1:123456789012:cluster/payments";

/// The Secret fixture with the read of its values refused (403).
pub fn forbidden_fixture() -> Fixture {
    let secret = secret_key();
    let mut params = Params::new();
    for (name, value) in [
        (param::NAMESPACE, DETAIL_NAMESPACE),
        (param::NAME, secret.name.as_str()),
        (param::USER, IDENTITY),
        (param::COMMAND, CAN_I_COMMAND),
    ] {
        params.insert(name.to_string(), value.to_string());
    }
    values_fixture(ValuesState::Failed {
        code: Code::RevealForbidden,
        params,
    })
}

/// The uid shown in the cordon, suspend and trigger popups of the fixtures.
pub const NODE_CRON_UID: &str = "7d2e4f60-1a2b-4c3d-8e9f-0a1b2c3d4e5f";

/// The Job a trigger of [`cron_job`] creates in the fixtures.
pub const TRIGGERED_JOB: &str = "backup-manual-tq6nvk";

/// The Node `worker-1` (cluster-scoped).
pub fn node() -> ObjectKey {
    ObjectKey::cluster(Kind::Resource(ResourceId::of("", "nodes")), "worker-1")
}

/// The CronJob `payments/backup`.
pub fn cron_job() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("batch", "cronjobs")),
        DETAIL_NAMESPACE,
        "backup",
    )
}

/// The popup of a cordon, a suspend or a trigger `action` of request `request`: the
/// Kubernetes kind `kind_name`, [`NODE_CRON_UID`], the Job of a trigger
/// ([`TRIGGERED_JOB`]) and `notes`.
pub fn write_confirmation(
    request: u64,
    action: ProtectedAction,
    kind_name: &str,
    notes: Vec<WriteNote>,
) -> ConfirmationRequest {
    let job = matches!(action, ProtectedAction::Trigger { .. }).then(|| TRIGGERED_JOB.to_string());
    ConfirmationRequest {
        write: Some(WriteFacts {
            kind_name: kind_name.to_string(),
            uid: NODE_CRON_UID.to_string(),
            replicas: None,
            job,
            sync: None,
            rollback: None,
            application: None,
            finalizer: None,
            rollout: None,
            policy: None,
            notes,
        }),
        ..confirmation(request, action)
    }
}

/// The Argo CD Application `argocd/shop`.
pub fn application() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("argoproj.io", "applications")),
        "argocd",
        "shop",
    )
}

/// The Certificate `payments/web`.
pub fn certificate() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("cert-manager.io", "certificates")),
        DETAIL_NAMESPACE,
        "web",
    )
}

/// The popup of the sync of [`application`], with or without `prune`; `facts`: what the
/// host read of it, none while it reads.
pub fn sync_confirmation(
    request: u64,
    prune: bool,
    facts: Option<SyncFacts>,
) -> ConfirmationRequest {
    let action = ProtectedAction::Sync {
        object: application(),
        prune,
    };
    let mut confirmation = write_confirmation(request, action, "Application", Vec::new());
    if let Some(write) = confirmation.write.as_mut() {
        write.sync = facts;
    }
    confirmation
}

/// The popup of the drain of [`node`], request `request` (no facts: the host sends
/// nothing to the cluster for it).
pub fn drain_confirmation(request: u64) -> ConfirmationRequest {
    confirmation(
        request,
        ProtectedAction::Drain {
            object: node(),
            language: "fr".to_string(),
        },
    )
}
