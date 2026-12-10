//! A restart of the real API server: the kube-apiserver container of the kind node
//! `kd-it-control-plane` is stopped with `crictl stop`, and the kubelet starts it again
//! (static Pod). The watches lose their connections, the scopes become "possibly stale",
//! and once the server answers again they resume (or relist) and come back live with the
//! same objects. A starting server may refuse for a moment (its RBAC caches are not
//! synced yet): no kind stays in its per-namespace fallback, and no access limit stays.
//!
//! This binary holds one test only: while the API server restarts, no other test can
//! talk to the cluster (cargo runs test binaries one after another).
//!
//! Opt-in: `KD_IT_KIND=1` after `tests/kind/it.sh up` and `load` (see `kind_support`).

mod kind_support;

use std::process::Command;
use std::time::{Duration, Instant};

use kd_api::connection::IdentityStatus;
use kd_api::{Freshness, Kind};
use kd_shell::{HostStatus, LiveHost};
use kind_support::{Fixture, NS_APP, admin_kubeconfig, kubectl_count, wait_live};

/// The container of the kind node.
const NODE_CONTAINER: &str = "kd-it-control-plane";

/// `docker exec kd-it-control-plane crictl <args>`; returns stdout.
fn crictl(args: &[&str]) -> String {
    let output = Command::new("docker")
        .args(["exec", NODE_CONTAINER, "crictl"])
        .args(args)
        .output()
        .expect("docker runs");
    assert!(
        output.status.success(),
        "crictl {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// The id of the running kube-apiserver container.
fn api_server_container() -> String {
    crictl(&["ps", "--name", "kube-apiserver", "--state", "Running", "-q"])
}

/// The scopes the test follows.
fn followed(status: &HostStatus) -> Vec<(Kind, Option<&str>, Option<&Freshness>)> {
    [
        (Kind::Pod, None),
        (Kind::ExternalSecret, None),
        (Kind::Secret, Some(NS_APP)),
        (Kind::ConfigMap, Some(NS_APP)),
    ]
    .into_iter()
    .map(|(kind, namespace)| (kind, namespace, status.freshness(kind, namespace)))
    .collect()
}

/// Whether every followed scope is live.
fn all_live(status: &HostStatus) -> bool {
    followed(status)
        .iter()
        .all(|(_, _, freshness)| *freshness == Some(&Freshness::Live))
}

#[test]
fn the_live_host_survives_an_api_server_restart() {
    if !kind_support::enabled("the_live_host_survives_an_api_server_restart") {
        return;
    }
    let fixture = Fixture::new();
    let mut config = fixture.config(&admin_kubeconfig());
    config.tuning.watch_timeout_seconds = 5;
    config.tuning.deadline_margin = Duration::from_secs(3);
    let host = LiveHost::start(config).expect("host starts");
    let pods = kubectl_count("pods", None);
    wait_live(&host, |status| {
        all_live(status) && status.object_count(Kind::Pod) == pods
    });

    let before = api_server_container();
    assert!(!before.is_empty(), "no running kube-apiserver container");
    let stopped_at = Instant::now();
    crictl(&["stop", &before]);
    let stale = host.wait_for(Duration::from_secs(60), |status| {
        followed(status)
            .iter()
            .any(|(_, _, freshness)| matches!(freshness, Some(Freshness::PossiblyStale { .. })))
    });
    assert!(
        stale,
        "no scope became stale: {:?}",
        followed(&host.status())
    );
    eprintln!(
        "a scope became stale {:?} after the stop",
        stopped_at.elapsed()
    );

    // The kubelet starts a new container; wait until the server answers kubectl.
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        let restarted = api_server_container();
        let answers = Command::new("kubectl")
            .arg("--kubeconfig")
            .arg(admin_kubeconfig())
            .args([
                "--context",
                kind_support::CONTEXT,
                "get",
                "--raw",
                "/readyz",
            ])
            .output()
            .is_ok_and(|output| output.status.success());
        if !restarted.is_empty() && restarted != before && answers {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the API server did not come back"
        );
        std::thread::sleep(Duration::from_secs(2));
    }
    eprintln!(
        "the API server answers {:?} after the stop",
        stopped_at.elapsed()
    );

    let back = Instant::now();
    let live = host.wait_for(Duration::from_secs(120), all_live);
    assert!(live, "not live again: {:?}", followed(&host.status()));
    eprintln!(
        "every scope live {:?} after the server came back",
        back.elapsed()
    );
    // A refusal of the starting server put no kind for good in its per-namespace
    // fallback: no "Vue limitée" or "non lisible" stays.
    let unlimited = host.wait_for(Duration::from_secs(120), |status| {
        status.connection.limits.is_empty()
    });
    assert!(
        unlimited,
        "limits stay: {:?}",
        host.status().connection.limits
    );
    eprintln!(
        "no access limit {:?} after the server came back",
        back.elapsed()
    );
    let status = host.status();
    assert_eq!(status.object_count(Kind::Pod), kubectl_count("pods", None));
    assert_eq!(status.object_count(Kind::ExternalSecret), 2);
    assert!(
        matches!(&status.connection.identity, IdentityStatus::Confirmed { user, .. } if user == "kubernetes-admin"),
        "{:?}",
        status.connection.identity
    );
    eprintln!("errors: {:?}", status.errors);
    host.shutdown().expect("host stops");
}
