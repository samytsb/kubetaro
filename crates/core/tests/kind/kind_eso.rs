//! The hand-written ESO CRDs of `tests/kind/manifests/eso-crds.yaml` on a real API
//! server (the kind cluster `kd-it`): discovery serves `v1` and
//! `v1beta1` with `v1` preferred, the CRD storage version is `v1`, and the objects
//! (with the status written through the status subresource) decode in both versions,
//! without any provider value.
//!
//! Opt-in: `KD_IT_KIND=1` after `tests/kind/it.sh up` and `load` (see `kind_support`).

use std::sync::Arc;
use std::time::Duration;

use crate::kind_support;
use crate::kind_support::{KindCluster, NS_APP, events_until, object_name, summary, witnesses_in};
use kd_core::decode_eso::{decode_external_secret, decode_secret_store, preferred_version};
use kd_core::live::{ApiTransport, ResourceSpec, WatchEvent};
use kd_core::model::Interner;
use kd_core::model::eso::EsoVersion;
use kd_core::watch::{ListPriority, ListScheduler, StreamingList, WatchConfig, watch};

/// `GET path` as JSON.
async fn get_json(transport: &dyn ApiTransport, path: &str) -> serde_json::Value {
    let request = http::Request::get(path)
        .header(http::header::ACCEPT, "application/json")
        .body(Vec::new())
        .expect("request");
    let response = transport.send(request).await.expect("answer");
    assert_eq!(response.status(), 200, "{path}");
    let body = response
        .into_body()
        .collect_limited(4 * 1024 * 1024)
        .await
        .expect("body");
    serde_json::from_slice(&body).expect("JSON")
}

/// The initial list of `spec` (cluster-wide), as raw JSON objects.
async fn list(transport: Arc<dyn ApiTransport>, spec: ResourceSpec) -> Vec<String> {
    let mut stream = watch(
        transport,
        Arc::new(ListScheduler::new(6)),
        spec,
        None,
        WatchConfig {
            streaming_list: StreamingList::Auto,
            priority: ListPriority::Visible,
            ..WatchConfig::default()
        },
    );
    let events = events_until(&mut stream, Duration::from_secs(60), |event| {
        matches!(event, WatchEvent::InitDone | WatchEvent::Error(_))
    })
    .await;
    assert!(
        matches!(events.last(), Some(WatchEvent::InitDone)),
        "{}",
        summary(&events)
    );
    events
        .iter()
        .filter_map(|event| match event {
            WatchEvent::InitApplied(object) => Some(object.json().to_string()),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn eso_is_discovered_with_v1_preferred_and_stored() {
    if !kind_support::enabled("eso_is_discovered_with_v1_preferred_and_stored") {
        return;
    }
    let transport = KindCluster::admin().transport();
    let group = get_json(&*transport, "/apis/external-secrets.io").await;
    assert_eq!(group["kind"], "APIGroup");
    let versions: Vec<&str> = group["versions"]
        .as_array()
        .expect("versions")
        .iter()
        .filter_map(|version| version["version"].as_str())
        .collect();
    assert_eq!(versions, ["v1", "v1beta1"]);
    assert_eq!(group["preferredVersion"]["version"], "v1");
    for crd in [
        "externalsecrets.external-secrets.io",
        "secretstores.external-secrets.io",
        "clustersecretstores.external-secrets.io",
    ] {
        let path = format!("/apis/apiextensions.k8s.io/v1/customresourcedefinitions/{crd}");
        let body = get_json(&*transport, &path).await;
        assert_eq!(
            preferred_version(&body.to_string()).expect("storage version"),
            EsoVersion::V1,
            "{crd}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn eso_objects_decode_in_both_served_versions() {
    if !kind_support::enabled("eso_objects_decode_in_both_served_versions") {
        return;
    }
    let transport = KindCluster::admin().transport();
    for (version, expected) in [("v1", EsoVersion::V1), ("v1beta1", EsoVersion::V1beta1)] {
        let mut interner = Interner::new();
        let externals = list(
            Arc::clone(&transport),
            ResourceSpec::external_secrets(version),
        )
        .await;
        assert_eq!(externals.len(), 2, "{version}");
        for json in &externals {
            let decoded = decode_external_secret(json, &mut interner)
                .unwrap_or_else(|error| panic!("{version} {}: {error:?}", object_name(json)));
            assert_eq!(decoded.version, expected);
            assert_eq!(
                decoded.meta.namespace.as_ref().map(|sym| sym.as_str()),
                Some(NS_APP)
            );
            let ready = decoded
                .status
                .conditions
                .iter()
                .find(|condition| condition.condition_type.as_str() == "Ready")
                .unwrap_or_else(|| panic!("{version} {}: no Ready condition", object_name(json)));
            let expected_reason = match object_name(json).as_str() {
                "db" => "SecretSyncedError",
                _ => "SecretSynced",
            };
            assert_eq!(
                ready.reason.as_ref().map(|reason| reason.as_str()),
                Some(expected_reason),
                "{version} {}",
                object_name(json)
            );
            assert!(
                decoded.status.refresh_time.is_some(),
                "{version}: refreshTime"
            );
        }
        let stores = list(Arc::clone(&transport), ResourceSpec::secret_stores(version)).await;
        let cluster_stores = list(
            Arc::clone(&transport),
            ResourceSpec::cluster_secret_stores(version),
        )
        .await;
        assert_eq!((stores.len(), cluster_stores.len()), (2, 1), "{version}");
        for json in stores.iter().chain(&cluster_stores) {
            let decoded = decode_secret_store(json, &mut interner)
                .unwrap_or_else(|error| panic!("{version} {}: {error:?}", object_name(json)));
            let text = format!("{decoded:?}");
            assert!(
                witnesses_in(&text).is_empty(),
                "{version} {}: a provider value was kept",
                object_name(json)
            );
        }
    }
}
