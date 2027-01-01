//! Smoke tests of the shared test helpers and of the model fixture format.

use crate::common;
use kd_api::{Freshness, Kind, ObjectKey};
use kd_core::model::{KeyNames, Sym, display_status};

#[test]
fn state_fixture_builds_a_state() {
    let fixture = common::state_fixture("chain/example-state.yaml");
    let now = fixture.now;
    let state = fixture.into_state();
    let pod_key = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
    let pod = state.pods.get(&pod_key).expect("pod");
    assert_eq!(display_status(pod).status, "CreateContainerConfigError");
    let secret_key = ObjectKey::namespaced(Kind::Secret, "payments", "db");
    let secret = state.secrets.get(&secret_key).expect("secret");
    assert_eq!(secret.keys, KeyNames::Known(vec![Sym::new("user")]));
    assert_eq!(
        state.freshness_for(Kind::Secret, Some("payments")),
        Freshness::Live
    );
    assert_eq!(
        state.freshness_for(Kind::ExternalSecret, Some("payments")),
        Freshness::Cache { at: now - 60_000 }
    );
    assert_eq!(
        state.freshness_for(Kind::ConfigMap, Some("payments")),
        Freshness::Untracked
    );
}

#[test]
fn yaml_objects_convert_to_json() {
    let json = common::yaml_to_json("kind: Pod\nmetadata:\n  name: a\n");
    assert_eq!(json, r#"{"kind":"Pod","metadata":{"name":"a"}}"#);
}
