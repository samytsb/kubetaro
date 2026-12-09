//! Fixture data of the protected actions, for the tests and their headless renders:
//! an EKS context connected with a confirmed identity, the Secret
//! `payments/db-credentials` of [`crate::fixture::secret_detail`] and the Pod of
//! [`crate::fixture::pod_detail`]. The revealed values are fake (witness strings).

use kd_api::connection::{ConnectionState, IdentityStatus};
use kd_api::detail::{DetailTab, KeyList};
use kd_api::protected::{
    ConfirmationRequest, DeleteConsequence, DeleteFacts, ExecShellChoice, ProtectedAction,
    REVEAL_LIFETIME_MS, RevealedEncoding, RevealedValue,
};
use kd_api::{Code, Kind, ObjectKey, Params, codes::param};
use secrecy::SecretString;

use super::{RevealState, RevealView};
use crate::fixture::{DETAIL_APP_CONTAINER, DETAIL_NAMESPACE, NOW};
use crate::source::Fixture;
use crate::state::UiState;

/// The context of the fixtures: an EKS ARN, whose short name is `payments`.
pub const CONTEXT: &str = "arn:aws:eks:eu-west-1:123456789012:cluster/payments";

/// The short name of [`CONTEXT`].
pub const SHORT_NAME: &str = "payments";

/// The confirmed identity.
pub const IDENTITY: &str = "arn:aws:iam::123456789012:role/platform-oncall";

/// A fake value shown in the reveal box (never a real secret).
pub const FAKE_VALUE: &str = "kd-fake-value-s3cr3t";

/// The Secret of the fixtures.
pub fn reveal_secret() -> ObjectKey {
    ObjectKey::namespaced(Kind::Secret, DETAIL_NAMESPACE, "db-credentials")
}

/// The Pod of the fixtures.
pub fn exec_pod() -> ObjectKey {
    crate::fixture::detail_pod()
}

/// A revealed value of `text` (fixtures and tests only).
pub fn revealed(encoding: RevealedEncoding, text: &str) -> RevealedValue {
    RevealedValue::new(encoding, SecretString::from(text.to_string()))
}

/// The dialog of "Révéler la clé password", request `request`.
pub fn reveal_confirmation(request: u64) -> ConfirmationRequest {
    let action = ProtectedAction::RevealKey {
        secret: reveal_secret(),
        key: "password".to_string(),
    };
    confirmation(request, action, false)
}

/// The dialog of an exec into the app container of the Pod.
pub fn exec_confirmation(request: u64) -> ConfirmationRequest {
    let action = ProtectedAction::Exec {
        pod: exec_pod(),
        container: DETAIL_APP_CONTAINER.to_string(),
        shell: ExecShellChoice::Settings,
        language: "fr".to_string(),
    };
    confirmation(request, action, false)
}

/// A dialog for `action`; `ambiguous`: another context has the same short name, the
/// full name is expected.
pub fn confirmation(request: u64, action: ProtectedAction, ambiguous: bool) -> ConfirmationRequest {
    let expected = if ambiguous { CONTEXT } else { SHORT_NAME };
    ConfirmationRequest {
        request,
        context: CONTEXT.to_string(),
        short_name: SHORT_NAME.to_string(),
        expected: expected.to_string(),
        ambiguous,
        namespace: action.namespace().map(str::to_string),
        object: action.object().clone(),
        action,
        identity: IDENTITY.to_string(),
        delete: None,
    }
}

/// The uid shown in the delete dialogs of the fixtures.
pub const DELETE_UID: &str = "6f1c2a9e-3b4d-4e5f-8a7b-9c0d1e2f3a4b";

/// The dialog of the delete of `object` (its Kubernetes kind `kind_name`), with what
/// deleting it does: the name to type is the object name.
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
        expected: object.name.clone(),
        ambiguous: false,
        delete: Some(DeleteFacts {
            kind_name: kind_name.to_string(),
            uid: DELETE_UID.to_string(),
            consequences,
        }),
        ..confirmation(request, action, false)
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
pub fn reveal_ui() -> UiState {
    crate::fixture::detail_ui(reveal_secret(), DetailTab::Overview)
}

/// The Secret fixture with the value of `password` shown for 30 s from now.
pub fn shown_fixture(encoding: RevealedEncoding, text: &str) -> Fixture {
    let mut fixture = secret_fixture();
    fixture.data.protected.reveal = Some(RevealView {
        secret: reveal_secret(),
        key: "password".to_string(),
        state: RevealState::Shown {
            value: revealed(encoding, text),
            expires_at: NOW + REVEAL_LIFETIME_MS,
        },
    });
    fixture
}

/// The Secret fixture with the reveal of `password` refused (403).
pub fn forbidden_fixture() -> Fixture {
    let mut fixture = secret_fixture();
    let secret = reveal_secret();
    let mut params = Params::new();
    for (name, value) in [
        (param::NAMESPACE, DETAIL_NAMESPACE),
        (param::NAME, secret.name.as_str()),
        (param::KEY, "password"),
        (param::USER, IDENTITY),
        (
            param::COMMAND,
            "kubectl auth can-i get secrets --namespace=payments --context=arn:aws:eks:eu-west-1:123456789012:cluster/payments",
        ),
    ] {
        params.insert(name.to_string(), value.to_string());
    }
    fixture.data.protected.reveal = Some(RevealView {
        secret,
        key: "password".to_string(),
        state: RevealState::Failed {
            code: Code::RevealForbidden,
            params,
        },
    });
    fixture
}
