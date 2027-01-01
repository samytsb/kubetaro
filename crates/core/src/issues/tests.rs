//! Unit tests of the issue list: grouping, the ReplicaSet fold, severities, Warning
//! Events, the phase-2 merge, the chain budget, the recompute throttle and "Resolved
//! today".

use kd_api::chain::Certainty;
use kd_api::issues::{
    ISSUES_INTERVAL_MS, ISSUES_REFRESH_MS, IssueArea, IssueReason, IssueSeverity, IssueSource,
};
use kd_api::overview::{
    ApplicationCounts, ApplicationState, CertificateCounts, CertificateState, DeletingObject,
    DeploymentCounts, KindReadings, NodeCounts, PvcCounts, Reading, UnavailableDeployment,
};
use kd_api::resources::cert_manager::certificates;
use kd_api::{Code, Freshness, Kind, ObjectKey, UnixMillis};

use super::*;
use crate::model::event::{EventCompact, EventType, InvolvedObject};
use crate::model::{Meta, StateFixture, Sym};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// 2026-11-14 08:00 UTC.
const NOW: UnixMillis = 1_794_643_200_000;

fn state(yaml: &str) -> State {
    let fixture: StateFixture = serde_saphyr::from_str(yaml).expect("valid state fixture");
    fixture.into_state()
}

fn deployment(namespace: &str, name: &str) -> ObjectKey {
    resource_key("apps", "deployments", Some(namespace), name)
}

fn pod(namespace: &str, name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, namespace, name)
}

fn issues(state: &State, readings: &KindReadings, now: UnixMillis) -> Vec<Issue> {
    phase_one(state, readings, now)
        .into_iter()
        .map(Draft::finish)
        .collect()
}

fn find<'a>(issues: &'a [Issue], key: &ObjectKey, reason: IssueReason) -> &'a Issue {
    issues
        .iter()
        .find(|issue| &issue.cause.key == key && issue.reason == reason)
        .unwrap_or_else(|| panic!("no {reason:?} on {key:?} in {issues:#?}"))
}

/// A ready value of a reading.
fn ready<T>(value: T) -> Reading<T> {
    Reading::Ready {
        value,
        at: NOW,
        truncated: false,
    }
}

const PODS: &str = r#"
now: 1794643200000
pods:
  # Two crash-looping Pods and one that cannot pull its image, of the Deployment `web`.
  - meta:
      name: web-7c9f-a
      namespace: shop
      created_at: 1794600000000
      labels: {app: web, pod-template-hash: 7c9f}
      owner_references: [{kind: ReplicaSet, name: web-7c9f, controller: true}]
    phase: Running
    conditions:
      - {condition_type: Ready, status: "False", last_transition_at: 1794636000000}
    container_statuses:
      - name: app
        restart_count: 12
        state: {waiting: {reason: CrashLoopBackOff, message: "back-off 5m0s restarting failed container"}}
  - meta:
      name: web-7c9f-b
      namespace: shop
      created_at: 1794600000000
      labels: {app: web, pod-template-hash: 7c9f}
      owner_references: [{kind: ReplicaSet, name: web-7c9f, controller: true}]
    phase: Running
    conditions:
      - {condition_type: Ready, status: "False", last_transition_at: 1794632400000}
    container_statuses:
      - name: app
        state: {waiting: {reason: CrashLoopBackOff}}
  - meta:
      name: web-7c9f-c
      namespace: shop
      created_at: 1794600000000
      labels: {app: web, pod-template-hash: 7c9f}
      owner_references: [{kind: ReplicaSet, name: web-7c9f, controller: true}]
    phase: Pending
    container_statuses:
      - name: app
        state: {waiting: {reason: ErrImagePull, message: "manifest unknown"}}
  # A healthy Pod of the same Deployment.
  - meta:
      name: web-7c9f-d
      namespace: shop
      labels: {app: web, pod-template-hash: 7c9f}
      owner_references: [{kind: ReplicaSet, name: web-7c9f, controller: true}]
    phase: Running
    conditions: [{condition_type: Ready, status: "True"}]
    container_statuses: [{name: app, ready: true, state: running}]
  # A ReplicaSet whose Pods do not carry its hash: it stays a ReplicaSet.
  - meta:
      name: legacy-5d8b-a
      namespace: shop
      labels: {app: legacy}
      owner_references: [{kind: ReplicaSet, name: legacy-5d8b, controller: true}]
    phase: Running
    container_statuses:
      - name: app
        state: {terminated: {reason: OOMKilled, exit_code: 137}}
  # A Job Pod that failed after one that succeeded (a parallel Job): it is failing.
  - meta:
      name: report-29384710-x
      namespace: batch
      created_at: 1794600060000
      owner_references: [{kind: Job, name: report-29384710, controller: true}]
    phase: Failed
    container_statuses:
      - name: main
        state: {terminated: {reason: Error, exit_code: 2}}
  - meta:
      name: report-29384710-y
      namespace: batch
      created_at: 1794600000000
      owner_references: [{kind: Job, name: report-29384710, controller: true}]
    phase: Succeeded
    container_statuses:
      - name: main
        state: {terminated: {reason: Completed, exit_code: 0}}
  # A Job whose first attempt failed and whose retry succeeded: it completed.
  - meta:
      name: backup-29384711-a
      namespace: batch
      created_at: 1794600000000
      owner_references: [{kind: Job, name: backup-29384711, controller: true}]
    phase: Failed
    container_statuses:
      - name: main
        state: {terminated: {reason: Error, exit_code: 1}}
  - meta:
      name: backup-29384711-b
      namespace: batch
      created_at: 1794600030000
      owner_references: [{kind: Job, name: backup-29384711, controller: true}]
    phase: Succeeded
    container_statuses:
      - name: main
        state: {terminated: {reason: Completed, exit_code: 0}}
  # A static (mirror) Pod and another one of the same node: each is its own issue.
  - meta:
      name: kube-scheduler-cp1
      namespace: kube-system
      owner_references: [{kind: Node, name: cp1, controller: true}]
    phase: Running
    container_statuses:
      - name: kube-scheduler
        state: {waiting: {reason: CrashLoopBackOff}}
  - meta:
      name: etcd-cp1
      namespace: kube-system
      owner_references: [{kind: Node, name: cp1, controller: true}]
    phase: Running
    container_statuses:
      - name: etcd
        state: {waiting: {reason: CrashLoopBackOff}}
  # A Pod without owner, crash-looping.
  - meta: {name: debug, namespace: shop}
    phase: Running
    container_statuses:
      - name: sh
        state: {waiting: {reason: CrashLoopBackOff}}
  # A Pod being deleted is not failing, whatever its containers say.
  - meta:
      name: web-7c9f-e
      namespace: shop
      labels: {app: web, pod-template-hash: 7c9f}
      owner_references: [{kind: ReplicaSet, name: web-7c9f, controller: true}]
      deleted_at: 1794643100000
    phase: Running
    container_statuses:
      - name: app
        state: {waiting: {reason: CrashLoopBackOff}}
  # An evicted Pod, and a StatefulSet Pod that cannot start.
  - meta:
      name: cache-0
      namespace: shop
      owner_references: [{kind: StatefulSet, name: cache, controller: true}]
    phase: Failed
    reason: Evicted
    message: "The node was low on resource: memory."
  - meta:
      name: db-0
      namespace: shop
      owner_references: [{kind: StatefulSet, name: db, controller: true}]
    phase: Pending
    container_statuses:
      - name: postgres
        state: {waiting: {reason: CreateContainerConfigError, message: "secret \"db\" not found"}}
  # Unschedulable for 2 minutes, and for an hour.
  - meta:
      name: spark-5d8b9-a
      namespace: analytics
      labels: {pod-template-hash: 5d8b9}
      owner_references: [{kind: ReplicaSet, name: spark-5d8b9, controller: true}]
    phase: Pending
    conditions:
      - condition_type: PodScheduled
        status: "False"
        reason: Unschedulable
        message: "0/3 nodes are available: 3 Insufficient memory."
        last_transition_at: 1794643080000
  - meta:
      name: etl-6f7a-a
      namespace: analytics
      labels: {pod-template-hash: 6f7a}
      owner_references: [{kind: ReplicaSet, name: etl-6f7a, controller: true}]
    phase: Pending
    conditions:
      - condition_type: PodScheduled
        status: "False"
        reason: Unschedulable
        last_transition_at: 1794639600000
freshness:
  - {kind: Pod, freshness: {state: live}}
"#;

#[test]
fn failing_pods_are_grouped_by_owner_and_reason() {
    let state = state(PODS);
    let issues = issues(&state, &KindReadings::default(), NOW);
    let web = deployment("shop", "web");
    let crash = find(&issues, &web, IssueReason::CrashLoopBackOff);
    assert_eq!(crash.cause.kind, "Deployment");
    assert_eq!(crash.cause.state.as_deref(), Some("CrashLoopBackOff"));
    assert_eq!(
        crash.cause.message.as_deref(),
        Some("back-off 5m0s restarting failed container")
    );
    assert_eq!(crash.area, IssueArea::Workloads);
    assert_eq!(crash.severity, IssueSeverity::Critical);
    assert_eq!(
        crash.affected.count, 2,
        "the terminating Pod is not failing"
    );
    assert_eq!(
        crash.affected.sample,
        [pod("shop", "web-7c9f-a"), pod("shop", "web-7c9f-b")]
    );
    assert_eq!(crash.affected.breakdown[0].kind, "Pod");
    assert_eq!(
        crash.affected.breakdown[0].reason,
        Some(IssueReason::CrashLoopBackOff)
    );
    // The earliest Ready transition of the group.
    assert_eq!(crash.since, Some(1_794_632_400_000));
    assert_eq!(crash.id.as_str(), "Deployment:shop/web#crash_loop_back_off");

    let pull = find(&issues, &web, IssueReason::ImagePull);
    assert_eq!(pull.cause.state.as_deref(), Some("ErrImagePull"));
    assert_eq!(pull.affected.count, 1);

    let job = resource_key("batch", "jobs", Some("batch"), "report-29384710");
    let failed = find(&issues, &job, IssueReason::ContainerFailed);
    assert_eq!(failed.cause.kind, "Job");
    assert_eq!(failed.affected.count, 1, "the succeeded Pod is fine");
    // A failed attempt that a later attempt of the Job completed is no issue.
    let retried = resource_key("batch", "jobs", Some("batch"), "backup-29384711");
    assert!(
        issues.iter().all(|issue| issue.cause.key != retried),
        "{issues:#?}"
    );
    // Static Pods: each its own issue, not one issue of their Node.
    for name in ["kube-scheduler-cp1", "etcd-cp1"] {
        let own = find(
            &issues,
            &pod("kube-system", name),
            IssueReason::CrashLoopBackOff,
        );
        assert_eq!(own.cause.kind, "Pod");
        assert_eq!(own.affected.count, 1);
    }
    assert!(
        issues
            .iter()
            .all(|issue| issue.cause.key != resource_key("", "nodes", None, "cp1")),
        "the Node is not the cause"
    );

    let bare = find(
        &issues,
        &pod("shop", "debug"),
        IssueReason::CrashLoopBackOff,
    );
    assert_eq!(bare.cause.kind, "Pod");
    assert_eq!(bare.affected.sample, [pod("shop", "debug")]);

    let cache = resource_key("apps", "statefulsets", Some("shop"), "cache");
    let evicted = &find(&issues, &cache, IssueReason::Evicted).cause;
    assert_eq!(evicted.state.as_deref(), Some("Evicted"));
    assert_eq!(
        evicted.message.as_deref(),
        Some("The node was low on resource: memory.")
    );
    let db = resource_key("apps", "statefulsets", Some("shop"), "db");
    let start = find(&issues, &db, IssueReason::CannotStart);
    assert_eq!(
        start.cause.state.as_deref(),
        Some("CreateContainerConfigError")
    );
}

#[test]
fn a_replica_set_folds_into_its_deployment_only_with_its_hash() {
    let state = state(PODS);
    let issues = issues(&state, &KindReadings::default(), NOW);
    // Its Pods carry no `pod-template-hash`: the ReplicaSet itself.
    let legacy = resource_key("apps", "replicasets", Some("shop"), "legacy-5d8b");
    let oom = find(&issues, &legacy, IssueReason::ContainerFailed);
    assert_eq!(oom.cause.kind, "ReplicaSet");
    assert_eq!(oom.cause.state.as_deref(), Some("OOMKilled"));
    assert!(
        issues
            .iter()
            .all(|issue| issue.cause.key != deployment("shop", "legacy")),
        "never folded without the hash"
    );
    // A hash that does not end the name does not fold either.
    let mut fixture: StateFixture = serde_saphyr::from_str(PODS).expect("fixture");
    for pod in &mut fixture.pods {
        if pod.meta.name.as_str() == "web-7c9f-a" {
            pod.meta.labels = crate::model::Pairs(vec![(
                crate::model::Sym::new("pod-template-hash"),
                crate::model::Sym::new("other"),
            )]);
        }
    }
    let issues = super::tests::issues(&fixture.into_state(), &KindReadings::default(), NOW);
    let replica_set = resource_key("apps", "replicasets", Some("shop"), "web-7c9f");
    assert_eq!(
        find(&issues, &replica_set, IssueReason::CrashLoopBackOff)
            .affected
            .count,
        1
    );
}

#[test]
fn unschedulable_pods_need_attention_after_five_minutes() {
    let state = state(PODS);
    let issues = issues(&state, &KindReadings::default(), NOW);
    let recent = find(
        &issues,
        &deployment("analytics", "spark"),
        IssueReason::Unschedulable,
    );
    assert_eq!(recent.severity, IssueSeverity::Watching);
    assert_eq!(
        recent.cause.message.as_deref(),
        Some("0/3 nodes are available: 3 Insufficient memory.")
    );
    let old = find(
        &issues,
        &deployment("analytics", "etl"),
        IssueReason::Unschedulable,
    );
    assert_eq!(old.severity, IssueSeverity::NeedsAttention);
    assert_eq!(old.since, Some(1_794_639_600_000));
    // Ten minutes later, the recent one needs attention too.
    let later = super::tests::issues(&state, &KindReadings::default(), NOW + 10 * MINUTE);
    assert_eq!(
        find(
            &later,
            &deployment("analytics", "spark"),
            IssueReason::Unschedulable
        )
        .severity,
        IssueSeverity::NeedsAttention
    );
}

const ESO: &str = r#"
now: 1794643200000
external_secrets:
  - meta: {name: db, namespace: payments}
    store_ref: {kind: SecretStore, name: vault}
    status:
      conditions:
        - {condition_type: Ready, status: "False", reason: SecretSyncedError,
           message: could not get secret data from provider, last_transition_at: 1794639600000}
      refresh_time: 1794636000000
  - meta: {name: late, namespace: payments}
    store_ref: {kind: ClusterSecretStore, name: fake}
    refresh_interval_ms: 3600000
    status:
      conditions: [{condition_type: Ready, status: "True", reason: SecretSynced}]
      refresh_time: 1794628800000
  - meta: {name: fine, namespace: payments}
    store_ref: {kind: ClusterSecretStore, name: fake}
    status:
      conditions: [{condition_type: Ready, status: "True", reason: SecretSynced}]
      refresh_time: 1794642000000
secret_stores:
  - meta: {name: vault, namespace: payments}
    provider: vault
    conditions:
      - {condition_type: Ready, status: "False", reason: ValidationFailed,
         message: "AccessDenied: permission denied", last_transition_at: 1794639500000}
  - meta: {name: alone, namespace: web}
    provider: aws
    conditions:
      - {condition_type: Ready, status: "False", reason: InvalidProviderConfig,
         message: "region is missing", last_transition_at: 1794639000000}
  - meta: {name: fake}
    scope: cluster
    provider: fake
    conditions: [{condition_type: Ready, status: "True"}]
"#;

#[test]
fn external_secrets_and_stores_give_their_issues() {
    let state = state(ESO);
    let issues = issues(&state, &KindReadings::default(), NOW);
    let db = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db");
    let failing = find(&issues, &db, IssueReason::ExternalSecretFailing);
    assert_eq!(failing.severity, IssueSeverity::Critical);
    assert_eq!(failing.area, IssueArea::ExternalSecrets);
    assert_eq!(failing.cause.state.as_deref(), Some("SecretSyncedError"));
    assert_eq!(failing.since, Some(1_794_639_600_000));
    assert_eq!(failing.facts.last_sync_at, Some(1_794_636_000_000));

    let late = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "late");
    let watched = find(&issues, &late, IssueReason::ExternalSecretLate);
    assert_eq!(watched.severity, IssueSeverity::Watching);
    // Late since its second missed refresh.
    assert_eq!(watched.since, Some(1_794_628_800_000 + 2 * HOUR));

    let vault = ObjectKey::namespaced(Kind::SecretStore, "payments", "vault");
    let denied = find(&issues, &vault, IssueReason::SecretStoreDenied);
    assert_eq!(denied.facts.provider.as_deref(), Some("vault"));
    assert_eq!(denied.severity, IssueSeverity::Critical);
    assert_eq!(
        denied.affected.sample,
        std::slice::from_ref(&db),
        "its failing dependant"
    );

    // A store whose message is no denial, with no failing dependant: its own issue.
    let alone = ObjectKey::namespaced(Kind::SecretStore, "web", "alone");
    let not_ready = find(&issues, &alone, IssueReason::SecretStoreNotReady);
    assert_eq!(not_ready.affected.sample, std::slice::from_ref(&alone));
    assert!(
        issues.iter().all(
            |issue| !issue.cause.key.name.starts_with("fine") && issue.cause.key.name != "fake"
        ),
        "healthy objects make no issue"
    );
}

#[test]
fn a_403_in_an_id_or_in_a_number_is_no_denial() {
    for denied in [
        "api error: status code: 403, request id: 1b2c",
        "HTTP 403",
        "the provider answered (403).",
    ] {
        assert!(sources::says_denied(denied), "{denied}");
    }
    for other in [
        "timeout, RequestID: 7f403a1c-90de-4c1f",
        "timeout, request id: 5e1d-403-90de",
        "account 403117205591: the region is missing",
        "timeout at 2026-12-26 12:00:07.403 +0000 UTC",
    ] {
        assert!(!sources::says_denied(other), "{other}");
    }
}

fn readings(now: UnixMillis) -> KindReadings {
    let certificate =
        |name: &str, ready: &str, days_left: Option<i64>, renewal: Option<i64>| CertificateState {
            key: ObjectKey {
                kind: Kind::Resource(certificates()),
                namespace: Some("web".to_string()),
                name: name.to_string(),
            },
            ready: Some(ready.to_string()),
            secret: Some(format!("{name}-secret")),
            message: Some("Certificate is up to date".to_string()),
            not_before: None,
            not_after: days_left.map(|days| now + days * DAY),
            renewal_at: renewal.map(|days| now + days * DAY),
            never_issued: name == "never",
        };
    let application = |name: &str, sync: &str, health: &str| ApplicationState {
        key: ObjectKey {
            kind: Kind::Resource(kd_api::resources::argo::applications()),
            namespace: Some("argocd".to_string()),
            name: name.to_string(),
        },
        sync: Some(sync.to_string()),
        health: Some(health.to_string()),
    };
    KindReadings {
        deployments: ready(DeploymentCounts {
            total: 3,
            degraded: 2,
            unavailable_replicas: 4,
            unavailable: vec![
                UnavailableDeployment {
                    key: deployment("shop", "down"),
                    desired: 2,
                    available: 0,
                },
                UnavailableDeployment {
                    key: deployment("shop", "web"),
                    desired: 6,
                    available: 4,
                },
            ],
            ..DeploymentCounts::default()
        }),
        nodes: ready(NodeCounts {
            ready: 2,
            not_ready: 1,
            scheduling_disabled: 0,
            not_ready_nodes: vec!["node-c".to_string()],
        }),
        persistent_volume_claims: ready(PvcCounts {
            pending: 1,
            pending_claims: vec![resource_key(
                "",
                "persistentvolumeclaims",
                Some("batch"),
                "scratch",
            )],
            ..PvcCounts::default()
        }),
        applications: ready(ApplicationCounts {
            attention: vec![
                application("api", "Synced", "Degraded"),
                application("gone", "OutOfSync", "Missing"),
                application("drift", "OutOfSync", "Healthy"),
                application("rollout", "Synced", "Progressing"),
                application("paused", "Synced", "Suspended"),
            ],
            ..ApplicationCounts::default()
        }),
        certificates: ready(CertificateCounts {
            attention: vec![
                certificate("old", "False", Some(-2), Some(-32)),
                certificate("never", "False", None, None),
                certificate("broken", "False", Some(40), Some(10)),
                certificate("stuck", "True", Some(5), Some(-25)),
                certificate("soon", "True", Some(5), Some(6)),
                certificate("later", "True", Some(20), Some(-10)),
                certificate("fine", "True", Some(60), Some(30)),
            ],
            ..CertificateCounts::default()
        }),
        ..KindReadings::default()
    }
}

#[test]
fn the_readings_give_their_issues_and_severities() {
    let issues = issues(&State::new(), &readings(NOW), NOW);
    let severity = |key: &ObjectKey, reason| find(&issues, key, reason).severity;
    let down = deployment("shop", "down");
    assert_eq!(
        severity(&down, IssueReason::DeploymentUnavailable),
        IssueSeverity::Critical,
        "no available replica"
    );
    let web = find(
        &issues,
        &deployment("shop", "web"),
        IssueReason::DeploymentUnavailable,
    );
    assert_eq!(web.severity, IssueSeverity::NeedsAttention);
    assert_eq!(web.cause.state.as_deref(), Some("4/6"));
    assert_eq!(
        web.facts.replicas.map(|replicas| replicas.unavailable()),
        Some(2)
    );
    assert!(web.since.is_none(), "no cluster time: the tracker dates it");

    let node = resource_key("", "nodes", None, "node-c");
    let not_ready = find(&issues, &node, IssueReason::NodeNotReady);
    assert_eq!(
        (not_ready.severity, not_ready.area),
        (IssueSeverity::Critical, IssueArea::Cluster)
    );
    let claim = resource_key("", "persistentvolumeclaims", Some("batch"), "scratch");
    let pending = find(&issues, &claim, IssueReason::ClaimPending);
    assert_eq!(
        (pending.severity, pending.area),
        (IssueSeverity::NeedsAttention, IssueArea::Storage)
    );

    let app = |name: &str| ObjectKey {
        kind: Kind::Resource(kd_api::resources::argo::applications()),
        namespace: Some("argocd".to_string()),
        name: name.to_string(),
    };
    assert_eq!(
        severity(&app("api"), IssueReason::ApplicationDegraded),
        IssueSeverity::Critical
    );
    assert_eq!(
        severity(&app("gone"), IssueReason::ApplicationMissing),
        IssueSeverity::Critical,
        "Missing outranks OutOfSync"
    );
    let drift = find(&issues, &app("drift"), IssueReason::ApplicationOutOfSync);
    assert_eq!(drift.severity, IssueSeverity::NeedsAttention);
    assert_eq!(drift.facts.health.as_deref(), Some("Healthy"));
    assert_eq!(
        severity(&app("rollout"), IssueReason::ApplicationProgressing),
        IssueSeverity::Watching
    );
    assert_eq!(
        severity(&app("paused"), IssueReason::ApplicationSuspended),
        IssueSeverity::Watching
    );

    let cert = |name: &str| ObjectKey {
        kind: Kind::Resource(certificates()),
        namespace: Some("web".to_string()),
        name: name.to_string(),
    };
    let expired = find(&issues, &cert("old"), IssueReason::CertificateExpired);
    assert_eq!(expired.severity, IssueSeverity::Critical);
    assert_eq!(expired.since, Some(NOW - 2 * DAY), "since its end");
    assert_eq!(expired.affected.count, 2, "the Certificate and its Secret");
    assert_eq!(
        severity(&cert("never"), IssueReason::CertificateNeverIssued),
        IssueSeverity::Critical
    );
    assert_eq!(
        severity(&cert("broken"), IssueReason::CertificateNotReady),
        IssueSeverity::Critical
    );
    let stuck = find(
        &issues,
        &cert("stuck"),
        IssueReason::CertificateRenewalOverdue,
    );
    assert_eq!(stuck.severity, IssueSeverity::NeedsAttention);
    assert_eq!(stuck.since, Some(NOW - 25 * DAY), "since its renewal time");
    assert_eq!(
        severity(&cert("soon"), IssueReason::CertificateExpiring),
        IssueSeverity::NeedsAttention
    );
    let later = find(&issues, &cert("later"), IssueReason::CertificateExpiring);
    assert_eq!(later.severity, IssueSeverity::Watching);
    assert_eq!(later.facts.expires_at, Some(NOW + 20 * DAY));
    assert!(
        issues.iter().all(|issue| issue.cause.key != cert("fine")),
        "60 days left: nothing"
    );
}

/// A certificate that lives less than the threshold did not exist 7 (or 30) days before its end.
#[test]
fn a_certificate_expires_soon_since_it_is_valid_at_the_earliest() {
    const MINUTE: i64 = 60_000;
    let since = |from: UnixMillis, to: UnixMillis| {
        let mut readings = readings(NOW);
        let Reading::Ready { value, .. } = &mut readings.certificates else {
            panic!("the Certificates are read");
        };
        value.attention.retain(|of| of.key.name == "soon");
        value.attention[0].not_before = Some(NOW + from);
        value.attention[0].not_after = Some(NOW + to);
        value.attention[0].renewal_at = None;
        let issues = issues(&State::new(), &readings, NOW);
        let expiring = (issues.iter()).find(|of| of.reason == IssueReason::CertificateExpiring);
        expiring.expect("it expires soon").since
    };
    assert_eq!(
        since(-4 * MINUTE, 56 * MINUTE),
        Some(NOW - 4 * MINUTE),
        "of one hour"
    );
    assert_eq!(since(-4 * DAY, 10 * DAY), Some(NOW - 4 * DAY), "of 14 days");
    assert_eq!(since(-85 * DAY, 5 * DAY), Some(NOW - 2 * DAY), "of 90 days");
}

#[test]
fn a_deployment_of_the_readings_folds_into_its_pod_group() {
    let state = state(PODS);
    let issues = issues(&state, &readings(NOW), NOW);
    let web = deployment("shop", "web");
    assert!(
        issues
            .iter()
            .all(|issue| !(issue.cause.key == web
                && issue.reason == IssueReason::DeploymentUnavailable)),
        "the Pods say more"
    );
    let crash = find(&issues, &web, IssueReason::CrashLoopBackOff);
    assert_eq!(
        crash
            .facts
            .replicas
            .map(|replicas| (replicas.available, replicas.desired)),
        Some((4, 6))
    );
    // A Deployment without failing Pods keeps its own issue.
    find(
        &issues,
        &deployment("shop", "down"),
        IssueReason::DeploymentUnavailable,
    );
}

#[test]
fn warning_events_move_since_and_count_but_make_no_issue() {
    let yaml = format!(
        "{PODS}events:\n{}",
        r#"
  - meta: {name: web-a.1, namespace: shop}
    involved: {kind: Pod, namespace: shop, name: web-7c9f-a}
    event_type: Warning
    reason: BackOff
    count: 38
    first_at: 1794620000000
    last_at: 1794643100000
  - meta: {name: web-rs.1, namespace: shop}
    involved: {kind: ReplicaSet, namespace: shop, name: web-7c9f}
    event_type: Warning
    reason: FailedCreate
    count: 2
    first_at: 1794625000000
  - meta: {name: quiet.1, namespace: shop}
    involved: {kind: Pod, namespace: shop, name: web-7c9f-d}
    event_type: Warning
    reason: Unhealthy
    count: 5
    first_at: 1794600000000
  - meta: {name: normal.1, namespace: shop}
    involved: {kind: Pod, namespace: shop, name: web-7c9f-b}
    event_type: Normal
    reason: Pulled
    count: 9
    first_at: 1794500000000
"#
    );
    let state = state(&yaml);
    let issues = issues(&state, &KindReadings::default(), NOW);
    let crash = find(
        &issues,
        &deployment("shop", "web"),
        IssueReason::CrashLoopBackOff,
    );
    assert_eq!(crash.since, Some(1_794_620_000_000), "the first BackOff");
    // The BackOff of a Pod of the group and the FailedCreate of its folded ReplicaSet;
    // never a Normal Event, never the Event of a healthy Pod.
    assert_eq!(crash.warnings, 40);
    assert!(
        issues
            .iter()
            .all(|issue| issue.cause.key != pod("shop", "web-7c9f-d")),
        "an Event alone makes no issue"
    );
}

/// Scenario S1 at the model level (`tests/fixtures/chain/`): a store denied, its
/// ExternalSecret failing, the Secret without the key, the Pod that cannot start; plus a
/// second ExternalSecret of the same store.
const S1: &str = r#"
now: 1763107200000
pods:
  - meta:
      name: api-7d9f-a
      namespace: payments
      created_at: 1763100000000
      labels: {pod-template-hash: 7d9f}
      owner_references: [{kind: ReplicaSet, name: api-7d9f, controller: true}]
    phase: Pending
    containers:
      - name: api
        env_key_refs:
          - {kind: secret, name: db, key: user}
          - {kind: secret, name: db, key: password}
    container_statuses:
      - name: api
        state:
          waiting:
            reason: CreateContainerConfigError
            message: "couldn't find key password in Secret payments/db"
    conditions:
      - {condition_type: Ready, status: "False", reason: ContainersNotReady, last_transition_at: 1763104000000}
external_secrets:
  - meta: {name: db, namespace: payments}
    store_ref: {kind: SecretStore, name: source}
    data:
      - {secret_key: user, remote_key: user}
      - {secret_key: password, remote_key: password}
    status:
      conditions:
        - condition_type: Ready
          status: "False"
          reason: SecretSyncedError
          message: could not get secret data from provider
          last_transition_at: 1763106000000
      refresh_time: 1763100600000
  - meta: {name: session, namespace: payments}
    store_ref: {kind: SecretStore, name: source}
    data: [{secret_key: key, remote_key: key}]
    status:
      conditions:
        - condition_type: Ready
          status: "False"
          reason: SecretSyncedError
          last_transition_at: 1763106000000
secret_stores:
  - meta: {name: source, namespace: payments}
    provider: vault
    conditions:
      - condition_type: Ready
        status: "False"
        reason: ValidationFailed
        message: 'secrets "db-source" is forbidden: User "system:serviceaccount:payments:eso-reader" cannot get resource "secrets" in API group "" in the namespace "vault"'
        last_transition_at: 1763105900000
secrets:
  - meta:
      name: db
      namespace: payments
      owner_references:
        - {kind: ExternalSecret, name: db, controller: true}
    keys: {known: [user]}
  - meta:
      name: session
      namespace: payments
      owner_references:
        - {kind: ExternalSecret, name: session, controller: true}
    keys: {known: [key]}
freshness:
  - {kind: Pod, freshness: {state: live}}
  - {kind: Event, freshness: {state: live}}
  - {kind: Secret, namespace: payments, freshness: {state: live}}
  - {kind: ConfigMap, namespace: payments, freshness: {state: live}}
  - {kind: ExternalSecret, namespace: payments, freshness: {state: live}}
  - {kind: SecretStore, namespace: payments, freshness: {state: live}}
  - {kind: ClusterSecretStore, freshness: {state: live}}
"#;

const S1_NOW: UnixMillis = 1_763_107_200_000;

fn merged(state: &State, now: UnixMillis) -> Vec<Issue> {
    let drafts = phase_one(state, &KindReadings::default(), now);
    let (drafts, _) = merge(drafts, state, &mut ChainCache::new(), 64, now);
    drafts.into_iter().map(Draft::finish).collect()
}

#[test]
fn issues_reaching_the_same_certain_cause_merge_into_one() {
    let state = state(S1);
    let before = issues(&state, &KindReadings::default(), S1_NOW);
    assert_eq!(
        before.len(),
        4,
        "phase 1: store, two ExternalSecrets, the Pods"
    );
    let issues = merged(&state, S1_NOW);
    assert_eq!(issues.len(), 1, "{issues:#?}");
    let issue = &issues[0];
    let store = ObjectKey::namespaced(Kind::SecretStore, "payments", "source");
    assert_eq!(issue.cause.key, store);
    assert_eq!(
        issue.reason,
        IssueReason::SecretStoreDenied,
        "the store's title"
    );
    assert_eq!(
        issue.id.as_str(),
        "SecretStore:payments/source#secret_store_denied"
    );
    assert_eq!(issue.severity, IssueSeverity::Critical);
    assert_eq!(issue.since, Some(1_763_104_000_000), "the earliest member");
    assert_eq!(issue.members.len(), 4);
    // The two ExternalSecrets, the Secret between the cause and the Pod, the Pod; never
    // the store itself.
    let db = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db");
    let session = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "session");
    let secret = ObjectKey::namespaced(Kind::Secret, "payments", "db");
    let api = pod("payments", "api-7d9f-a");
    assert_eq!(issue.affected.count, 4);
    for key in [&db, &session, &secret, &api] {
        assert!(issue.affected.sample.contains(key), "{key:?}");
    }
    let first = &issue.affected.breakdown[0];
    assert_eq!(
        (first.kind.as_str(), first.reason, first.count),
        ("Pod", Some(IssueReason::CannotStart), 1)
    );
    // The pane draws the longest member chain: the Pod's, the store on top.
    let chain = issue.chain.as_deref().expect("a chain");
    assert_eq!(chain.start, api);
    let cause = issue.chain_cause.as_ref().expect("a cause");
    assert_eq!(
        (&cause.object, cause.certainty),
        (&store, Certainty::Certain)
    );
}

/// The store counts the Events of its ExternalSecrets, which are members of the merge too.
#[test]
fn a_merged_issue_counts_each_warning_event_once() {
    let mut yaml = format!("{S1}events:\n");
    for (kind, name, count) in [
        ("SecretStore", "source", 5),
        ("ExternalSecret", "db", 40),
        ("ExternalSecret", "session", 30),
        ("Pod", "api-7d9f-a", 2),
    ] {
        yaml.push_str(&format!(
            "  - meta: {{name: {name}.1, namespace: payments}}\n    involved: {{kind: {kind}, namespace: payments, name: {name}}}\n    event_type: Warning\n    reason: Failed\n    count: {count}\n    first_at: 1763106500000\n"
        ));
    }
    let issues = merged(&state(&yaml), S1_NOW);
    assert_eq!(issues.len(), 1, "{issues:#?}");
    assert_eq!(issues[0].warnings, 5 + 40 + 30 + 2);
}

#[test]
fn a_store_with_no_failing_dependant_stays_alone() {
    let state = state(ESO);
    let issues = merged(&state, NOW);
    let alone = ObjectKey::namespaced(Kind::SecretStore, "web", "alone");
    let issue = find(&issues, &alone, IssueReason::SecretStoreNotReady);
    assert!(issue.members.is_empty());
    assert_eq!(issue.affected.sample, std::slice::from_ref(&alone));
    assert!(issue.chain.is_none(), "a store is no chain start");
}

/// Two Deployments read a Secret that does not exist (a live watch proves it): the
/// chain of each blames the Secret for sure.
const SECRET_ABSENT: &str = r#"
now: 1763107200000
pods:
  - meta:
      name: api-1a2b-a
      namespace: shop
      labels: {pod-template-hash: 1a2b}
      owner_references: [{kind: ReplicaSet, name: api-1a2b, controller: true}]
    phase: Pending
    containers:
      - name: api
        env_key_refs: [{kind: secret, name: shared, key: token}]
    container_statuses:
      - name: api
        state: {waiting: {reason: CreateContainerConfigError, message: "secret \"shared\" not found"}}
    conditions:
      - {condition_type: Ready, status: "False", last_transition_at: 1763100000000}
  - meta:
      name: worker-3c4d-a
      namespace: shop
      labels: {pod-template-hash: 3c4d}
      owner_references: [{kind: ReplicaSet, name: worker-3c4d, controller: true}]
    phase: Pending
    containers:
      - name: worker
        env_key_refs: [{kind: secret, name: shared, key: token}]
    container_statuses:
      - name: worker
        state: {waiting: {reason: CreateContainerConfigError, message: "secret \"shared\" not found"}}
    conditions:
      - {condition_type: Ready, status: "False", last_transition_at: 1763103000000}
freshness:
  - {kind: Pod, freshness: {state: live}}
  - {kind: Event, freshness: {state: live}}
  - {kind: Secret, namespace: shop, freshness: {state: live}}
  - {kind: ConfigMap, namespace: shop, freshness: {state: live}}
  - {kind: ExternalSecret, namespace: shop, freshness: {state: live}}
  - {kind: SecretStore, namespace: shop, freshness: {state: live}}
  - {kind: ClusterSecretStore, freshness: {state: live}}
"#;

#[test]
fn a_cause_that_is_no_issue_titles_the_merge_with_its_rule() {
    let state = state(SECRET_ABSENT);
    let issues = merged(&state, S1_NOW);
    assert_eq!(issues.len(), 1, "{issues:#?}");
    let issue = &issues[0];
    let secret = ObjectKey::namespaced(Kind::Secret, "shop", "shared");
    assert_eq!(issue.cause.key, secret);
    assert_eq!(issue.cause.kind, "Secret");
    assert_eq!(issue.reason, IssueReason::ChainCause);
    assert_eq!(issue.area, IssueArea::Configuration);
    assert_eq!(issue.facts.chain_rule, Some(Code::RuleSecretMissing));
    assert_eq!(issue.id.as_str(), "Secret:shop/shared#chain_cause");
    assert_eq!(issue.affected.count, 2, "the two Pods");
    assert_eq!(issue.since, Some(1_763_100_000_000));
}

#[test]
fn a_probable_cause_never_merges() {
    // Without a live Secret watch, the absence is only probable.
    let yaml = SECRET_ABSENT.replace(
        "  - {kind: Secret, namespace: shop, freshness: {state: live}}\n",
        "",
    );
    let state = state(&yaml);
    let issues = merged(&state, S1_NOW);
    assert_eq!(issues.len(), 2, "{issues:#?}");
    for issue in &issues {
        assert!(issue.members.is_empty());
        let cause = issue.chain_cause.as_ref().expect("a cause");
        assert_eq!(cause.certainty, Certainty::Probable);
        assert_eq!(cause.object.name, "shared");
        assert_eq!(issue.reason, IssueReason::CannotStart);
    }
}

#[test]
fn each_merge_computes_at_most_its_budget_of_chains() {
    let mut yaml = String::from("now: 1763107200000\nexternal_secrets:\n");
    for index in 0..70 {
        yaml.push_str(&format!(
            "  - meta: {{name: es-{index:02}, namespace: shop}}\n    store_ref: {{kind: SecretStore, name: s}}\n    status:\n      conditions: [{{condition_type: Ready, status: \"False\", last_transition_at: 1763100000000}}]\n"
        ));
    }
    let state = state(&yaml);
    let mut cache = ChainCache::new();
    let drafts = phase_one(&state, &KindReadings::default(), S1_NOW);
    let (_, stats) = merge(drafts, &state, &mut cache, 64, S1_NOW);
    assert_eq!((stats.computed, stats.waiting), (64, 6));
    let drafts = phase_one(&state, &KindReadings::default(), S1_NOW);
    let (drafts, stats) = merge(drafts, &state, &mut cache, 64, S1_NOW);
    assert_eq!((stats.computed, stats.reused, stats.waiting), (6, 64, 0));
    assert!(drafts.iter().all(|draft| draft.issue.chain.is_some()));
    // Nothing changed: every chain is reused.
    cache.invalidate(&Default::default(), &Default::default());
    let drafts = phase_one(&state, &KindReadings::default(), S1_NOW);
    let (_, stats) = merge(drafts, &state, &mut cache, 64, S1_NOW);
    assert_eq!((stats.computed, stats.reused), (0, 70));
    // One ExternalSecret changed: only its chain is computed again.
    let changed: std::collections::HashSet<ObjectKey> =
        [ObjectKey::namespaced(Kind::ExternalSecret, "shop", "es-07")].into();
    cache.invalidate(&changed, &Default::default());
    let drafts = phase_one(&state, &KindReadings::default(), S1_NOW);
    let (_, stats) = merge(drafts, &state, &mut cache, 64, S1_NOW);
    assert_eq!(stats.computed, 1);
}

#[test]
fn the_tracker_recomputes_when_due_only() {
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    assert!(tracker.due(NOW), "never computed");
    tracker.recompute(&State::new(), &KindReadings::default(), NOW);
    assert!(!tracker.due(NOW + 1));
    tracker.note_object(&pod("shop", "a"));
    assert!(!tracker.due(NOW + ISSUES_INTERVAL_MS - 1), "throttled");
    assert!(tracker.due(NOW + ISSUES_INTERVAL_MS));
    tracker.hurry();
    assert!(tracker.due(NOW + 1), "a subscription does not wait");
    tracker.recompute(&State::new(), &KindReadings::default(), NOW + 1);
    assert!(!tracker.due(NOW + ISSUES_REFRESH_MS));
    assert!(tracker.due(NOW + 1 + ISSUES_REFRESH_MS), "time alone");
    assert_eq!(tracker.revision(), 2);
}

#[test]
fn the_list_counts_every_tab_and_dates_what_the_cluster_does_not() {
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    let state = state(PODS);
    tracker.recompute(&state, &readings(NOW), NOW);
    let list = tracker.list();
    assert_eq!(list.pods, Freshness::Live);
    assert_eq!(
        list.counts.open() as usize + list.counts.watching as usize,
        list.open.len() + list.watching.len()
    );
    assert!(list.open.iter().all(|issue| issue.severity.is_open()));
    assert!(list.watching.iter().all(|issue| !issue.severity.is_open()));
    // Sorted: severity, then most affected.
    assert!(list.open.windows(2).all(|pair| {
        kd_api::issues::issue_order(&pair[0], &pair[1]) != std::cmp::Ordering::Greater
    }));
    let node = list
        .open
        .iter()
        .find(|issue| issue.reason == IssueReason::NodeNotReady)
        .expect("the node");
    assert_eq!(node.since, Some(NOW));
    assert!(node.since_observed);
    // Seen again later: still dated by its first sight.
    tracker.recompute(&state, &readings(NOW), NOW + HOUR);
    let node = tracker
        .list()
        .open
        .iter()
        .find(|issue| issue.reason == IssueReason::NodeNotReady)
        .expect("the node");
    assert_eq!(node.since, Some(NOW));
}

#[test]
fn a_refused_reading_is_listed_as_unreadable() {
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    let readings = KindReadings {
        applications: Reading::Forbidden { at: NOW },
        nodes: Reading::Failed {
            code: Code::WatchUnreachable,
            at: NOW,
        },
        ..KindReadings::default()
    };
    let state =
        state("freshness:\n  - {kind: Pod, freshness: {state: forbidden, at: 1794643200000}}\n");
    tracker.recompute(&state, &readings, NOW);
    assert_eq!(
        tracker.list().unreadable,
        [IssueSource::Pods, IssueSource::Applications]
    );
    assert_eq!(
        tracker.list().pods,
        Freshness::Forbidden { at: NOW },
        "the screen tells a refused Pod list"
    );
}

#[test]
fn a_reading_that_becomes_refused_resolves_none_of_its_issues() {
    let state = state(PODS);
    let mut read = readings(NOW);
    if let Reading::Ready { value, .. } = &mut read.persistent_volume_claims {
        value.deleting.push(DeletingObject {
            key: resource_key("", "persistentvolumeclaims", Some("shop"), "data"),
            at: NOW - HOUR,
        });
    }
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    tracker.recompute(&state, &read, NOW);
    tracker.recompute(&state, &read, NOW + 5_000);
    assert_eq!(tracker.list().counts.resolved, 0);
    let at = NOW + 10_000;
    let refused = KindReadings {
        deployments: Reading::Forbidden { at },
        persistent_volume_claims: Reading::Forbidden { at },
        applications: Reading::Forbidden { at },
        certificates: Reading::Forbidden { at },
        // This one is still read, and its Node came back.
        nodes: ready(NodeCounts {
            ready: 3,
            ..NodeCounts::default()
        }),
        ..KindReadings::default()
    };
    tracker.recompute(&state, &refused, at);
    tracker.recompute(&state, &refused, at + RESOLVE_AFTER_MS);
    let list = tracker.list();
    let resolved: Vec<&str> = list
        .resolved
        .iter()
        .map(|resolved| resolved.issue.id.as_str())
        .collect();
    assert_eq!(resolved, ["Node:/node-c#node_not_ready"]);
    // The Pods of this Deployment are still watched.
    let web = deployment("shop", "web");
    find(&list.open, &web, IssueReason::CrashLoopBackOff);
}

/// A state with one crash-looping Pod `web/<name>` (no owner).
fn crashing(names: &[&str]) -> State {
    let mut yaml = String::from(if names.is_empty() {
        "pods: []\n"
    } else {
        "pods:\n"
    });
    for name in names {
        yaml.push_str(&format!(
            "  - meta: {{name: {name}, namespace: web, created_at: 1794640000000}}\n    phase: Running\n    container_statuses: [{{name: app, state: {{waiting: {{reason: CrashLoopBackOff}}}}}}]\n"
        ));
    }
    yaml.push_str("freshness:\n  - {kind: Pod, freshness: {state: live}}\n");
    state(&yaml)
}

#[test]
fn an_open_issue_that_disappears_is_resolved_today() {
    let none = KindReadings::default();
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    let both = crashing(&["a", "b"]);
    tracker.recompute(&both, &none, NOW);
    // `b` is seen once only: a blip, never "resolved".
    tracker.recompute(&crashing(&["a"]), &none, NOW + 5_000);
    assert!(tracker.list().resolved.is_empty());
    tracker.recompute(&crashing(&["a"]), &none, NOW + 10_000);
    // Gone: not resolved yet, it may come back (a Pod the controller replaces).
    tracker.recompute(&crashing(&[]), &none, NOW + 15_000);
    assert!(tracker.list().resolved.is_empty());
    tracker.recompute(&crashing(&["a"]), &none, NOW + 20_000);
    tracker.recompute(&crashing(&[]), &none, NOW + 25_000 + RESOLVE_AFTER_MS / 2);
    tracker.recompute(&crashing(&["a"]), &none, NOW + 25_000 + RESOLVE_AFTER_MS);
    assert!(
        tracker.list().resolved.is_empty(),
        "back within a minute each time: never resolved"
    );
    // Gone for a minute: resolved, dated from the recompute that first missed it.
    let gone_at = NOW + 30_000 + RESOLVE_AFTER_MS;
    tracker.recompute(&crashing(&[]), &none, gone_at);
    assert!(!tracker.due(gone_at + RESOLVE_AFTER_MS - 1));
    assert!(
        tracker.due(gone_at + RESOLVE_AFTER_MS),
        "the end of the wait is a recompute"
    );
    tracker.recompute(&crashing(&[]), &none, gone_at + RESOLVE_AFTER_MS);
    let list = tracker.list();
    assert_eq!(list.counts.resolved, 1);
    let resolved = &list.resolved[0];
    assert_eq!(resolved.issue.cause.key, pod("web", "a"));
    assert_eq!(resolved.cleared_at, gone_at);
    assert_eq!(resolved.lasted, Some(gone_at - 1_794_640_000_000));
    assert!(resolved.issue.chain.is_none());
    // Back again: it leaves "Resolved today".
    tracker.recompute(&crashing(&["a"]), &none, gone_at + 2 * RESOLVE_AFTER_MS);
    assert!(tracker.list().resolved.is_empty());
    assert_eq!(tracker.list().counts.critical, 1);
}

#[test]
fn a_clock_set_back_does_not_keep_a_gone_issue_from_resolving() {
    let none = KindReadings::default();
    let hour = 60 * RESOLVE_AFTER_MS;
    let mut tracker = IssueTracker::with_time_zone(NOW - hour, jiff::tz::TimeZone::UTC);
    tracker.recompute(&crashing(&["a"]), &none, NOW);
    tracker.recompute(&crashing(&["a"]), &none, NOW + 5_000);
    tracker.recompute(&crashing(&[]), &none, NOW + 10_000);
    let back = NOW - 10 * RESOLVE_AFTER_MS;
    assert!(tracker.due(back), "the list goes on at once");
    tracker.recompute(&crashing(&[]), &none, back);
    assert!(tracker.list().resolved.is_empty());
    let end = back + RESOLVE_AFTER_MS;
    assert!(!tracker.due(end - 1) && tracker.due(end));
    tracker.recompute(&crashing(&[]), &none, end);
    assert_eq!(tracker.list().resolved.len(), 1);
}

/// The notifications read every open issue, past the first ones the list sends, once they
/// were seen in two recomputes.
#[test]
fn the_open_issues_are_all_there_once_seen_twice() {
    let names: Vec<String> = (0..ISSUES_MAX_OPEN + 20)
        .map(|index| format!("pod-{index}"))
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let none = KindReadings::default();
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    tracker.recompute(&crashing(&names), &none, NOW);
    assert!(tracker.open_issues().is_empty());
    tracker.recompute(&crashing(&names), &none, NOW + 5_000);
    assert_eq!(tracker.list().open.len(), ISSUES_MAX_OPEN);
    assert_eq!(tracker.open_issues().len(), names.len());
    tracker.recompute(&crashing(&[]), &none, NOW + 10_000);
    assert!(tracker.open_issues().is_empty());
}

#[test]
fn merged_members_are_not_resolved() {
    let state = state(S1);
    let none = KindReadings::default();
    let mut tracker = IssueTracker::with_time_zone(S1_NOW, jiff::tz::TimeZone::UTC);
    // A first recompute without chains (no budget left), then with: the four issues of
    // phase 1 become one, which resolves none of them.
    tracker.recompute(&state, &none, S1_NOW);
    tracker.recompute(&state, &none, S1_NOW + 5_000);
    tracker.recompute(&state, &none, S1_NOW + 10_000);
    tracker.recompute(&state, &none, S1_NOW + 10_000 + RESOLVE_AFTER_MS);
    let list = tracker.list();
    assert_eq!(list.counts.critical, 1, "{:#?}", list.open);
    assert!(list.resolved.is_empty(), "{:#?}", list.resolved);
}

#[test]
fn resolved_today_starts_at_local_midnight_or_at_the_start_of_the_app() {
    let none = KindReadings::default();
    // Started at 20:00 UTC (22:00 at UTC+2); local midnight comes at 22:00 UTC.
    let start = NOW + 12 * HOUR;
    let plus_two = jiff::tz::TimeZone::fixed(jiff::tz::offset(2));
    let tracker = IssueTracker::with_time_zone(start, plus_two.clone());
    assert_eq!(tracker.resolved_since(start), start, "the start is later");
    assert_eq!(
        tracker.resolved_since(start + 3 * HOUR),
        start + 2 * HOUR,
        "local midnight (00:00 at UTC+2 is 22:00 UTC)"
    );
    let mut tracker = IssueTracker::with_time_zone(start, plus_two);
    for (index, at) in [0, 5_000, 10_000, 10_000 + RESOLVE_AFTER_MS]
        .into_iter()
        .enumerate()
    {
        let names: &[&str] = if index < 2 { &["a"] } else { &[] };
        tracker.recompute(&crashing(names), &none, start + at);
    }
    assert_eq!(tracker.list().counts.resolved, 1);
    assert_eq!(tracker.list().resolved_since, start);
    // After local midnight, yesterday's resolved issues are gone.
    tracker.recompute(&crashing(&[]), &none, start + 3 * HOUR);
    assert_eq!(tracker.list().counts.resolved, 0);
    assert_eq!(tracker.list().resolved_since, start + 2 * HOUR);
}

#[test]
fn the_next_engine_keeps_what_was_resolved() {
    let none = KindReadings::default();
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    tracker.recompute(&crashing(&["a"]), &none, NOW);
    tracker.recompute(&crashing(&["a"]), &none, NOW + 5_000);
    tracker.recompute(&crashing(&[]), &none, NOW + 10_000);
    tracker.recompute(&crashing(&[]), &none, NOW + 10_000 + RESOLVE_AFTER_MS);
    let later = NOW + 20_000 + RESOLVE_AFTER_MS;
    let mut next = IssueTracker::with_time_zone(later, jiff::tz::TimeZone::UTC);
    next.restore(tracker.memory());
    // The next engine starts from its own (empty) snapshot: nothing more resolves.
    next.recompute(&crashing(&[]), &none, later);
    next.recompute(&crashing(&[]), &none, later + 2 * RESOLVE_AFTER_MS);
    assert_eq!(next.list().counts.resolved, 1);
    assert_eq!(next.list().resolved_since, NOW, "the start of the app");
}

/// One Pod of the Deployment `shop/api` in a crash loop at the cap of its back-off
/// (restart 31): waiting in its back-off, or running again (`ready` tells whether it
/// got ready since); `finished` is the end of its last run.
fn crash_loop(running: bool, ready: bool, finished: UnixMillis) -> State {
    crash_loop_not_ready_since(running, ready, finished, 1_794_600_000_000)
}

/// [`crash_loop`], its Pod not ready since `since`.
fn crash_loop_not_ready_since(
    running: bool,
    ready: bool,
    finished: UnixMillis,
    since: UnixMillis,
) -> State {
    let container = if running {
        format!(
            "running\n        ready: {ready}\n        last_terminated: {{reason: Error, exit_code: 1, finished_at: {finished}}}"
        )
    } else {
        format!(
            "{{waiting: {{reason: CrashLoopBackOff, message: \"back-off 5m0s restarting failed container\"}}}}\n        last_terminated: {{reason: Error, exit_code: 1, finished_at: {finished}}}"
        )
    };
    api_pod(31, &container, running && ready, since)
}

/// The Pod of `shop/api` a moment after its container ended, before the kubelet says that it
/// waits; `before` is the end of its run before this one.
fn just_ended(restarts: u32, before: UnixMillis, since: UnixMillis) -> State {
    let container = format!(
        "{{terminated: {{reason: Error, exit_code: 1}}}}\n        last_terminated: {{reason: Error, exit_code: 1, finished_at: {before}}}"
    );
    api_pod(restarts, &container, false, since)
}

/// The Pod of `shop/api` whose container restarted `restarts` times and is in the state
/// `container`, `ready` or not since `since`.
fn api_pod(restarts: u32, container: &str, ready: bool, since: UnixMillis) -> State {
    let ready = if ready { "True" } else { "False" };
    state(&format!(
        r#"pods:
  - meta:
      name: api-5f6g-a
      namespace: shop
      created_at: 1794600000000
      labels: {{pod-template-hash: 5f6g}}
      owner_references: [{{kind: ReplicaSet, name: api-5f6g, controller: true}}]
    phase: Running
    conditions:
      - {{condition_type: Ready, status: "{ready}", last_transition_at: {since}}}
    container_statuses:
      - name: app
        restart_count: {restarts}
        state: {container}
freshness:
  - {{kind: Pod, freshness: {{state: live}}}}
"#
    ))
}

/// The Pod of `shop/api` that replaced the crash-looping one, its container being
/// created (not failing yet).
fn api_replaced() -> State {
    state(
        r#"pods:
  - meta:
      name: api-5f6g-b
      namespace: shop
      created_at: 1794643200000
      labels: {pod-template-hash: 5f6g}
      owner_references: [{kind: ReplicaSet, name: api-5f6g, controller: true}]
    phase: Pending
    container_statuses:
      - name: app
        state: {waiting: {reason: ContainerCreating}}
freshness:
  - {kind: Pod, freshness: {state: live}}
"#,
    )
}

/// The Deployment `shop/api` with no available replica, as its reading taken at `at`
/// says.
fn api_unavailable_at(at: UnixMillis) -> KindReadings {
    KindReadings {
        deployments: Reading::Ready {
            value: DeploymentCounts {
                unavailable: vec![UnavailableDeployment {
                    key: deployment("shop", "api"),
                    desired: 1,
                    available: 0,
                }],
                ..DeploymentCounts::default()
            },
            at,
            truncated: false,
        },
        ..KindReadings::default()
    }
}

/// The ids of the open issues of the last list.
fn open_ids(tracker: &IssueTracker) -> Vec<String> {
    tracker
        .list()
        .open
        .iter()
        .map(|issue| issue.id.as_str().to_string())
        .collect()
}

/// The kubelet at the cap of its back-off for 30 minutes: the container of `shop/api`
/// starts again 300 s after each exit, runs `run` ms (`ready`, or killed by its liveness
/// probe), exits, and is said to wait a moment later. The engine notes the Pod each time it
/// changes and recomputes when it is due; the open ids and the number of resolved issues of
/// every recompute.
fn steady_crash_loop(readings: &KindReadings, run: i64, ready: bool) -> Vec<(Vec<String>, u32)> {
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    let back_off = 300_000;
    let mut finished = NOW - MINUTE;
    let mut before = finished - back_off - run;
    let mut seen = Vec::new();
    let mut last_step = None;
    let mut at = NOW;
    while at < NOW + 30 * MINUTE {
        let restart = finished + back_off;
        if at >= restart + run {
            before = finished;
            finished = restart + run;
        }
        let (ended, running) = (at < finished + 15_000, at >= finished + back_off);
        if last_step != Some((ended, running)) {
            tracker.note_all();
            last_step = Some((ended, running));
        }
        if tracker.due(at) {
            let state = if ended {
                just_ended(31, before, 1_794_600_000_000)
            } else {
                crash_loop(running, ready, finished)
            };
            tracker.recompute(&state, readings, at);
            seen.push((open_ids(&tracker), tracker.list().counts.resolved));
        }
        at += 1_000;
    }
    seen
}

#[test]
fn a_crash_loop_between_two_back_offs_is_still_a_crash_loop() {
    let id = "Deployment:shop/api#crash_loop_back_off";
    // Its container runs again 5 min after each exit: one issue all along, with or
    // without the Deployments reading, that never resolves. Without a readiness probe it is
    // ready at each run.
    for (readings, run, ready) in [
        (KindReadings::default(), 90_000, false),
        (api_unavailable_at(NOW), 30_000, false),
        (KindReadings::default(), 9 * MINUTE, false),
        (KindReadings::default(), 90_000, true),
        (KindReadings::default(), 9 * MINUTE, true),
    ] {
        let seen = steady_crash_loop(&readings, run, ready);
        assert!(seen.len() >= 30, "{} recomputes", seen.len());
        for (open, resolved) in &seen {
            assert_eq!(open, &[id], "run {run} ms");
            assert_eq!(*resolved, 0, "run {run} ms");
        }
    }
    // Running again 6 min after its exit (longer than the longest back-off): still in
    // the loop. Past the window (the restart, then the 10 min run after which the
    // kubelet forgets its back-off), not any more.
    let finished = NOW - 6 * MINUTE;
    for ready in [false, true] {
        let issues_at = |at| {
            issues(
                &crash_loop(true, ready, finished),
                &KindReadings::default(),
                at,
            )
        };
        let looping = issues_at(NOW);
        assert_eq!(looping.len(), 1, "ready: {ready}");
        assert_eq!(looping[0].reason, IssueReason::CrashLoopBackOff);
        let later = finished + pods::CRASH_LOOP_WINDOW_MS + 1;
        assert!(issues_at(later).is_empty(), "{:#?}", issues_at(later));
        if ready {
            assert_eq!(looping[0].since, Some(finished), "not the age of the Pod");
        }
    }
}

/// A container that is ready again after its one crash is well, and so is one whose run ended
/// well: a crash loop takes two ends, the last one in error.
#[test]
fn a_container_that_runs_well_again_is_no_crash_loop() {
    let found = |restarts: u32, ready: bool, end: &str| {
        let container = format!(
            "running\n        ready: {ready}\n        last_terminated: {{{end}, finished_at: {}}}",
            NOW - MINUTE
        );
        let pod = api_pod(restarts, &container, ready, NOW - MINUTE);
        issues(&pod, &KindReadings::default(), NOW).len()
    };
    let crashed = "reason: Error, exit_code: 1";
    assert_eq!(found(1, true, crashed), 0);
    assert_eq!(found(2, true, crashed), 1);
    assert_eq!(found(1, false, crashed), 1);
    for ready in [true, false] {
        assert_eq!(found(7, ready, "reason: Completed, exit_code: 0"), 0);
        // Nobody saw this end: the Node restarted, and all its containers with it.
        assert_eq!(found(7, ready, "reason: Unknown, exit_code: 255"), 0);
    }
}

/// Docker and CRI-O call the end of a Node an error of its containers. The kubelet says that
/// its machine started again: only what ended since tells of a crash loop.
#[test]
fn what_ended_before_its_node_restarted_is_no_crash_loop() {
    let found = |end: &str, node: &str, rebooted_at: UnixMillis| {
        let finished = NOW - 2 * MINUTE;
        let container = format!(
            "running\n        ready: true\n        last_terminated: {{{end}, finished_at: {finished}}}"
        );
        let mut state = api_pod(7, &container, true, NOW - MINUTE);
        for pod in state.pods.values_mut() {
            pod.node_name = Some(Sym::new("worker-1"));
        }
        let name = format!("{node}.18865a3b5d0f3a11");
        let event = EventCompact {
            meta: Meta {
                name: Sym::new(&name),
                namespace: Some(Sym::new("default")),
                ..Meta::default()
            },
            involved: InvolvedObject {
                kind: Sym::new("Node"),
                name: Sym::new(node),
                ..InvolvedObject::default()
            },
            event_type: EventType::Warning,
            reason: Some(Sym::new("Rebooted")),
            count: 1,
            first_at: Some(rebooted_at),
            ..EventCompact::default()
        };
        let key = ObjectKey::namespaced(Kind::Event, "default", &name);
        state.events.insert(key, event);
        issues(&state, &KindReadings::default(), NOW).len()
    };
    for end in [
        "reason: Error, exit_code: 255",
        "reason: Error, exit_code: 137",
    ] {
        assert_eq!(found(end, "worker-1", NOW - MINUTE), 0, "{end}");
        assert_eq!(found(end, "worker-1", NOW - 3 * MINUTE), 1, "{end}: since");
        assert_eq!(found(end, "worker-2", NOW - MINUTE), 1, "{end}: another");
        assert_eq!(
            found(end, "worker-1.lab", NOW - MINUTE),
            1,
            "{end}: another"
        );
    }
}

/// Its last crash is a quarter of an hour old: the problem is resolved from then on.
#[test]
fn a_crash_loop_ends_when_its_last_crash_is_old() {
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    let mut look = |at| {
        tracker.note_all();
        tracker.recompute(&crash_loop(true, true, NOW), &KindReadings::default(), at);
        (open_ids(&tracker).len(), tracker.list().counts.resolved)
    };
    let over = NOW + pods::CRASH_LOOP_WINDOW_MS;
    assert_eq!(look(NOW), (1, 0));
    assert_eq!(look(over), (1, 0));
    assert_eq!(look(over + 1_000), (0, 0));
    assert_eq!(look(over + 1_000 + RESOLVE_AFTER_MS), (0, 1));
}

/// A container without a readiness probe is ready while it runs: its Pod stops being ready
/// again at each exit. The problem is still the one that began with the first of them.
#[test]
fn a_crash_loop_keeps_its_title_and_its_start_at_each_exit() {
    let id = "Deployment:shop/api#crash_loop_back_off";
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    let first = NOW - 5 * MINUTE;
    let mut last = first;
    let mut at = NOW - 4 * MINUTE;
    for restart in 1..5 {
        let exit = at + 40_000;
        for (at, state) in [
            (at, crash_loop_not_ready_since(false, false, last, last)),
            (at + 20_000, crash_loop(true, true, last)),
            (exit, just_ended(restart, last, exit)),
        ] {
            tracker.note_all();
            tracker.recompute(&state, &KindReadings::default(), at);
            let open = &tracker.list().open;
            assert_eq!(open_ids(&tracker), [id], "restart {restart}");
            assert_eq!(open[0].since, Some(first), "restart {restart}");
            assert_eq!(tracker.list().counts.resolved, 0);
        }
        last = exit;
        at = exit + 10_000;
    }
}

/// A container that ends in error for the first time is no crash loop yet, nor is one whose
/// last error is old.
#[test]
fn a_first_failure_is_no_crash_loop() {
    let failed = |state: &State| issues(state, &KindReadings::default(), NOW)[0].reason;
    let old = NOW - pods::CRASH_LOOP_WINDOW_MS - 1;
    assert_eq!(
        failed(&just_ended(0, NOW - MINUTE, NOW)),
        IssueReason::ContainerFailed
    );
    assert_eq!(
        failed(&just_ended(3, old, NOW)),
        IssueReason::ContainerFailed
    );
    assert_eq!(
        failed(&just_ended(3, NOW - MINUTE, NOW)),
        IssueReason::CrashLoopBackOff
    );
}

#[test]
fn a_replaced_pod_keeps_its_row_while_the_reading_says_unavailable() {
    let id = "Deployment:shop/api#crash_loop_back_off";
    let unavailable = "Deployment:shop/api#deployment_unavailable";
    let finished = NOW - MINUTE;
    let looping = crash_loop(false, false, finished);
    for fresh in [false, true] {
        let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
        let mut at = NOW;
        for _ in 0..3 {
            tracker.note_all();
            tracker.recompute(&looping, &api_unavailable_at(NOW), at);
            at += 5_000;
        }
        assert_eq!(open_ids(&tracker), [id]);
        // The Pod is replaced: its new container is being created for 30 s.
        let gone_at = at;
        for _ in 0..6 {
            // A reading taken before the Pod went echoes it: dropped. One taken since
            // keeps the row of the crash loop (its id, its title).
            let read_at = if fresh { gone_at + 1 } else { NOW };
            tracker.note_all();
            tracker.recompute(&api_replaced(), &api_unavailable_at(read_at), at);
            let open = open_ids(&tracker);
            if fresh {
                assert_eq!(open, [id], "held at +{}", at - gone_at);
                assert_eq!(
                    tracker.list().open[0].facts.replicas.map(|r| r.desired),
                    Some(1)
                );
            } else {
                assert!(open.is_empty(), "{open:?}");
            }
            at += 5_000;
        }
        // The new Pod crash-loops: the same issue, never resolved.
        tracker.note_all();
        tracker.recompute(&looping, &api_unavailable_at(at), at);
        assert_eq!(open_ids(&tracker), [id]);
        tracker.recompute(&looping, &api_unavailable_at(at), at + RESOLVE_AFTER_MS);
        assert_eq!(tracker.list().counts.resolved, 0, "fresh: {fresh}");
    }
    // Gone for longer than the wait while a fresh reading still says unavailable: the
    // crash loop resolves (dated when the Pod went), the reading tells its own issue.
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    tracker.recompute(&looping, &api_unavailable_at(NOW), NOW);
    tracker.recompute(&looping, &api_unavailable_at(NOW), NOW + 5_000);
    let gone_at = NOW + 10_000;
    tracker.recompute(&api_replaced(), &api_unavailable_at(gone_at), gone_at);
    assert_eq!(open_ids(&tracker), [id]);
    let end = gone_at + RESOLVE_AFTER_MS;
    tracker.recompute(&api_replaced(), &api_unavailable_at(gone_at), end);
    assert_eq!(open_ids(&tracker), [unavailable]);
    let list = tracker.list();
    assert_eq!(list.resolved.len(), 1);
    assert_eq!(list.resolved[0].issue.id.as_str(), id);
    assert_eq!(list.resolved[0].cleared_at, gone_at);
}

/// `search/indexer`: 2 of its 3 Pods cannot pull their image since 08:00 − 1h12m, or
/// every Pod runs (`fixed`).
fn indexer(fixed: bool) -> State {
    let mut yaml = String::from("pods:\n");
    for (index, name) in ["a", "b", "c"].iter().enumerate() {
        let failing = !fixed && index < 2;
        let (phase, ready, container) = if failing {
            (
                "Pending",
                "\"False\"",
                "{name: app, state: {waiting: {reason: ImagePullBackOff, message: \"Back-off pulling image\"}}}",
            )
        } else {
            (
                "Running",
                "\"True\"",
                "{name: app, ready: true, state: running}",
            )
        };
        yaml.push_str(&format!(
            "  - meta: {{name: indexer-6c7d-{name}, namespace: search, created_at: 1794638880000, labels: {{pod-template-hash: 6c7d}}, owner_references: [{{kind: ReplicaSet, name: indexer-6c7d, controller: true}}]}}\n    phase: {phase}\n    conditions: [{{condition_type: Ready, status: {ready}, last_transition_at: 1794638880000}}]\n    container_statuses: [{container}]\n"
        ));
    }
    yaml.push_str("freshness:\n  - {kind: Pod, freshness: {state: live}}\n");
    state(&yaml)
}

#[test]
fn an_image_pull_fixed_while_the_reading_lags_resolves_as_itself() {
    let id = "Deployment:search/indexer#image_pull";
    // The Deployments reading (every 2 min on a live host), taken while the Pods failed.
    let lagging = KindReadings {
        deployments: ready(DeploymentCounts {
            unavailable: vec![UnavailableDeployment {
                key: deployment("search", "indexer"),
                desired: 3,
                available: 1,
            }],
            ..DeploymentCounts::default()
        }),
        ..KindReadings::default()
    };
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    let mut at = NOW;
    for _ in 0..3 {
        tracker.note_all();
        tracker.recompute(&indexer(false), &lagging, at);
        at += 5_000;
    }
    assert_eq!(open_ids(&tracker), [id]);
    // Fixed; for 2 min the reading still says 1/3: it tells nothing the Pods did not.
    let fixed_at = at;
    while at < fixed_at + 2 * MINUTE {
        tracker.note_all();
        tracker.recompute(&indexer(true), &lagging, at);
        assert!(open_ids(&tracker).is_empty(), "{:?}", open_ids(&tracker));
        at += 5_000;
    }
    // The reading caught up.
    let caught_up = KindReadings {
        deployments: Reading::Ready {
            value: DeploymentCounts::default(),
            at,
            truncated: false,
        },
        ..KindReadings::default()
    };
    tracker.note_all();
    tracker.recompute(&indexer(true), &caught_up, at);
    tracker.recompute(&indexer(true), &caught_up, at + RESOLVE_AFTER_MS);
    let list = tracker.list();
    assert!(list.open.is_empty());
    let resolved: Vec<(&str, UnixMillis, Option<i64>)> = list
        .resolved
        .iter()
        .map(|resolved| {
            (
                resolved.issue.id.as_str(),
                resolved.cleared_at,
                resolved.lasted,
            )
        })
        .collect();
    assert_eq!(
        resolved,
        [(id, fixed_at, Some(fixed_at - 1_794_638_880_000))],
        "the image pull, with its own length"
    );
}

#[test]
fn a_reason_that_changes_is_not_a_resolution() {
    let certificate = |not_after: UnixMillis| CertificateState {
        key: ObjectKey {
            kind: Kind::Resource(certificates()),
            namespace: Some("web".to_string()),
            name: "shop-tls".to_string(),
        },
        ready: Some("True".to_string()),
        secret: Some("shop-tls".to_string()),
        message: None,
        not_before: None,
        not_after: Some(not_after),
        renewal_at: None,
        never_issued: false,
    };
    let readings = |not_after| KindReadings {
        certificates: ready(CertificateCounts {
            attention: vec![certificate(not_after)],
            ..CertificateCounts::default()
        }),
        ..KindReadings::default()
    };
    let not_after = NOW + 2 * DAY;
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    tracker.recompute(&State::new(), &readings(not_after), NOW);
    tracker.recompute(&State::new(), &readings(not_after), NOW + 5_000);
    assert_eq!(
        tracker.list().open[0].reason,
        IssueReason::CertificateExpiring
    );
    // It expires: the same Certificate, worse. Nothing resolved.
    for step in 1..4 {
        tracker.recompute(
            &State::new(),
            &readings(not_after),
            not_after + step * RESOLVE_AFTER_MS,
        );
    }
    let list = tracker.list();
    assert_eq!(list.open[0].reason, IssueReason::CertificateExpired);
    assert!(list.resolved.is_empty(), "{:#?}", list.resolved);
    // Renewed: the expired issue resolves, once.
    let renewed = not_after + 4 * RESOLVE_AFTER_MS;
    tracker.recompute(&State::new(), &KindReadings::default(), renewed);
    tracker.recompute(
        &State::new(),
        &KindReadings::default(),
        renewed + RESOLVE_AFTER_MS,
    );
    let resolved: Vec<IssueReason> = tracker
        .list()
        .resolved
        .iter()
        .map(|resolved| resolved.issue.reason)
        .collect();
    assert_eq!(resolved, [IssueReason::CertificateExpired]);
}

#[test]
fn a_merge_that_splits_on_a_stale_watch_is_not_resolved() {
    let live = state(SECRET_ABSENT);
    let stale = state(&SECRET_ABSENT.replace(
        "{kind: Secret, namespace: shop, freshness: {state: live}}",
        "{kind: Secret, namespace: shop, freshness: {state: possibly_stale, last_proof: 1763107000000}}",
    ));
    let none = KindReadings::default();
    let mut tracker = IssueTracker::with_time_zone(S1_NOW, jiff::tz::TimeZone::UTC);
    let mut at = S1_NOW;
    let mut ids = Vec::new();
    for (state, minutes) in [(&live, 1), (&live, 1), (&stale, 3), (&live, 1)] {
        for _ in 0..minutes {
            tracker.note_all();
            tracker.recompute(state, &none, at);
            at += RESOLVE_AFTER_MS;
        }
        ids.push(
            tracker
                .list()
                .open
                .iter()
                .map(|issue| issue.id.as_str().to_string())
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(ids[1], ["Secret:shop/shared#chain_cause"]);
    assert_eq!(ids[2].len(), 2, "split while the Secret watch may be stale");
    assert_eq!(ids[3], ["Secret:shop/shared#chain_cause"], "merged again");
    assert!(
        tracker.list().resolved.is_empty(),
        "its Pods never stopped failing: {:#?}",
        tracker.list().resolved
    );
}

#[test]
fn a_cause_fixed_before_its_dependants_resolves() {
    // S1: the store is fixed first; its ExternalSecrets and its Pod fail on for a
    // while (until ESO syncs again and the kubelet retries), blaming the store no more.
    let broken = state(S1);
    let store_ready = S1.replace(
        "        status: \"False\"\n        reason: ValidationFailed\n",
        "        status: \"True\"\n        reason: Valid\n",
    );
    assert_ne!(store_ready, S1);
    let store_fixed = state(&store_ready);
    let none = KindReadings::default();
    let store = "SecretStore:payments/source#secret_store_denied";
    let mut tracker = IssueTracker::with_time_zone(S1_NOW, jiff::tz::TimeZone::UTC);
    let mut at = S1_NOW;
    for _ in 0..3 {
        tracker.note_all();
        tracker.recompute(&broken, &none, at);
        at += 20_000;
    }
    assert_eq!(open_ids(&tracker), [store]);
    assert_eq!(tracker.list().open[0].members.len(), 4);
    let fixed_at = at;
    for _ in 0..6 {
        tracker.note_all();
        tracker.recompute(&store_fixed, &none, at);
        let open = open_ids(&tracker);
        assert!(
            !open.is_empty() && !open.iter().any(|id| id == store),
            "{open:?}"
        );
        at += 20_000;
    }
    // The store issue is "Resolved today" while its dependants still fail, dated when
    // the store was fixed.
    let list = tracker.list();
    let resolved: Vec<(&str, UnixMillis)> = list
        .resolved
        .iter()
        .map(|resolved| (resolved.issue.id.as_str(), resolved.cleared_at))
        .collect();
    assert_eq!(resolved, [(store, fixed_at)]);
    assert!(list.counts.critical > 0);
}

#[test]
fn the_sent_issues_get_their_chains_first() {
    // More Critical issues than the Open tab sends, all with chains that may merge
    // (bare Pods that cannot pull their image), and Needs attention issues the list
    // sends in their own places (Deployments unschedulable for an hour).
    let mut yaml = String::from("pods:\n");
    for index in 0..200 {
        yaml.push_str(&format!(
            "  - meta: {{name: pull-{index:03}, namespace: web, created_at: 1794600000000}}\n    phase: Pending\n    container_statuses: [{{name: app, state: {{waiting: {{reason: ImagePullBackOff}}}}}}]\n"
        ));
    }
    for index in 0..30 {
        yaml.push_str(&format!(
            "  - meta: {{name: big{index:02}-9z-a, namespace: batch, created_at: 1794600000000, labels: {{pod-template-hash: 9z}}, owner_references: [{{kind: ReplicaSet, name: big{index:02}-9z, controller: true}}]}}\n    phase: Pending\n    conditions:\n      - {{condition_type: PodScheduled, status: \"False\", reason: Unschedulable, message: \"0/3 nodes are available\", last_transition_at: 1794600000000}}\n"
        ));
    }
    yaml.push_str("freshness:\n  - {kind: Pod, freshness: {state: live}}\n");
    let state = state(&yaml);
    let none = KindReadings::default();
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    // 100 issues sent, 64 chains per recompute: two recomputes give each its chain.
    tracker.recompute(&state, &none, NOW);
    tracker.recompute(&state, &none, NOW + ISSUES_INTERVAL_MS);
    let list = tracker.list();
    let sent = |severity| {
        list.open
            .iter()
            .filter(|issue| issue.severity == severity)
            .collect::<Vec<_>>()
    };
    let attention = sent(IssueSeverity::NeedsAttention);
    let critical = sent(IssueSeverity::Critical);
    assert_eq!(
        (critical.len(), attention.len()),
        (75, kd_api::issues::ISSUES_MIN_NEEDS_ATTENTION)
    );
    assert!(attention.iter().all(|issue| issue.chain.is_some()));
    assert!(critical.iter().all(|issue| issue.chain.is_some()));
    assert!(
        tracker.timing().expect("timed").merge.pending() > 0,
        "the others wait"
    );
}

#[test]
fn the_chain_budget_goes_to_the_chains_the_cache_keeps() {
    // More failing ExternalSecrets than the cache keeps, and crash loops that the list
    // sends first (more affected).
    let count = merge::CHAIN_CACHE_MAX + 20;
    let mut yaml = String::from("external_secrets:\n");
    for index in 0..count {
        yaml.push_str(&format!(
            "  - meta: {{name: es-{index:04}, namespace: shop}}\n    store_ref: {{kind: SecretStore, name: s}}\n    status:\n      conditions: [{{condition_type: Ready, status: \"False\", last_transition_at: 1794600000000}}]\n"
        ));
    }
    yaml.push_str("pods:\n");
    for index in 0..6 {
        for replica in ["a", "b"] {
            yaml.push_str(&format!(
                "  - meta: {{name: crash{index}-1a-{replica}, namespace: web, labels: {{pod-template-hash: 1a}}, owner_references: [{{kind: ReplicaSet, name: crash{index}-1a, controller: true}}]}}\n    phase: Running\n    container_statuses: [{{name: app, state: {{waiting: {{reason: CrashLoopBackOff}}}}}}]\n"
            ));
        }
    }
    yaml.push_str("freshness:\n  - {kind: Pod, freshness: {state: live}}\n");
    let state = state(&yaml);
    let none = KindReadings::default();
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    let mut at = NOW;
    let mut rounds = 0;
    // A recompute follows while chains are left, after the throttle only.
    loop {
        tracker.recompute(&state, &none, at);
        rounds += 1;
        let timing = tracker.timing().expect("timed");
        if timing.merge.pending() == 0 {
            break;
        }
        assert!(!tracker.due(at + ISSUES_INTERVAL_MS - 1));
        assert!(tracker.due(at + ISSUES_INTERVAL_MS), "chains are left");
        at += ISSUES_INTERVAL_MS;
        assert!(rounds < 64, "it settles");
    }
    let timing = tracker.timing().expect("timed");
    assert_eq!(timing.merge.beyond, count + 6 - merge::CHAIN_CACHE_MAX);
    assert_eq!(tracker.cached_chains(), merge::CHAIN_CACHE_MAX);
    // The crash loops the list sends got their chains first.
    let list = tracker.list();
    let crash: Vec<&Issue> = list
        .open
        .iter()
        .filter(|issue| issue.reason == IssueReason::CrashLoopBackOff)
        .collect();
    assert_eq!(crash.len(), 6);
    assert!(crash.iter().all(|issue| issue.chain.is_some()));
    // Settled: nothing is computed again, nothing is due.
    tracker.recompute(&state, &none, at + ISSUES_INTERVAL_MS);
    let timing = tracker.timing().expect("timed");
    assert_eq!((timing.merge.computed, timing.merge.pending()), (0, 0));
    assert!(!tracker.due(at + 2 * ISSUES_INTERVAL_MS));
}

#[test]
fn each_group_of_the_open_tab_keeps_its_places() {
    // More Critical issues than the list sends, and Needs attention ones.
    let names: Vec<String> = (0..120).map(|index| format!("p{index:03}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let state = crashing(&names);
    let readings = KindReadings {
        persistent_volume_claims: ready(PvcCounts {
            pending: 30,
            pending_claims: (0..30)
                .map(|index| {
                    resource_key(
                        "",
                        "persistentvolumeclaims",
                        Some("batch"),
                        &format!("c{index:02}"),
                    )
                })
                .collect(),
            ..PvcCounts::default()
        }),
        ..KindReadings::default()
    };
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    tracker.recompute(&state, &readings, NOW);
    let list = tracker.list();
    assert_eq!(
        (list.counts.critical, list.counts.needs_attention),
        (120, 30)
    );
    let sent = |severity| {
        list.open
            .iter()
            .filter(|issue| issue.severity == severity)
            .count()
    };
    assert_eq!(list.open.len(), kd_api::issues::ISSUES_MAX_OPEN);
    assert_eq!(
        sent(IssueSeverity::NeedsAttention),
        kd_api::issues::ISSUES_MIN_NEEDS_ATTENTION
    );
    assert_eq!(sent(IssueSeverity::Critical), 75);
    assert_eq!(list.more_open, 150 - 100);
    // Few Critical issues: the Needs attention ones take the places left.
    let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    tracker.recompute(&crashing(&names[..10]), &readings, NOW);
    let list = tracker.list();
    assert_eq!(list.open.len(), 40);
    assert_eq!(list.more_open, 0);
}

#[test]
fn readings_that_say_the_same_give_the_same_issues() {
    let a = readings(NOW);
    let mut b = readings(NOW);
    if let Reading::Ready { at, .. } = &mut b.nodes {
        *at = NOW + HOUR;
    }
    b.services = ready(kd_api::overview::ServiceCounts::default());
    assert_eq!(
        IssueReadings::of(&a),
        IssueReadings::of(&b),
        "only the time"
    );
    b.nodes = Reading::Forbidden { at: NOW };
    assert_ne!(IssueReadings::of(&a), IssueReadings::of(&b));
}

/// One open issue per object that does not go away, 15 minutes after it had to be gone:
/// from the watches, the readings and the table of the Namespaces.
#[test]
fn an_object_that_does_not_go_away_needs_attention_after_15_minutes() {
    let state = state(
        r#"
now: 1794643200000
pods:
  - meta: { name: on-dead-node, namespace: shop, deleted_at: 1794642300000 }
    phase: Running
  - meta: { name: leaving, namespace: shop, deleted_at: 1794642300001 }
    phase: Running
external_secrets:
  - meta: { name: api, namespace: payments, deleted_at: 1794600000000 }
"#,
    );
    let deleting = |key: ObjectKey| DeletingObject {
        key,
        at: NOW - 60 * 60_000,
    };
    let claim = resource_key("", "persistentvolumeclaims", Some("shop"), "data");
    let app = resource_key("argoproj.io", "applications", Some("argocd"), "checkout");
    let cert = resource_key("cert-manager.io", "certificates", Some("shop"), "tls");
    let namespace = resource_key("", "namespaces", None, "legacy");
    let readings = KindReadings {
        persistent_volume_claims: ready(PvcCounts {
            deleting: vec![deleting(claim.clone())],
            ..PvcCounts::default()
        }),
        applications: ready(ApplicationCounts {
            deleting: vec![deleting(app.clone())],
            ..ApplicationCounts::default()
        }),
        certificates: ready(CertificateCounts {
            deleting: vec![deleting(cert.clone())],
            ..CertificateCounts::default()
        }),
        ..KindReadings::default()
    };
    let mut tracker = IssueTracker::new(NOW);
    tracker.recompute(&state, &readings, NOW);
    assert!(!tracker.due(NOW + ISSUES_INTERVAL_MS));
    tracker.note_namespaces(vec![deleting(namespace.clone())]);
    assert!(tracker.due(NOW + ISSUES_INTERVAL_MS));
    // An engine made again keeps the Namespaces it was told.
    let mut next = IssueTracker::new(NOW);
    next.restore(tracker.memory());
    next.recompute(&state, &readings, NOW);

    let open = &next.list().open;
    let external_secret = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "api");
    let expected = [
        (pod("shop", "on-dead-node"), "Pod", IssueArea::Workloads),
        (
            external_secret,
            "ExternalSecret",
            IssueArea::ExternalSecrets,
        ),
        (namespace, "Namespace", IssueArea::Cluster),
        (claim, "PersistentVolumeClaim", IssueArea::Storage),
        (app, "Application", IssueArea::ArgoCd),
        (cert, "Certificate", IssueArea::CertManager),
    ];
    for (key, kind, area) in &expected {
        let issue = find(open, key, IssueReason::StuckDeletion);
        assert_eq!(issue.severity, IssueSeverity::NeedsAttention);
        assert_eq!((issue.cause.kind.as_str(), issue.area), (*kind, *area));
        assert_eq!(issue.cause.state.as_deref(), Some("Terminating"));
        assert_eq!(issue.affected.count, 1);
        assert!(!issue.since_observed);
    }
    let stuck = |issue: &&Issue| issue.reason == IssueReason::StuckDeletion;
    let stuck = open.iter().filter(stuck).count();
    assert_eq!(stuck, expected.len(), "not the one of 14 min 59 s");
}

const DATABASE: &str = r#"
now: 1794643200000
pods:
  - meta: {name: db-0, namespace: shop}
    phase: Running
    pvc_claims: [data-db-0]
    conditions: [{condition_type: Ready, status: "True"}]
    container_statuses: [{name: app, ready: true, state: running}]
  - meta: {name: backup-1, namespace: shop}
    phase: Running
    pvc_claims: [data-db-0]
    conditions: [{condition_type: Ready, status: "True"}]
    container_statuses: [{name: app, ready: true, state: running}]
  # It ended: what it mounted is not measured any more.
  - meta: {name: import-1, namespace: shop}
    phase: Succeeded
    pvc_claims: [scratch]
"#;

fn full_volume(namespace: &str, name: &str, used: u64) -> FullVolume {
    FullVolume {
        claim: resource_key("", "persistentvolumeclaims", Some(namespace), name),
        fill: kd_api::issues::VolumeFill {
            limit: kd_api::volume_usage::VolumeLimit::Bytes,
            filled: kd_api::volume_usage::Filled { used, total: 1_000 },
        },
    }
}

#[test]
fn a_volume_nearly_full_is_an_issue_of_its_claim_with_the_pods_that_mount_it() {
    let state = state(DATABASE);
    let full = |used| {
        let volumes = [
            full_volume("shop", "data-db-0", used),
            full_volume("shop", "scratch", 990),
            // The same name in a namespace whose Pods the app does not hold.
            full_volume("bank", "data-db-0", 990),
        ];
        let mut drafts = volumes::full_volumes(&state, &volumes);
        assert_eq!(drafts.len(), 1, "{drafts:#?}");
        drafts.remove(0).finish()
    };
    let issue = full(941);
    assert_eq!(
        issue.id.as_str(),
        "PersistentVolumeClaim:shop/data-db-0#volume_nearly_full"
    );
    assert_eq!(
        (issue.severity, issue.area),
        (IssueSeverity::NeedsAttention, IssueArea::Storage)
    );
    assert_eq!(
        issue.affected.sample,
        [pod("shop", "backup-1"), pod("shop", "db-0")]
    );
    // What the assistant reads of an issue has no number (M18).
    assert_eq!((&issue.cause.state, &issue.cause.message), (&None, &None));
    let severity = |used| full(used).severity;
    assert_eq!(severity(969), IssueSeverity::NeedsAttention);
    assert_eq!(severity(970), IssueSeverity::Critical);
}

#[test]
fn a_volume_is_resolved_when_it_was_measured_again_and_not_when_nobody_can_tell() {
    let none = KindReadings::default();
    let state = state(DATABASE);
    let full = || Some(vec![full_volume("shop", "data-db-0", 950)]);
    let counts = |tracker: &IssueTracker| {
        let counts = tracker.list().counts;
        (counts.open(), counts.resolved)
    };
    let open = || {
        let mut tracker = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
        tracker.note_volumes(full());
        tracker.recompute(&state, &none, NOW);
        tracker.recompute(&state, &none, NOW + 5_000);
        assert_eq!(counts(&tracker), (1, 0));
        tracker.note_volumes(full());
        assert!(!tracker.due(NOW + 10_000), "the same volumes say nothing");
        tracker
    };
    let after = |mut tracker: IssueTracker, volumes: Option<Vec<FullVolume>>| {
        tracker.note_volumes(volumes);
        assert!(tracker.due(NOW + 10_000));
        tracker.recompute(&state, &none, NOW + 10_000);
        tracker.recompute(&state, &none, NOW + 10_000 + RESOLVE_AFTER_MS);
        counts(&tracker)
    };
    assert_eq!(
        after(open(), Some(Vec::new())),
        (0, 1),
        "somebody made room"
    );
    assert_eq!(after(open(), None), (0, 0), "the Prometheus is gone");

    // Another partition of the same context keeps them.
    let mut next = IssueTracker::with_time_zone(NOW, jiff::tz::TimeZone::UTC);
    next.restore(open().memory());
    next.recompute(&state, &none, NOW + 10_000);
    assert_eq!(counts(&next), (1, 0));
}
