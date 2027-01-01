//! The live host against a real API server (the kind cluster `kd-it`),
//! with the admin kubeconfig: connection, identity, ESO discovery, every watch with
//! its initial list, rows and "Why?" chains built from real kubelet messages, no
//! witness value in the state, the store files or the logs, and the deterministic 410
//! relist.
//!
//! Opt-in: `KD_IT_KIND=1` after `tests/kind/it.sh up` and `load` (see `kind_support`).

use std::time::Duration;

use crate::kind_support;
use crate::kind_support::{
    Fixture, NS_APP, NS_OTHER, STEP, admin_kubeconfig, bytes_under, chain_of, kubectl_count,
    kubectl_statuses, log_dir, pod, pod_statuses, pod_statuses_in, wait_live, witnesses_in,
};
use kd_api::chain::ChainOutcome;
use kd_api::connection::IdentityStatus;
use kd_api::{Code, Freshness, Kind};
use kd_shell::LiveHost;

/// Counts of the fixtures (tests/kind/manifests).
const EXTERNAL_SECRETS: usize = 2;
const SECRET_STORES: usize = 2;
const CLUSTER_SECRET_STORES: usize = 1;

#[test]
fn the_live_host_reads_the_real_cluster() {
    if !kind_support::enabled("the_live_host_reads_the_real_cluster") {
        return;
    }
    let fixture = Fixture::new();
    let host = LiveHost::start(fixture.config(&admin_kubeconfig())).expect("host starts");
    let pods = kubectl_count("pods", None);
    let secrets = kubectl_count("secrets", Some(NS_APP));
    let config_maps = kubectl_count("configmaps", Some(NS_APP));
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == pods
            && status.object_count(Kind::ExternalSecret) == EXTERNAL_SECRETS
            && status.object_count(Kind::SecretStore) == SECRET_STORES
            && status.object_count(Kind::ClusterSecretStore) == CLUSTER_SECRET_STORES
            && status.freshness(Kind::Secret, Some(NS_APP)) == Some(&Freshness::Live)
            && status.freshness(Kind::ConfigMap, Some(NS_APP)) == Some(&Freshness::Live)
    });
    let status = host.status();
    match &status.connection.identity {
        IdentityStatus::Confirmed { user, groups } => {
            assert_eq!(user, "kubernetes-admin");
            assert!(groups.contains(&"system:authenticated".to_string()));
        }
        other => panic!("identity: {other:?}"),
    }
    assert!(
        host.wait_for(STEP, |status| status.connection.server_version.is_some()),
        "no server version"
    );
    let version = host.status().connection.server_version.unwrap_or_default();
    assert!(version.starts_with("v1.37"), "{version}");
    assert!(!status.connection.tls_verification_disabled);
    assert!(
        status.connection.limits.is_empty(),
        "{:?}",
        status.connection.limits
    );
    assert_eq!(status.object_count(Kind::Secret), secrets);
    assert_eq!(status.object_count(Kind::ConfigMap), config_maps);
    for kind in [
        Kind::Pod,
        Kind::ExternalSecret,
        Kind::SecretStore,
        Kind::ClusterSecretStore,
    ] {
        assert_eq!(
            status.freshness(kind, None),
            Some(&Freshness::Live),
            "{kind:?}"
        );
    }
    // Secrets and ConfigMaps are watched where ExternalSecrets live, never cluster-wide.
    assert_eq!(status.freshness(Kind::Secret, None), None);
    assert_eq!(status.freshness(Kind::Secret, Some(NS_OTHER)), None);
    let undecoded: Vec<_> = status
        .objects
        .iter()
        .filter(|count| count.undecoded > 0)
        .collect();
    assert!(undecoded.is_empty(), "{undecoded:?}");
    // ESO is discovered (v1): no notice about it.
    let eso_notices: Vec<_> = status
        .errors
        .iter()
        .filter(|error| {
            matches!(
                error.code,
                Code::WatchEsoAbsent | Code::WatchEsoVersionUnsupported
            )
        })
        .collect();
    assert!(eso_notices.is_empty(), "{eso_notices:?}");

    // The Pods table prints what kubectl prints (ErrImagePull and ImagePullBackOff
    // alternate: compare again until both reads agree).
    for namespace in [NS_APP, NS_OTHER] {
        let agreed = (0..10).any(|_| {
            let same = pod_statuses_in(&host, namespace) == kubectl_statuses(namespace);
            if !same {
                std::thread::sleep(Duration::from_secs(2));
            }
            same
        });
        assert!(
            agreed,
            "{namespace}: host {:?}, kubectl {:?}",
            pod_statuses_in(&host, namespace),
            kubectl_statuses(namespace)
        );
    }

    // "Why?" chains from the real kubelet messages (scenarios S1, S2 and S3).
    for (name, rule, message) in [
        (
            "api-s1",
            Code::RuleKeyMissingSyncFailed,
            "couldn't find key password in Secret kd-it-app/db",
        ),
        (
            "api-s2",
            Code::RuleKeyUnmapped,
            "couldn't find key password in Secret kd-it-app/api-keys",
        ),
        (
            "api-s3",
            Code::RuleSecretMissing,
            "secret \"missing-db\" not found",
        ),
    ] {
        let chain = chain_of(&host, &pod(NS_APP, name));
        assert_eq!(chain.outcome, ChainOutcome::Anomaly, "{name}: {chain:#?}");
        assert_eq!(chain.tracks[0].rule, rule, "{name}: {chain:#?}");
        let messages: Vec<String> = chain
            .nodes
            .iter()
            .filter_map(|node| node.raw_message.clone())
            .collect();
        assert!(
            messages.iter().any(|raw| raw.contains(message)),
            "{name}: the kubelet message is not in the chain: {messages:?}"
        );
        assert!(chain.label.all_live, "{name}: {:?}", chain.label);
    }

    // No witness value in the state shown, the store files or the logs.
    let shown = format!("{:?} {:?}", host.status(), pod_statuses(&host));
    assert!(witnesses_in(shown.as_bytes()).is_empty(), "status or rows");
    let externals = host.external_secrets().load();
    let rows = format!(
        "{:?}",
        externals
            .window(0, externals.row_count())
            .collect::<Vec<_>>()
    );
    assert!(
        witnesses_in(rows.as_bytes()).is_empty(),
        "ExternalSecret rows"
    );
    host.shutdown().expect("host stops");
    let stored = fixture.stored_bytes();
    assert!(!stored.is_empty(), "the store was written");
    assert_eq!(witnesses_in(&stored), Vec::<String>::new(), "store files");
    let logs = bytes_under(&[log_dir().to_path_buf()]);
    assert!(!logs.is_empty(), "the logs were written");
    assert_eq!(witnesses_in(&logs), Vec::<String>::new(), "log files");
}

#[test]
fn a_compacted_config_map_watch_relists() {
    if !kind_support::enabled("a_compacted_config_map_watch_relists") {
        return;
    }
    let fixture = Fixture::new();
    let mut config = fixture.config(&admin_kubeconfig());
    // Quick resumes: the quiet ConfigMap watch of kd-it-app keeps the revision of its
    // list (no watch cache for ConfigMaps in kd-it), which etcd compacts within 20 s.
    config.tuning.watch_timeout_seconds = 2;
    config.tuning.deadline_margin = Duration::from_secs(5);
    let host = LiveHost::start(config).expect("host starts");
    wait_live(&host, |status| {
        status.freshness(Kind::ConfigMap, Some(NS_APP)) == Some(&Freshness::Live)
    });
    let relisted = host.wait_for(Duration::from_secs(120), |status| {
        status.errors.iter().any(|error| {
            error.code == Code::WatchRelist
                && error.kind == Some(Kind::ConfigMap)
                && error.namespace.as_deref() == Some(NS_APP)
        })
    });
    assert!(relisted, "no 410: {:#?}", host.status().errors);
    assert!(
        host.wait_for(STEP, |status| {
            status.freshness(Kind::ConfigMap, Some(NS_APP)) == Some(&Freshness::Live)
        }),
        "{:?}",
        host.status().scopes
    );
    let status = host.status();
    assert_eq!(
        status.object_count(Kind::ConfigMap),
        kubectl_count("configmaps", Some(NS_APP))
    );
    // The other scopes resumed with heartbeats meanwhile: still live.
    assert_eq!(status.freshness(Kind::Pod, None), Some(&Freshness::Live));
    host.shutdown().expect("host stops");
}
