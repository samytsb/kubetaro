//! Leak tests of the ESO decoders.
//!
//! Witness values (`kd-witness`, base64 `a2Qtd2l0bmVzcw==`) are planted in provider
//! configurations (`spec.provider.fake.data[].value`, CA bundles, session tags), template
//! bodies, `dataFrom[].rewrite` templates, `last-applied-configuration`, True condition
//! messages and malformed values. None of them may appear in the `Debug` or serde output
//! of what the decoders return, decoded objects and undecoded records alike.

use crate::common;
use kd_core::decode_eso::{
    decode_external_secret, decode_external_secret_list, decode_secret_store,
    decode_secret_store_list,
};
use kd_core::model::Interner;

const WITNESS: &str = "kd-witness";
const WITNESS_BASE64: &str = "a2Qtd2l0bmVzcw==";

/// Fails when `output` holds a witness, naming `what` was checked.
fn assert_no_witness(what: &str, output: &str) {
    assert!(
        !output.contains(WITNESS),
        "{what} leaks the witness: {output}"
    );
    assert!(
        !output.contains(WITNESS_BASE64),
        "{what} leaks the base64 witness: {output}"
    );
}

/// Reads a fixture and checks that it really holds a witness, so that a test never
/// passes on a fixture that lost its witness.
fn fixture_with_witness(fixture: &str) -> String {
    let json = common::fixture_as_json(&format!("eso/{fixture}"));
    assert!(
        json.contains(WITNESS) || json.contains(WITNESS_BASE64),
        "{fixture} holds no witness"
    );
    json
}

/// Checks the `Debug` and serde forms of a decoded value.
fn assert_value_has_no_witness<T: std::fmt::Debug + serde::Serialize>(what: &str, value: &T) {
    assert_no_witness(&format!("{what} (Debug)"), &format!("{value:?}"));
    assert_no_witness(&format!("{what} (Debug, pretty)"), &format!("{value:#?}"));
    let json = serde_json::to_string(value).expect("serializable");
    assert_no_witness(&format!("{what} (serde)"), &json);
}

#[test]
fn external_secret_fixtures_leak_no_witness() {
    for fixture in [
        "externalsecret-synced.yaml",
        "externalsecret-datafrom-template.yaml",
    ] {
        let json = fixture_with_witness(fixture);
        let decoded = decode_external_secret(&json, &mut Interner::new()).unwrap();
        assert_value_has_no_witness(fixture, &decoded);
    }
}

#[test]
fn store_fixtures_leak_no_provider_value() {
    for fixture in [
        "secretstore-kubernetes-healthy.yaml",
        "secretstore-access-denied.yaml",
        "clustersecretstore-fake.yaml",
    ] {
        let json = fixture_with_witness(fixture);
        let decoded = decode_secret_store(&json, &mut Interner::new()).unwrap();
        assert_value_has_no_witness(fixture, &decoded);
    }
}

#[test]
fn undecoded_records_leak_no_witness() {
    let json = fixture_with_witness("externalsecret-mixed.list.yaml");
    let list = decode_external_secret_list(&json, &mut Interner::new()).unwrap();
    assert_eq!(list.undecoded.len(), 6);
    assert_value_has_no_witness("ExternalSecret list items", &list.items);
    assert_value_has_no_witness("ExternalSecret undecoded records", &list.undecoded);

    let json = fixture_with_witness("clustersecretstore.list.yaml");
    let list = decode_secret_store_list(&json, &mut Interner::new()).unwrap();
    assert_eq!(list.undecoded.len(), 1);
    assert_value_has_no_witness("store list items", &list.items);
    assert_value_has_no_witness("store undecoded records", &list.undecoded);
}

#[test]
fn errors_leak_no_witness() {
    // A provider that is not a map, a template that is fine, a bad interval: the error
    // keeps a code and a path, never the serde text that quotes the value.
    let cases = [
        r#"{"apiVersion":"external-secrets.io/v1","kind":"SecretStore",
            "metadata":{"name":"s","namespace":"n"},"spec":{"provider":"kd-witness"}}"#,
        r#"{"apiVersion":"external-secrets.io/v1","kind":"SecretStore",
            "metadata":{"name":"s","namespace":"n"},
            "status":{"conditions":[{"type":"Ready","lastTransitionTime":"kd-witness"}]}}"#,
    ];
    for json in cases {
        let error = decode_secret_store(json, &mut Interner::new()).unwrap_err();
        assert_no_witness("store error", &format!("{error:?} {error}"));
    }
    let external_secret_cases = [
        r#"{"apiVersion":"external-secrets.io/v1","metadata":{"name":"e","namespace":"n"},
            "spec":{"refreshInterval":"kd-witness"}}"#,
        r#"{"apiVersion":"external-secrets.io/v1","metadata":{"name":"e","namespace":"n"},
            "spec":{"data":[{"secretKey":["a2Qtd2l0bmVzcw=="]}]}}"#,
        r#"{"apiVersion":"external-secrets.io/v1","metadata":{"name":"e","namespace":"n"},
            "status":{"refreshTime":"a2Qtd2l0bmVzcw=="}}"#,
    ];
    for json in external_secret_cases {
        let error = decode_external_secret(json, &mut Interner::new()).unwrap_err();
        assert_no_witness("ExternalSecret error", &format!("{error:?} {error}"));
    }
}

#[test]
fn provider_configuration_of_any_shape_is_skipped() {
    // Witnesses as strings, numbers in arrays, nested maps and keys below the provider.
    let providers = [
        r#"{"fake":{"data":[{"key":"/a","value":"kd-witness"},{"key":"/b","valueMap":{"k":"a2Qtd2l0bmVzcw=="}}]}}"#,
        r#"{"vault":{"auth":{"kd-witness":{"token":"a2Qtd2l0bmVzcw=="}},"ports":[1,2,"kd-witness"]}}"#,
        r#"{"webhook":{"url":"https://x/kd-witness","body":"{\"t\":\"a2Qtd2l0bmVzcw==\"}"}}"#,
        r#"{"aws":{},"kd-witness":{"value":"a2Qtd2l0bmVzcw=="}}"#,
    ];
    for provider in providers {
        let json = format!(
            r#"{{"apiVersion":"external-secrets.io/v1","kind":"ClusterSecretStore",
                "metadata":{{"name":"shared"}},"spec":{{"provider":{provider}}}}}"#
        );
        let store = decode_secret_store(&json, &mut Interner::new()).unwrap();
        assert!(store.provider.is_some());
        assert_value_has_no_witness(provider, &store);
    }
}

#[test]
fn template_and_rewrite_bodies_are_skipped() {
    let json = r#"{
        "apiVersion": "external-secrets.io/v1",
        "kind": "ExternalSecret",
        "metadata": {"name": "e", "namespace": "n"},
        "spec": {
            "secretStoreRef": {"name": "s"},
            "target": {"template": {
                "data": {"kd-witness": "a2Qtd2l0bmVzcw=="},
                "templateFrom": [{"literal": "kd-witness"}],
                "metadata": {"annotations": {"a": "kd-witness"}}
            }},
            "data": [{"secretKey": "k", "remoteRef": {"key": "r", "property": "kd-witness"}}],
            "dataFrom": [{"rewrite": [{"transform": {"template": "kd-witness"}}],
                          "find": {"name": {"regexp": "a2Qtd2l0bmVzcw=="}}}]
        }
    }"#;
    let decoded = decode_external_secret(json, &mut Interner::new()).unwrap();
    assert!(decoded.has_template);
    assert_eq!(decoded.data_from.len(), 1);
    assert_value_has_no_witness("template and rewrite", &decoded);
}
