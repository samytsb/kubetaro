//! The testkit scenarios, through the public API only (as a UI test uses them): each
//! one settles, shows what its table row says, and leaves no request unanswered.
#![cfg(feature = "testkit")]

use std::time::{Duration, Instant};

use kd_api::codes::CodeFamily;
use kd_api::connection::{AccessLimitReason, ConnectionState, IdentityStatus};
use kd_api::{Code, ConnectionCommand, Event, Kind};
use kd_shell::testkit::{
    DEVICE_CODE, DEVICE_URL, InProcessLive, Scenario, start_live_in_process,
    start_live_in_process_with_waker,
};
use kd_shell::{Host, HostPhase};

/// The longest wait of a step.
const STEP: Duration = Duration::from_secs(30);

/// Starts `scenario` and waits until it settled.
fn settled(scenario: Scenario) -> InProcessLive {
    let live = start_live_in_process(scenario).expect("scenario starts");
    assert!(
        live.wait_until_settled(STEP),
        "{scenario:?} did not settle: {:?}",
        live.host.status()
    );
    live
}

/// Stops the host and checks that the fake cluster answered every request.
fn finish(live: InProcessLive) {
    let unmatched = live.cluster.unmatched_requests();
    assert!(
        unmatched.is_empty(),
        "{:?}: {unmatched:?}",
        live.cluster.scenario()
    );
    live.shutdown().expect("host stops");
}

/// The failure of a failed connection.
fn failure(host: &Host) -> kd_api::connection::ConnectionFailure {
    match host.status().connection.state {
        ConnectionState::Failed { failure } => failure,
        other => panic!("not failed: {other:?}"),
    }
}

#[test]
fn healthy_serves_the_s1_story() {
    let live = settled(Scenario::Healthy);
    let status = live.host.status();
    assert_eq!(status.connection.context.as_deref(), Some("kind-s1"));
    assert_eq!(status.connection.identity.user(), Some("kind-admin"));
    assert!(status.object_count(Kind::ExternalSecret) > 0);
    assert!(status.object_count(Kind::SecretStore) > 0);
    assert!(status.connection.limits.is_empty());
    let pods = live.host.pods().load();
    assert!(
        pods.window(0, pods.row_count())
            .any(|row| row.key == kd_shell::stories::s1_pod()),
        "the S1 Pod is listed"
    );
    // Every context of the fixture is in the picker, the scenario's one current.
    let current: Vec<&str> = live
        .host
        .contexts()
        .iter()
        .filter(|context| context.current)
        .map(|context| context.name.as_str())
        .collect();
    assert_eq!(current, ["kind-s1"]);
    assert_eq!(live.host.contexts().len(), 6);
    // The store lives where the restart quarantine looks for it.
    let partitions = live
        .cluster
        .dirs()
        .cache
        .join(kd_shell::app_startup::PARTITIONS_DIR);
    assert!(
        live.host.wait_for(STEP, |_| partitions.is_dir()),
        "no partition folder at {}",
        partitions.display()
    );
    assert!(live.cluster.request_count() > 0);
    finish(live);
}

#[test]
fn approval_pending_connects_once_approved() {
    let live = settled(Scenario::ApprovalPending);
    let request = live
        .host
        .status()
        .connection
        .approval
        .expect("approval request");
    assert_eq!(request.plugin, "kd-fake-plugin");
    assert_eq!(request.context, "kind-exec");
    assert!(request.program.ends_with("bin/kd-fake-plugin"));
    assert_eq!(
        live.cluster.request_count(),
        0,
        "nothing is sent before the approval"
    );
    let Host::Live(host) = &live.host else {
        panic!("a live host");
    };
    host.answer(ConnectionCommand::ApprovePlugin {
        fingerprint: request.fingerprint,
    })
    .expect("answer sent");
    assert!(live.host.wait_for(STEP, |status| {
        status.connection.state == ConnectionState::Connected
            && status.phase == HostPhase::Live
            && status.connection.approval.is_none()
    }));
    finish(live);
}

#[test]
fn device_code_shows_the_code_until_cancelled() {
    let live = settled(Scenario::DeviceCode);
    match live.host.status().connection.state {
        ConnectionState::Interactive {
            plugin,
            url,
            device_code,
            ..
        } => {
            assert_eq!(plugin, "kubelogin");
            assert_eq!(url.as_deref(), Some(DEVICE_URL));
            assert_eq!(device_code.as_deref(), Some(DEVICE_CODE));
        }
        other => panic!("not interactive: {other:?}"),
    }
    let Host::Live(host) = &live.host else {
        panic!("a live host");
    };
    host.answer(ConnectionCommand::Cancel).expect("answer sent");
    assert!(live.host.wait_for(STEP, |status| matches!(
        status.connection.state,
        ConnectionState::Failed { .. }
    )));
    finish(live);
}

#[test]
fn plugin_timeout_offers_the_login_command() {
    let live = settled(Scenario::PluginTimeout);
    let failure = failure(&live.host);
    assert_eq!(failure.code, Code::AuthPluginTimeout);
    assert_eq!(
        failure.relogin_command.as_deref(),
        Some("gcloud auth login")
    );
    finish(live);
}

#[test]
fn expired_credentials_offer_the_aws_login() {
    let live = settled(Scenario::ExpiredCredentials);
    let failure = failure(&live.host);
    assert_eq!(failure.code, Code::AuthCredentialsExpired);
    assert_eq!(
        failure.relogin_command.as_deref(),
        Some("aws sso login --profile dev")
    );
    assert_eq!(
        failure.params.get("context").map(String::as_str),
        Some("arn:aws:eks:eu-west-1:123456789012:cluster/payments")
    );
    assert!(!failure.stderr_tail.is_empty(), "the plugin stderr is kept");
    finish(live);
}

#[test]
fn identity_different_hides_the_cache_of_alice() {
    let live = start_live_in_process(Scenario::IdentityDifferent).expect("scenario starts");
    // The first frame is the cache of the previous session (alice's).
    assert!(
        live.host.pods().load().row_count() > 0,
        "the cache is shown"
    );
    assert_eq!(
        live.host.status().connection.identity,
        IdentityStatus::Unconfirmed
    );
    assert!(live.wait_until_settled(STEP), "{:?}", live.host.status());
    assert!(matches!(
        live.host.status().connection.identity,
        IdentityStatus::Different { ref user, .. } if user == "bob"
    ));
    finish(live);
}

#[test]
fn rbac_limited_watches_namespace_by_namespace() {
    let live = settled(Scenario::RbacLimited);
    let status = live.host.status();
    let rights = status
        .connection
        .limits
        .iter()
        .find_map(|limit| match &limit.reason {
            AccessLimitReason::Rights {
                namespaces,
                params,
                can_i,
                ..
            } if limit.kind == Kind::Pod => {
                Some((namespaces.clone(), params.clone(), can_i.clone()))
            }
            _ => None,
        })
        .expect("a rights limit on Pods");
    assert_eq!(rights.0, ["payments", "web"]);
    assert_eq!(rights.1.get("user").map(String::as_str), Some("dev"));
    assert!(
        rights
            .2
            .is_some_and(|command| command.starts_with("kubectl auth can-i"))
    );
    let unreadable = status
        .connection
        .limits
        .iter()
        .find(|limit| limit.kind == Kind::ClusterSecretStore)
        .expect("ClusterSecretStores are unreadable");
    let AccessLimitReason::Unreadable { params, .. } = &unreadable.reason else {
        panic!("not unreadable: {unreadable:?}");
    };
    assert!(!params.contains_key("namespace"), "a cluster-scope refusal");
    finish(live);
}

#[test]
fn namespace_cap_is_never_a_lack_of_rights() {
    let live = settled(Scenario::NamespaceCap);
    let limits = live.host.status().connection.limits;
    assert!(
        limits
            .iter()
            .all(|limit| matches!(limit.reason, AccessLimitReason::NamespaceCap { .. })),
        "{limits:?}"
    );
    let capped = limits
        .iter()
        .find_map(|limit| match &limit.reason {
            AccessLimitReason::NamespaceCap {
                tracked,
                total,
                untracked,
            } => Some((*tracked, *total, untracked.len())),
            _ => None,
        })
        .expect("a cap");
    assert_eq!(capped.0, 2);
    assert!(capped.1 > 2);
    assert_eq!(capped.2 as u32, capped.1 - capped.0);
    finish(live);
}

#[test]
fn throttled_records_the_429_then_lists() {
    let live = settled(Scenario::Throttled);
    let status = live.host.status();
    let throttled = status
        .errors
        .iter()
        .find(|error| error.code == Code::WatchThrottled)
        .expect("a 429");
    assert_eq!(throttled.kind, Some(Kind::Pod));
    finish(live);
}

#[test]
fn store_notice_is_sent_as_an_event() {
    let live = start_live_in_process(Scenario::StoreNotice).expect("scenario starts");
    let deadline = Instant::now() + STEP;
    let mut notice = None;
    while notice.is_none() && Instant::now() < deadline {
        if let Some(message) = live.host.events().recv_timeout(Duration::from_millis(100))
            && let Event::Notice { code, params } = message.body
            && code.family() == CodeFamily::Store
        {
            notice = Some((code, params));
        }
    }
    let (code, params) = notice.expect("a store notice");
    assert_eq!(code, Code::StoreCorruptRebuilt);
    assert!(params.contains_key("path"));
    assert!(live.wait_until_settled(STEP), "{:?}", live.host.status());
    finish(live);
}

#[test]
fn a_waker_runs_and_another_context_starts_on_the_same_cluster() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&wakes);
    let live = start_live_in_process_with_waker(Scenario::Healthy, move || {
        counter.fetch_add(1, Ordering::SeqCst);
    })
    .expect("scenario starts");
    assert!(live.wait_until_settled(STEP));
    assert!(wakes.load(Ordering::SeqCst) > 0, "the waker ran");
    let (host, cluster) = live.into_parts();
    host.shutdown().expect("host stops");
    // The token of the kubeconfig never reaches the store or the data folder.
    let token = b"kd-testkit-static-token";
    for folder in [&cluster.dirs().cache, &cluster.dirs().data] {
        for bytes in files_under(folder) {
            assert!(
                !bytes.windows(token.len()).any(|window| window == token),
                "the token reached a file of {}",
                folder.display()
            );
        }
    }

    // The picker switch: the device code context, on the same folders.
    let other = cluster
        .start_context("kind-exec", None)
        .expect("another host starts");
    assert!(
        other.wait_for(STEP, |status| status.connection.approval.is_some()),
        "{:?}",
        other.status()
    );
    assert_eq!(
        other.status().connection.context.as_deref(),
        Some("kind-exec")
    );
    other.shutdown().expect("host stops");
    assert!(cluster.unmatched_requests().is_empty());
}

#[test]
fn every_scenario_has_its_own_context() {
    let contexts: std::collections::BTreeSet<&str> = Scenario::ALL
        .iter()
        .map(|scenario| scenario.context())
        .collect();
    assert!(contexts.contains("kind-s1"));
    assert_eq!(Scenario::ApprovalPending.context(), "kind-exec");
    assert_eq!(Scenario::ALL.len(), 10);
}

/// The content of every file under `folder`.
fn files_under(folder: &std::path::Path) -> Vec<Vec<u8>> {
    let mut contents = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if let Ok(bytes) = std::fs::read(&path) {
                contents.push(bytes);
            }
        }
    }
    assert!(!contents.is_empty(), "nothing stored");
    contents
}
