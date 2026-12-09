//! A half-open connection against a real API server:
//! `docker pause` freezes the kind node `kd-it-control-plane` (API server included)
//! for longer than the client deadline of the watches; the kernel still holds the TCP
//! connections, so the watches see silence, not an error. Every watched scope must
//! become "possibly stale"; after `docker unpause`, they must come back live.
//!
//! This binary holds one test only: while the node is paused, no other test can talk
//! to the cluster (cargo runs test binaries one after another).
//!
//! Opt-in: `KD_IT_KIND=1` after `tests/kind/it.sh up` and `load` (see `kind_support`).

mod kind_support;

use std::process::Command;
use std::time::{Duration, Instant};

use kd_api::{Code, Freshness, Kind};
use kd_shell::{HostStatus, LiveHost};
use kind_support::{Fixture, NS_APP, STEP, admin_kubeconfig, wait_live};

/// The container of the kind node (`<cluster>-control-plane`).
const NODE_CONTAINER: &str = "kd-it-control-plane";

/// Runs `docker <action> kd-it-control-plane`.
fn docker(action: &str) {
    let output = Command::new("docker")
        .args([action, NODE_CONTAINER])
        .output()
        .expect("docker runs");
    assert!(
        output.status.success(),
        "docker {action} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Unpauses the node when dropped, so that a failing test never leaves it frozen.
struct Paused;

impl Paused {
    fn start() -> Paused {
        docker("pause");
        Paused
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["unpause", NODE_CONTAINER])
            .output();
    }
}

/// The scopes the test follows: cluster-wide Pods and ExternalSecrets, the Secrets of
/// kd-it-app.
fn followed(status: &HostStatus) -> Vec<(Kind, Option<&str>, Option<&Freshness>)> {
    [
        (Kind::Pod, None),
        (Kind::ExternalSecret, None),
        (Kind::Secret, Some(NS_APP)),
    ]
    .into_iter()
    .map(|(kind, namespace)| (kind, namespace, status.freshness(kind, namespace)))
    .collect()
}

#[test]
fn a_paused_api_server_makes_every_scope_possibly_stale_until_it_resumes() {
    if !kind_support::enabled(
        "a_paused_api_server_makes_every_scope_possibly_stale_until_it_resumes",
    ) {
        return;
    }
    let fixture = Fixture::new();
    let mut config = fixture.config(&admin_kubeconfig());
    // Client deadline: 3 s of timeoutSeconds + 2 s of margin.
    config.tuning.watch_timeout_seconds = 3;
    config.tuning.deadline_margin = Duration::from_secs(2);
    let host = LiveHost::start(config).expect("host starts");
    wait_live(&host, |status| {
        followed(status)
            .iter()
            .all(|(_, _, freshness)| *freshness == Some(&Freshness::Live))
    });

    let paused_at = Instant::now();
    let paused = Paused::start();
    let stale = host.wait_for(Duration::from_secs(45), |status| {
        followed(status)
            .iter()
            .all(|(_, _, freshness)| matches!(freshness, Some(Freshness::PossiblyStale { .. })))
    });
    let stale_after = paused_at.elapsed();
    let status = host.status();
    // Stay paused a little longer than one more client deadline.
    std::thread::sleep(Duration::from_secs(6));
    drop(paused);
    assert!(stale, "not stale after the pause: {:?}", followed(&status));
    assert!(
        status
            .errors
            .iter()
            .any(|error| error.code == Code::WatchUnreachable),
        "{:?}",
        status.errors
    );
    // The rows stay shown while stale.
    assert!(status.object_count(Kind::Pod) > 0);
    eprintln!("every scope possibly stale {stale_after:?} after the pause");

    let resumed_at = Instant::now();
    let live = host.wait_for(STEP, |status| {
        followed(status)
            .iter()
            .all(|(_, _, freshness)| *freshness == Some(&Freshness::Live))
    });
    assert!(
        live,
        "not live after the unpause: {:?}",
        followed(&host.status())
    );
    eprintln!("live again {:?} after the unpause", resumed_at.elapsed());
    eprintln!("errors: {:?}", host.status().errors);
    host.shutdown().expect("host stops");
}
