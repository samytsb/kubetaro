//! The live host with the restricted ServiceAccount of the kind cluster `kd-it`: a bearer
//! token file, then the same token from the fake exec plugin (approved, then rejected).
//!
//! The ServiceAccount may list and watch Pods and ExternalSecrets in `kd-it-app` only:
//! the cluster-wide watches are refused (a real 403), the host falls back to the
//! namespace of the context and shows the "Vue limitée" limits with the
//! `kubectl auth can-i` command; ClusterSecretStores are not readable at all.
//!
//! Opt-in: `KD_IT_KIND=1` after `tests/kind/it.sh up` and `load` (see `kind_support`).

use std::time::Duration;

use crate::kind_support;
use crate::kind_support::{
    CONTEXT, Fixture, NS_APP, SA_USER, STEP, exec_kubeconfig_with_marker, kubectl_count,
    plugin_runs, pod_statuses, restricted_kubeconfig, wait_live,
};
use kd_api::connection::{AccessLimitReason, ConnectionState, IdentityStatus};
use kd_api::{Code, ConnectionCommand, Freshness, Kind};
use kd_shell::{HostStatus, LiveHost};

/// The limit of `kind`, if any.
fn limit_of(status: &HostStatus, kind: Kind) -> Option<AccessLimitReason> {
    status
        .connection
        .limits
        .iter()
        .find(|limit| limit.kind == kind)
        .map(|limit| limit.reason.clone())
}

/// Runs a `kubectl auth can-i ...` command line of a limit as the restricted
/// ServiceAccount (its kubeconfig is added in front; the command names the context)
/// and returns the answer ("yes" or "no").
fn run_can_i(command: &str) -> String {
    let mut words = command.split_whitespace();
    assert_eq!(words.next(), Some("kubectl"), "{command}");
    let output = std::process::Command::new("kubectl")
        .arg("--kubeconfig")
        .arg(restricted_kubeconfig())
        .args(words)
        .output()
        .expect("kubectl runs");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Checks what the restricted ServiceAccount sees once connected.
fn check_limited_view(host: &LiveHost) {
    let pods_in_app = kubectl_count("pods", Some(NS_APP));
    wait_live(host, |status| {
        status.object_count(Kind::Pod) == pods_in_app
            && status.object_count(Kind::ExternalSecret) == 2
            && limit_of(status, Kind::Pod).is_some()
            && limit_of(status, Kind::ExternalSecret).is_some()
            && limit_of(status, Kind::ClusterSecretStore).is_some()
    });
    let status = host.status();
    match &status.connection.identity {
        IdentityStatus::Confirmed { user, groups } => {
            assert_eq!(user, SA_USER);
            assert!(groups.contains(&"system:serviceaccounts:kd-it-app".to_string()));
        }
        other => panic!("identity: {other:?}"),
    }
    // Pods: watched in kd-it-app only, with the command to check the right.
    match limit_of(&status, Kind::Pod) {
        Some(AccessLimitReason::Rights {
            namespaces,
            code,
            params,
            can_i,
        }) => {
            assert_eq!(namespaces, vec![NS_APP.to_string()]);
            assert_eq!(code, Code::RbacForbidden);
            assert_eq!(
                can_i.as_deref(),
                Some("kubectl auth can-i list pods --all-namespaces --context=kind-kd-it")
            );
            assert!(
                params.values().any(|value| value == SA_USER),
                "the refusal names the user: {params:?}"
            );
            let command = can_i.unwrap_or_default();
            assert_eq!(run_can_i(&command), "no", "{command}");
        }
        other => panic!("Pod limit: {other:?}"),
    }
    match limit_of(&status, Kind::ExternalSecret) {
        Some(AccessLimitReason::Rights { namespaces, .. }) => {
            assert_eq!(namespaces, vec![NS_APP.to_string()]);
        }
        other => panic!("ExternalSecret limit: {other:?}"),
    }
    match limit_of(&status, Kind::ClusterSecretStore) {
        Some(AccessLimitReason::Unreadable { code, can_i, .. }) => {
            assert_eq!(code, Code::RbacForbidden);
            assert!(can_i.is_some_and(|command| command.contains("clustersecretstores")));
        }
        other => panic!("ClusterSecretStore limit: {other:?}"),
    }
    assert_eq!(
        status.freshness(Kind::Pod, Some(NS_APP)),
        Some(&Freshness::Live)
    );
    assert_eq!(
        status.freshness(Kind::ExternalSecret, Some(NS_APP)),
        Some(&Freshness::Live)
    );
    // Only the Pods of kd-it-app are shown.
    let rows = pod_statuses(host);
    assert_eq!(rows.len(), pods_in_app, "{rows:?}");
    assert!(
        rows.keys().all(|key| key.starts_with("kd-it-app/")),
        "{rows:?}"
    );
    // SecretStores and Events are refused cluster-wide and in kd-it-app too: they are
    // "non lisible", never a "Vue limitée à 1 namespace" (finding of the kind run).
    for kind in [Kind::SecretStore, Kind::Event] {
        let unreadable = host.wait_for(STEP, |status| {
            matches!(
                limit_of(status, kind),
                Some(AccessLimitReason::Unreadable { .. })
            )
        });
        assert!(unreadable, "{kind:?}: {:?}", limit_of(&host.status(), kind));
        match limit_of(&host.status(), kind) {
            Some(AccessLimitReason::Unreadable { can_i, .. }) => {
                let command = can_i.unwrap_or_default();
                assert!(
                    command.contains(&format!("--namespace={NS_APP}")),
                    "{command}"
                );
                assert_eq!(run_can_i(&command), "no", "{command}");
            }
            other => panic!("{kind:?}: {other:?}"),
        }
        let limits = host.status().connection.limits;
        assert_eq!(
            limits.iter().filter(|limit| limit.kind == kind).count(),
            1,
            "one rights limit per kind: {limits:?}"
        );
    }
    // Pods and ExternalSecrets keep their limited view.
    let status = host.status();
    assert!(matches!(
        limit_of(&status, Kind::Pod),
        Some(AccessLimitReason::Rights { .. })
    ));
    assert!(matches!(
        limit_of(&status, Kind::ExternalSecret),
        Some(AccessLimitReason::Rights { .. })
    ));
}

#[test]
fn the_restricted_service_account_gets_the_limited_view() {
    if !kind_support::enabled("the_restricted_service_account_gets_the_limited_view") {
        return;
    }
    let fixture = Fixture::new();
    let host = LiveHost::start(fixture.config(&restricted_kubeconfig())).expect("host starts");
    check_limited_view(&host);
    host.shutdown().expect("host stops");
}

#[test]
fn an_approved_exec_plugin_connects_to_the_real_server() {
    if !kind_support::enabled("an_approved_exec_plugin_connects_to_the_real_server") {
        return;
    }
    let fixture = Fixture::new();
    let marker = fixture.dir.path().join("plugin-runs");
    let kubeconfig = exec_kubeconfig_with_marker(fixture.dir.path(), &marker);
    let host = LiveHost::start(fixture.config(&kubeconfig)).expect("host starts");
    assert!(
        host.wait_for(STEP, |status| status.connection.approval.is_some()),
        "no approval asked: {:?}",
        host.connection()
    );
    assert_eq!(plugin_runs(&marker), 0, "the plugin waits for its approval");
    let request = host.connection().approval.expect("approval request");
    assert_eq!(request.context, CONTEXT);
    assert_eq!(request.plugin, "exec-plugin.sh");
    assert!(
        request.program.ends_with("tests/kind/exec-plugin.sh"),
        "{request:?}"
    );
    host.answer(ConnectionCommand::ApprovePlugin {
        fingerprint: request.fingerprint,
    })
    .expect("answer sent");
    check_limited_view(&host);
    assert!(plugin_runs(&marker) >= 1);
    host.shutdown().expect("host stops");
}

#[test]
fn a_rejected_exec_plugin_never_runs() {
    if !kind_support::enabled("a_rejected_exec_plugin_never_runs") {
        return;
    }
    let fixture = Fixture::new();
    let marker = fixture.dir.path().join("plugin-runs");
    let kubeconfig = exec_kubeconfig_with_marker(fixture.dir.path(), &marker);
    let host = LiveHost::start(fixture.config(&kubeconfig)).expect("host starts");
    assert!(host.wait_for(STEP, |status| status.connection.approval.is_some()));
    let request = host.connection().approval.expect("approval request");
    host.answer(ConnectionCommand::RejectPlugin {
        fingerprint: request.fingerprint,
    })
    .expect("answer sent");
    assert!(host.wait_for(STEP, |status| matches!(
        &status.connection.state,
        ConnectionState::Failed { failure } if failure.code == Code::AuthPluginNotApproved
    )));
    // Nothing runs it later by itself.
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(plugin_runs(&marker), 0, "the rejected plugin never ran");
    assert_eq!(host.status().object_count(Kind::Pod), 0);
    host.shutdown().expect("host stops");
}
