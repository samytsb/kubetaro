//! ESO decoders on fixtures.
//!
//! Fixtures live in `tests/fixtures/eso/` (see its README). The test `now` is
//! 2026-11-14T10:00:00Z.

use crate::common;
use kd_api::rows::EsoSyncState;
use kd_api::{Code, Kind, ObjectKey};
use kd_core::decode_eso::{
    decode_external_secret, decode_external_secret_list, decode_secret_store,
    decode_secret_store_list, preferred_version,
};
use kd_core::model::eso::{
    CreationPolicy, DataEntry, DataFromEntry, EsoVersion, ExternalSecretStatus, GeneratorRef,
    SecretTarget, SourceRef, StoreKind, StoreRef,
};
use kd_core::model::time::parse_rfc3339_millis;
use kd_core::model::{
    Condition, ConditionStatus, ExternalSecret, Interner, Meta, Pairs, SecretStore, StoreScope,
    Sym, Uid, Undecoded, sync_state,
};

/// 2026-11-14T10:00:00Z.
fn now() -> i64 {
    at("2026-11-14T10:00:00Z")
}

fn at(text: &str) -> i64 {
    parse_rfc3339_millis(text).expect("valid RFC 3339 timestamp")
}

fn external_secret(fixture: &str) -> ExternalSecret {
    let json = common::fixture_as_json(&format!("eso/{fixture}"));
    decode_external_secret(&json, &mut Interner::new()).expect("fixture decodes")
}

fn secret_store(fixture: &str) -> SecretStore {
    let json = common::fixture_as_json(&format!("eso/{fixture}"));
    decode_secret_store(&json, &mut Interner::new()).expect("fixture decodes")
}

fn store_ref(kind: StoreKind, name: &str) -> StoreRef {
    StoreRef {
        kind,
        name: Sym::new(name),
    }
}

fn ready(status: ConditionStatus, reason: &str, message: Option<&str>, since: &str) -> Condition {
    Condition {
        condition_type: Sym::new("Ready"),
        status,
        reason: Some(Sym::new(reason)),
        message: message.map(kd_core::model::RawMessage::sanitized),
        last_transition_at: Some(at(since)),
    }
}

#[test]
fn synced_external_secret_v1_keeps_every_used_field() {
    let decoded = external_secret("externalsecret-synced.yaml");
    let expected = ExternalSecret {
        meta: Meta {
            name: Sym::new("db"),
            namespace: Some(Sym::new("payments")),
            uid: Uid::parse("6f1c2b3a-4d5e-4f60-8a7b-9c0d1e2f3a4b").unwrap(),
            labels: Pairs(vec![
                (Sym::new("app.kubernetes.io/name"), Sym::new("api")),
                (Sym::new("team"), Sym::new("payments")),
            ]),
            annotations: Pairs(vec![(
                Sym::new("kubernetes.io/description"),
                Sym::new("database credentials"),
            )]),
            owner_references: Vec::new(),
            created_at: at("2026-11-01T12:00:00Z"),
            deleted_at: None,
        },
        version: EsoVersion::V1,
        store_ref: store_ref(StoreKind::SecretStore, "vault-payments"),
        target: SecretTarget {
            name: Some(Sym::new("db-credentials")),
            creation_policy: CreationPolicy::Owner,
        },
        refresh_interval_ms: Some(3_600_000),
        data: vec![
            DataEntry {
                secret_key: Sym::new("user"),
                remote_key: Some(Sym::new("payments/db")),
                source_ref: None,
            },
            DataEntry {
                secret_key: Sym::new("password"),
                remote_key: Some(Sym::new("payments/db")),
                source_ref: None,
            },
        ],
        data_from: Vec::new(),
        has_template: false,
        status: ExternalSecretStatus {
            // The message of a True condition is not kept.
            conditions: vec![ready(
                ConditionStatus::True,
                "SecretSynced",
                None,
                "2026-11-13T08:00:00Z",
            )],
            refresh_time: Some(at("2026-11-14T09:30:00Z")),
            binding_name: Some(Sym::new("db-credentials")),
        },
    };
    assert_eq!(decoded, expected);
    assert_eq!(
        decoded.meta.key(Kind::ExternalSecret),
        ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db")
    );
    assert_eq!(decoded.target_secret_name().as_str(), "db-credentials");
    assert!(decoded.maps_key("password"));
    assert!(!decoded.maps_key("token"));
    assert_eq!(sync_state(&decoded, now()), EsoSyncState::Synced);
}

#[test]
fn v1beta1_decodes_like_v1() {
    let json = common::fixture_as_json("eso/externalsecret-synced.yaml");
    let beta = json.replace("external-secrets.io/v1\"", "external-secrets.io/v1beta1\"");
    assert_ne!(json, beta);
    let decoded_beta = decode_external_secret(&beta, &mut Interner::new()).unwrap();
    assert_eq!(decoded_beta.version, EsoVersion::V1beta1);
    let decoded_v1 = external_secret("externalsecret-synced.yaml");
    assert_eq!(
        ExternalSecret {
            version: EsoVersion::V1,
            ..decoded_beta
        },
        decoded_v1
    );
}

#[test]
fn sync_error_external_secret_is_failing() {
    let decoded = external_secret("externalsecret-sync-error.yaml");
    assert_eq!(decoded.refresh_interval_ms, Some(5_400_000));
    assert_eq!(
        decoded.status.refresh_time,
        Some(at("2026-11-14T05:00:00Z"))
    );
    let ready_condition = decoded.ready_condition().unwrap();
    assert_eq!(
        *ready_condition,
        ready(
            ConditionStatus::False,
            "SecretSyncedError",
            Some("could not get secret data from provider"),
            "2026-11-14T06:15:00Z",
        )
    );
    assert_eq!(sync_state(&decoded, now()), EsoSyncState::Failing);
}

#[test]
fn data_from_and_template_set_presence_only() {
    let decoded = external_secret("externalsecret-datafrom-template.yaml");
    assert!(decoded.has_template);
    assert_eq!(
        decoded.data_from,
        vec![
            DataFromEntry { source_ref: None },
            DataFromEntry { source_ref: None }
        ]
    );
    assert!(decoded.data.is_empty());
    assert_eq!(decoded.target.name, None);
    assert_eq!(decoded.target_secret_name().as_str(), "app-config");
    assert_eq!(decoded.target.creation_policy, CreationPolicy::Merge);
    assert_eq!(
        decoded.store_ref,
        store_ref(StoreKind::ClusterSecretStore, "shared-vault")
    );
    assert_eq!(decoded.refresh_interval_ms, Some(900_000));
    assert!(decoded.meta.annotations.is_empty());
    assert_eq!(decoded.status.conditions[0].message, None);
}

#[test]
fn per_entry_source_refs_are_kept() {
    let decoded = external_secret("externalsecret-source-refs.yaml");
    assert_eq!(decoded.target.creation_policy, CreationPolicy::Orphan);
    let sources: Vec<Option<SourceRef>> = decoded
        .data
        .iter()
        .map(|entry| entry.source_ref.clone())
        .collect();
    assert_eq!(
        sources,
        vec![
            None,
            Some(SourceRef {
                store_ref: Some(store_ref(StoreKind::ClusterSecretStore, "shared-vault")),
                generator_ref: None,
            }),
            Some(SourceRef {
                store_ref: None,
                generator_ref: Some(GeneratorRef {
                    kind: Sym::new("Password"),
                    name: Sym::new("session-password"),
                }),
            }),
        ]
    );
    assert_eq!(decoded.data[1].remote_key, Some(Sym::new("shared/api")));
    assert_eq!(
        decoded.data_from,
        vec![
            DataFromEntry {
                source_ref: Some(SourceRef {
                    store_ref: None,
                    generator_ref: Some(GeneratorRef {
                        kind: Sym::new("ECRAuthorizationToken"),
                        name: Sym::new("ecr-token"),
                    }),
                }),
            },
            DataFromEntry {
                source_ref: Some(SourceRef {
                    store_ref: Some(store_ref(StoreKind::SecretStore, "vault-extra")),
                    generator_ref: None,
                }),
            },
        ]
    );
}

#[test]
fn creation_policy_none_has_no_cadence() {
    let decoded = external_secret("externalsecret-creation-none.yaml");
    assert_eq!(decoded.target.creation_policy, CreationPolicy::None);
    assert_eq!(decoded.refresh_interval_ms, Some(0));
    assert_eq!(decoded.expected_interval_ms(), None);
    assert_eq!(decoded.status.refresh_time, None);
    assert!(decoded.status.conditions.is_empty());
    assert_eq!(
        decoded.store_ref,
        store_ref(StoreKind::SecretStore, "vault-billing")
    );
    // No Ready condition yet: unknown, never "late".
    assert_eq!(sync_state(&decoded, now()), EsoSyncState::Unknown);
}

#[test]
fn unknown_enum_values_go_to_other() {
    let decoded = external_secret("externalsecret-unknown-enums.yaml");
    assert_eq!(decoded.version, EsoVersion::V1beta1);
    assert_eq!(
        decoded.store_ref.kind,
        StoreKind::Other(Sym::new("VaultDynamicStore"))
    );
    assert_eq!(
        decoded.target.creation_policy,
        CreationPolicy::Other(Sym::new("Adopt"))
    );
    assert_eq!(decoded.refresh_interval_ms, None);
    assert_eq!(decoded.expected_interval_ms(), Some(3_600_000));
    let ready_condition = decoded.ready_condition().unwrap();
    assert_eq!(
        ready_condition.status,
        ConditionStatus::Other(Sym::new("Pending"))
    );
    assert_eq!(
        ready_condition
            .message
            .as_ref()
            .map(|message| message.as_str()),
        Some("waiting for the provider")
    );
    assert_eq!(sync_state(&decoded, now()), EsoSyncState::Unknown);
}

#[test]
fn malformed_items_become_undecoded_records() {
    let json = common::fixture_as_json("eso/externalsecret-mixed.list.yaml");
    let list = decode_external_secret_list(&json, &mut Interner::new()).unwrap();
    assert_eq!(list.resource_version.as_deref(), Some("4242"));
    assert_eq!(list.items.len(), 1);
    let good = &list.items[0];
    assert_eq!(good.meta.name.as_str(), "ok");
    assert_eq!(good.version, EsoVersion::V1);
    assert_eq!(
        good.store_ref,
        store_ref(StoreKind::SecretStore, "vault-payments")
    );

    let record =
        |namespace: Option<&str>, name: &str, api_version: &str, code, path: &str| Undecoded {
            kind: Kind::ExternalSecret,
            namespace: namespace.map(Sym::new),
            name: Some(Sym::new(name)),
            api_version: Some(Sym::new(api_version)),
            code,
            json_path: path.to_string(),
        };
    let v1 = "external-secrets.io/v1";
    assert_eq!(
        list.undecoded,
        vec![
            record(
                Some("payments"),
                "broken-data",
                "external-secrets.io/v1beta1",
                Code::DecodeInvalidValue,
                "spec.data",
            ),
            record(
                Some("payments"),
                "broken-interval",
                v1,
                Code::DecodeInvalidValue,
                "spec.refreshInterval",
            ),
            record(
                Some("orders"),
                "broken-time",
                v1,
                Code::DecodeInvalidTimestamp,
                "status.refreshTime",
            ),
            record(
                None,
                "no-namespace",
                v1,
                Code::DecodeMissingField,
                "metadata.namespace",
            ),
            // Kept with its own apiVersion, so the UI can show "undecoded (v2)".
            record(
                Some("orders"),
                "future-version",
                "external-secrets.io/v2",
                Code::DecodeUnsupportedVersion,
                "apiVersion",
            ),
            record(
                Some("orders"),
                "no-store",
                v1,
                Code::DecodeMissingField,
                "spec.secretStoreRef",
            ),
        ]
    );
    // Counted per (kind, namespace) in the status bar.
    let count_in = |namespace: &str| {
        list.undecoded
            .iter()
            .filter(|record| record.scope().namespace.as_deref() == Some(namespace))
            .count()
    };
    assert_eq!(count_in("payments"), 2);
    assert_eq!(count_in("orders"), 3);
}

#[test]
fn list_of_another_kind_is_refused() {
    let json = r#"{"apiVersion":"v1","kind":"SecretList","items":[]}"#;
    let error = decode_external_secret_list(json, &mut Interner::new()).unwrap_err();
    assert_eq!(error.code, Code::DecodeUnexpectedKind);
    let error = decode_secret_store_list(json, &mut Interner::new()).unwrap_err();
    assert_eq!(error.code, Code::DecodeUnexpectedKind);
}

#[test]
fn healthy_kubernetes_store_keeps_provider_name_and_ready() {
    let store = secret_store("secretstore-kubernetes-healthy.yaml");
    assert_eq!(store.scope, StoreScope::Namespaced);
    assert_eq!(store.kind(), Kind::SecretStore);
    assert_eq!(store.version, EsoVersion::V1);
    assert_eq!(store.provider, Some(Sym::new("kubernetes")));
    assert_eq!(
        store.meta.key(Kind::SecretStore),
        ObjectKey::namespaced(Kind::SecretStore, "payments", "k8s-payments")
    );
    assert_eq!(
        store.conditions,
        vec![ready(
            ConditionStatus::True,
            "Valid",
            None,
            "2026-10-01T08:00:05Z"
        )]
    );
    assert!(!store.is_failing());
}

#[test]
fn access_denied_store_is_failing_with_sanitized_message() {
    let store = secret_store("secretstore-access-denied.yaml");
    assert_eq!(store.provider, Some(Sym::new("aws")));
    assert!(store.is_failing());
    let condition = &store.conditions[0];
    assert_eq!(condition.reason, Some(Sym::new("ValidationFailed")));
    let message = condition.message.as_ref().unwrap().as_str();
    assert!(message.contains("AccessDeniedException"), "{message}");
    assert!(!message.contains("AKIAIOSFODNN7EXAMPLE"), "{message}");
}

#[test]
fn cluster_store_fake_provider_is_cluster_scoped() {
    let store = secret_store("clustersecretstore-fake.yaml");
    assert_eq!(store.scope, StoreScope::Cluster);
    assert_eq!(store.kind(), Kind::ClusterSecretStore);
    assert_eq!(store.meta.namespace, None);
    assert_eq!(
        store.meta.key(Kind::ClusterSecretStore),
        ObjectKey::cluster(Kind::ClusterSecretStore, "fake-shared")
    );
    assert_eq!(store.provider, Some(Sym::new("fake")));
    assert!(!store.is_failing());
}

#[test]
fn cluster_store_list_uses_the_list_kind() {
    let json = common::fixture_as_json("eso/clustersecretstore.list.yaml");
    let list = decode_secret_store_list(&json, &mut Interner::new()).unwrap();
    assert_eq!(list.resource_version.as_deref(), Some("77"));
    assert_eq!(list.items.len(), 1);
    let store = &list.items[0];
    assert_eq!(store.scope, StoreScope::Cluster);
    assert_eq!(store.meta.name.as_str(), "shared-vault");
    assert_eq!(store.provider, Some(Sym::new("vault")));
    assert_eq!(
        list.undecoded,
        vec![Undecoded {
            kind: Kind::ClusterSecretStore,
            namespace: None,
            name: Some(Sym::new("broken-status")),
            api_version: Some(Sym::new("external-secrets.io/v1")),
            code: Code::DecodeInvalidValue,
            json_path: "status.conditions".to_string(),
        }]
    );
}

#[test]
fn store_without_kind_is_refused() {
    let json = common::fixture_as_json("eso/secretstore-kubernetes-healthy.yaml")
        .replace(r#""kind":"SecretStore","#, "");
    let error = decode_secret_store(&json, &mut Interner::new()).unwrap_err();
    assert_eq!(error.code, Code::DecodeMissingField);
    assert_eq!(error.json_path, "kind");
}

#[test]
fn crd_storage_version_is_preferred() {
    let version =
        |fixture: &str| preferred_version(&common::fixture_as_json(&format!("eso/{fixture}")));
    assert_eq!(version("crd-externalsecrets-v1.yaml"), Ok(EsoVersion::V1));
    assert_eq!(
        version("crd-externalsecrets-v1beta1.yaml"),
        Ok(EsoVersion::V1beta1)
    );
    assert_eq!(
        version("crd-externalsecrets-future-storage.yaml"),
        Ok(EsoVersion::V1)
    );
    let error = version("crd-externalsecrets-unsupported.yaml").unwrap_err();
    assert_eq!(error.code, Code::DecodeUnsupportedVersion);
    assert_eq!(error.json_path, "spec.versions");
}

#[test]
fn symbols_are_shared_through_the_interner() {
    let mut interner = Interner::new();
    let first = decode_external_secret(
        &common::fixture_as_json("eso/externalsecret-synced.yaml"),
        &mut interner,
    )
    .unwrap();
    let second = decode_external_secret(
        &common::fixture_as_json("eso/externalsecret-source-refs.yaml"),
        &mut interner,
    )
    .unwrap();
    let before = interner.len();
    let again = decode_external_secret(
        &common::fixture_as_json("eso/externalsecret-synced.yaml"),
        &mut interner,
    )
    .unwrap();
    assert_eq!(interner.len(), before, "no new symbol for a known object");
    assert_eq!(first, again);
    assert_eq!(first.meta.namespace, second.meta.namespace);
}
