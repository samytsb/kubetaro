//! How full the volumes are over the in-process fake cluster: the list of the claims asks the
//! Prometheus the user picked once, through the API server, its rows get the numbers, and the
//! detail of a claim asks for nothing more. A 403 gives its command. The volumes nearly full are
//! issues, whatever shows.

use kd_api::codes::param;
use kd_api::issues::{IssueReason, IssueSeverity};
use kd_api::resources::ResourceId;
use kd_api::usage_history::PrometheusTarget;
use kd_api::volume_usage::{Unmeasured, VolumeUse, VolumesState};
use kd_api::{Code, Command, Event, Kind, ObjectKey};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{CONTEXT, next_matching, send};
use super::tests::{Fixture, pods_cluster, start_live, wait_live, wait_until};
use crate::live::LiveHost;

const QUERY_RANGE: &str =
    "/api/v1/namespaces/monitoring/services/prometheus-operated:9090/proxy/api/v1/query_range";
const LIST: &str = "/api/v1/persistentvolumeclaims";
const GI: u64 = 1 << 30;

fn connected(fixture: &Fixture, server: &FakeApiServer) -> LiveHost {
    let host = start_live(fixture.config(Some(CONTEXT)), server);
    wait_live(&host, |status| status.connection.identity.is_confirmed());
    host
}

fn claims() -> ResourceId {
    ResourceId::of("", "persistentvolumeclaims")
}

fn show(claim: Option<ObjectKey>) -> Command {
    Command::ShowVolumes {
        prometheus: PrometheusTarget::parse("monitoring/prometheus-operated:9090")
            .expect("a Service"),
        namespaces: Vec::new(),
        claim,
    }
}

/// Serves the claims beside the Pods: the discovery of the other tests has none.
fn serve_claims(server: &FakeApiServer) {
    let resource = |plural: &str, kind: &str, scope: &str| {
        json!({"resource": plural, "responseKind": {"kind": kind}, "scope": scope,
            "verbs": ["get", "list", "watch"]})
    };
    let core = json!({"kind": "APIGroupDiscoveryList", "items": [
        {"metadata": {}, "versions": [{"version": "v1", "resources": [
            resource("pods", "Pod", "Namespaced"),
            resource("events", "Event", "Namespaced"),
            resource("namespaces", "Namespace", "Cluster"),
            resource("persistentvolumeclaims", "PersistentVolumeClaim", "Namespaced"),
        ]}]}
    ]});
    server.always(
        RouteMatch::get("/api"),
        FakeResponse::json(200, &core.to_string()),
    );
    // Registered first: a watch is a GET of the list too.
    server.always(
        RouteMatch::get(LIST).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    // The route of the two claims every fake cluster has, for its overview.
    server.always(
        RouteMatch::get(LIST).query("limit", "500"),
        FakeResponse::json(200, &table().to_string()),
    );
}

/// The Pod `db-0`, which mounts `data-db-0` and `raw-db-0`.
fn pod() -> Value {
    let mounts =
        |claim: &str| json!({"name": claim, "persistentVolumeClaim": {"claimName": claim}});
    json!({
        "metadata": {
            "namespace": "payments", "name": "db-0", "resourceVersion": "1",
            "uid": "7b3c1f0e-5a7d-4c1e-9d55-0a4f6b1c2d3e",
            "creationTimestamp": "2026-11-01T00:00:00Z",
        },
        "spec": {
            "nodeName": "worker-1",
            "containers": [{"name": "db"}],
            "volumes": [mounts("data-db-0"), mounts("raw-db-0")],
        },
        "status": {"phase": "Running"},
    })
}

/// The list of three claims, as a table of the API server.
fn table() -> Value {
    let column = |name: &str| json!({"name": name, "type": "string", "format": "", "priority": 0});
    let row = |name: &str| {
        json!({
            "cells": [name, "Bound", "10Gi", "Filesystem"],
            "object": {"kind": "PartialObjectMetadata", "apiVersion": "meta.k8s.io/v1",
                "metadata": {"name": name, "namespace": "payments", "uid": name,
                    "creationTimestamp": "2026-11-01T00:00:00Z"}},
        })
    };
    json!({
        "kind": "Table", "apiVersion": "meta.k8s.io/v1",
        "metadata": {"resourceVersion": "10"},
        "columnDefinitions": [
            column("Name"), column("Status"), column("Capacity"), column("VolumeMode"),
        ],
        "rows": [row("data-db-0"), row("raw-db-0"), row("old")],
    })
}

/// 9 of 10 Gi used on `data-db-0`, at the last instant asked for.
fn numbers(minute: i64) -> Value {
    let gauge = |name: &str, value: u64| {
        json!({
            "metric": {"__name__": format!("kubelet_volume_stats_{name}"),
                "namespace": "payments", "persistentvolumeclaim": "data-db-0"},
            "values": [[minute, value.to_string()], [minute + 60, value.to_string()]],
        })
    };
    json!({"status": "success", "data": {"resultType": "matrix", "result": [
        gauge("used_bytes", 9 * GI), gauge("available_bytes", GI), gauge("capacity_bytes", 10 * GI),
    ]}})
}

/// The next state that is not a wait, with the volume of the claim.
fn settled(host: &LiveHost) -> (VolumesState, Option<VolumeUse>) {
    let event = next_matching(
        host,
        &mut Vec::new(),
        |event| matches!(event, Event::VolumesUpdated { state, .. } if *state != VolumesState::Reading),
    );
    match event {
        Event::VolumesUpdated { state, claim } => (state, claim.and_then(|claim| claim.volume)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_list_of_the_claims_asks_the_prometheus_once_and_fills_its_rows() {
    let server = pods_cluster("jane", &[pod()]);
    serve_claims(&server);
    // The minute of the request, or the one after when it turns meanwhile.
    let minute = crate::clock::system_now() / 60_000 * 60;
    server.always(
        RouteMatch::get(QUERY_RANGE),
        FakeResponse::json(200, &numbers(minute).to_string()),
    );
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let asked = || server.requests_to(QUERY_RANGE).len();
    let kinds = host.kinds();
    wait_until("the kind of the claims", || {
        kinds.load().get(claims()).is_some()
    });
    send(&host, Command::OpenKind { kind: claims() });
    wait_until("the claims", || {
        host.kind_view().load().table.row_count() == 3
    });
    assert_eq!(asked(), 0, "nothing without a Prometheus picked");

    send(&host, show(None));
    let (state, _) = settled(&host);
    assert!(
        matches!(
            state,
            VolumesState::Read {
                none_measured: false,
                ..
            }
        ),
        "{state:?}"
    );
    let volumes = || -> Vec<(String, Option<VolumeUse>)> {
        let view = host.kind_view().load();
        let rows = view.table.rows.iter();
        rows.map(|row| (row.key.name.clone(), row.volume)).collect()
    };
    wait_until("the rows", || {
        volumes().iter().all(|(_, volume)| volume.is_some())
    });
    for (name, volume) in volumes() {
        match (name.as_str(), volume) {
            ("data-db-0", Some(VolumeUse::Measured(meter))) => {
                assert_eq!(meter.permille(), Some(900));
                assert!(meter.is_nearly_full() && !meter.shared_disk);
            }
            ("raw-db-0", Some(VolumeUse::Unmeasured { why })) => {
                assert_eq!(why, Unmeasured::Silent);
            }
            ("old", Some(VolumeUse::Unmeasured { why })) => {
                assert_eq!(why, Unmeasured::Unmounted);
            }
            other => panic!("{other:?}"),
        }
    }

    let key = ObjectKey::namespaced(Kind::Resource(claims()), "payments", "data-db-0");
    send(&host, show(Some(key)));
    let (_, volume) = settled(&host);
    assert!(matches!(volume, Some(VolumeUse::Measured(_))), "{volume:?}");
    send(&host, Command::HideVolumes);
    assert_eq!(asked(), 1);
    host.shutdown().expect("the host stops");
}

#[test]
fn a_refused_service_gives_the_command_to_check_the_permission() {
    let server = pods_cluster("jane", &[pod()]);
    server.always(
        RouteMatch::get(QUERY_RANGE),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    send(&host, show(None));
    let (state, _) = settled(&host);
    let VolumesState::Failed { code, params } = state else {
        panic!("a refusal: {state:?}");
    };
    assert_eq!(code, Code::UsageHistoryForbidden);
    let command = &params[param::COMMAND];
    assert!(
        command.contains("get services/prometheus-operated:9090 --subresource=proxy"),
        "{command}"
    );
    assert_eq!(params[param::USER], "jane");
    assert_eq!(server.requests_to(QUERY_RANGE).len(), 1);
}

#[test]
fn a_volume_nearly_full_is_an_issue_whatever_shows() {
    let server = pods_cluster("jane", &[pod()]);
    let minute = crate::clock::system_now() / 60_000 * 60;
    server.always(
        RouteMatch::get(QUERY_RANGE),
        FakeResponse::json(200, &numbers(minute).to_string()),
    );
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    send(&host, Command::SubscribeIssues);
    let issue_of = |open: bool| {
        let has = |list: &kd_api::issues::IssueList| {
            let mut found = list.open.iter();
            found
                .find(|issue| issue.reason == IssueReason::VolumeNearlyFull)
                .cloned()
        };
        let event = next_matching(
            &host,
            &mut Vec::new(),
            |event| matches!(event, Event::IssuesUpdated { issues } if has(issues).is_some() == open),
        );
        match event {
            Event::IssuesUpdated { issues } => has(&issues),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(issue_of(false), None);
    assert!(
        server.requests_to(QUERY_RANGE).is_empty(),
        "nothing without a Prometheus picked"
    );

    let prometheus = PrometheusTarget::parse("monitoring/prometheus-operated:9090");
    send(&host, Command::WatchVolumes { prometheus });
    let issue = issue_of(true).expect("the volume");
    assert_eq!(issue.cause.key.name, "data-db-0");
    assert_eq!(issue.severity, IssueSeverity::NeedsAttention);
    let fill = issue.facts.volume.expect("its numbers");
    assert_eq!(fill.filled.permille(), 900);
    assert_eq!(issue.affected.sample[0].name, "db-0");
    assert_eq!(server.requests_to(QUERY_RANGE).len(), 1);

    // No Prometheus any more: it goes, and nothing says it was resolved.
    send(&host, Command::WatchVolumes { prometheus: None });
    assert_eq!(issue_of(false), None);
    host.shutdown().expect("the host stops");
}
