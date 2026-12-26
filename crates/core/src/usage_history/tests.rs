//! The requests to a Prometheus and the search of its Service, on the fake API server. Every
//! test has a deadline: none waits for real time (`start_paused`).

use kd_api::Kind;
use kd_api::codes::param;
use kd_api::overview::OverviewRange;
use kd_api::resources::ResourceId;
use kd_api::usage_history::{HistoryPoint, PrometheusTarget, UsageHistory};
use kd_api::{Code, ObjectKey};
use serde_json::json;

use super::*;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

const NOW: UnixMillis = 1_794_681_061_234;
const PATH: &str =
    "/api/v1/namespaces/monitoring/services/prometheus-operated:9090/proxy/api/v1/query_range";

fn target(text: &str) -> PrometheusTarget {
    PrometheusTarget::parse(text).expect("a Service and its port")
}

fn prometheus() -> PrometheusTarget {
    target("monitoring/prometheus-operated:9090")
}

fn pod(name: &str) -> Subject {
    Subject::of(&ObjectKey::namespaced(Kind::Pod, "shop", name), "Pod").expect("a Pod")
}

fn node(name: &str) -> Subject {
    let key = ObjectKey {
        kind: Kind::Resource(ResourceId::of("", "nodes")),
        namespace: None,
        name: name.to_string(),
    };
    Subject::of(&key, "Node").expect("a Node")
}

/// A `query_range` answer with one series of `metric`.
fn curve(metric: serde_json::Value, values: &[(i64, &str)]) -> FakeResponse {
    let body = json!({"status": "success", "data": {"resultType": "matrix", "result": [
        {"metric": metric, "values": values},
    ]}});
    FakeResponse::json(200, &body.to_string())
}

/// Both queries of `subject` get `cpu` and `memory`.
fn answers(
    server: &FakeApiServer,
    subject: &Subject,
    range: OverviewRange,
    cpu: FakeResponse,
    memory: FakeResponse,
) {
    server.on(
        RouteMatch::get(PATH).query("query", &cpu_query(subject, range)),
        cpu,
    );
    server.on(
        RouteMatch::get(PATH).query("query", &memory_query(subject, range)),
        memory,
    );
}

async fn read(server: &FakeApiServer, subject: &Subject) -> Result<UsageHistory, Unreadable> {
    read_history(server, &prometheus(), subject, OverviewRange::Hour, NOW).await
}

/// Reads with the same `response` to both queries, which fails.
async fn refused(response: FakeResponse) -> Unreadable {
    let server = FakeApiServer::new();
    server.always(RouteMatch::get(PATH), response);
    let refused = read(&server, &pod("web-0"))
        .await
        .expect_err("no curve comes out of it");
    assert!(
        server.requests().len() <= 2,
        "a read is never tried again here"
    );
    refused
}

#[tokio::test(start_paused = true)]
async fn the_two_curves_of_a_pod_come_through_the_api_server() {
    let server = FakeApiServer::new();
    let subject = pod("web-0");
    let end = 1_794_681_060;
    answers(
        &server,
        &subject,
        OverviewRange::Hour,
        curve(json!({}), &[(end - 120, "0.25"), (end, "0.5")]),
        curve(json!({}), &[(end - 120, "104857600"), (end - 60, "NaN")]),
    );
    let history = read(&server, &subject).await.expect("two curves");
    assert_eq!(history.step, 60_000);
    assert!(!history.containers_only);
    assert_eq!(
        history.points,
        [
            HistoryPoint {
                at: (end - 120) * 1_000,
                cpu_milli: Some(250),
                memory_mib: Some(100),
            },
            HistoryPoint {
                at: end * 1_000,
                cpu_milli: Some(500),
                memory_mib: None,
            },
        ]
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert!(server.unmatched().is_empty());
    for request in requests {
        assert_eq!(request.method, http::Method::GET);
        assert_eq!(request.path, PATH);
        assert_eq!(request.accept(), Some("application/json"));
        assert_eq!(
            request.query_value("start"),
            Some((end - 3_600).to_string())
        );
        assert_eq!(request.query_value("end"), Some(end.to_string()));
        assert_eq!(request.query_value("step").as_deref(), Some("60"));
        assert_eq!(request.query_value("timeout").as_deref(), Some("15s"));
    }
}

#[tokio::test(start_paused = true)]
async fn an_object_the_prometheus_does_not_know_has_no_point() {
    let server = FakeApiServer::new();
    let nothing = json!({"status": "success", "data": {"resultType": "matrix", "result": []}});
    server.always(
        RouteMatch::get(PATH),
        FakeResponse::json(200, &nothing.to_string()),
    );
    for subject in [pod("web-0"), node("worker-1")] {
        let history = read(&server, &subject).await.expect("an empty answer");
        assert!(history.points.is_empty());
        assert!(!history.containers_only);
    }
}

#[tokio::test(start_paused = true)]
async fn a_node_says_when_only_its_containers_are_measured() {
    let end = 1_794_681_060;
    let subject = node("worker-1");
    for (metric, containers_only) in [(json!({"id": "/"}), false), (json!({}), true)] {
        let server = FakeApiServer::new();
        answers(
            &server,
            &subject,
            OverviewRange::Hour,
            curve(metric.clone(), &[(end, "2")]),
            curve(metric, &[(end, "1048576")]),
        );
        let history = read(&server, &subject).await.expect("two curves");
        assert_eq!(history.points.len(), 1);
        assert_eq!(history.containers_only, containers_only);
    }
}

#[tokio::test(start_paused = true)]
async fn a_refusal_says_who_refuses() {
    let server_says = |status, reason| FakeResponse::kube_status(status, reason, "no");
    let service_says = |status| FakeResponse::status(status).chunk("no");
    for (response, code) in [
        (server_says(403, "Forbidden"), Code::UsageHistoryForbidden),
        (service_says(403), Code::UsageHistoryRefused),
        (service_says(401), Code::UsageHistoryRefused),
        (server_says(404, "NotFound"), Code::UsageHistoryNotFound),
        (service_says(404), Code::UsageHistoryNotPrometheus),
        (
            server_says(503, "ServiceUnavailable"),
            Code::UsageHistoryUnreachable,
        ),
        (service_says(502), Code::UsageHistoryUnreachable),
        (
            FakeResponse::status(200).chunk("<html>Grafana</html>"),
            Code::UsageHistoryNotPrometheus,
        ),
    ] {
        let refused = refused(response).await;
        assert_eq!(refused.code, code);
        assert_eq!(
            refused.params.get(param::NAME).map(String::as_str),
            Some("monitoring/prometheus-operated:9090"),
            "{code}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn the_reason_of_the_prometheus_is_given() {
    let body = json!({"status": "error", "errorType": "timeout", "error": "query timed out"});
    let refused = refused(FakeResponse::json(503, &body.to_string())).await;
    assert_eq!(refused.code, Code::UsageHistoryQueryFailed);
    assert_eq!(
        refused.params.get(param::MESSAGE).map(String::as_str),
        Some("query timed out")
    );
}

#[tokio::test(start_paused = true)]
async fn an_answer_is_bounded_in_size_and_in_time() {
    let chunk = "x".repeat(512 * 1024);
    let large = FakeResponse::status(200)
        .chunk(chunk.clone())
        .chunk(chunk)
        .chunk("x")
        // What would come after is never waited for.
        .then_hang();
    assert_eq!(refused(large).await.code, Code::UsageHistoryTooLarge);

    let started = tokio::time::Instant::now();
    for silent in [
        FakeResponse::hang(),
        FakeResponse::status(200).chunk("{").then_hang(),
    ] {
        assert_eq!(refused(silent).await.code, Code::UsageHistoryTimeout);
    }
    assert_eq!(started.elapsed(), READ_DEADLINE * 2);
}

#[tokio::test(start_paused = true)]
async fn a_prometheus_of_several_clusters_is_refused() {
    let body = json!({"status": "success", "data": {"resultType": "matrix", "result": [
        {"metric": {"cluster": "a"}, "values": [[60, "1"]]},
        {"metric": {"cluster": "b"}, "values": [[60, "1"]]},
    ]}});
    assert_eq!(
        refused(FakeResponse::json(200, &body.to_string()))
            .await
            .code,
        Code::UsageHistorySeveralClusters
    );
}

#[tokio::test(start_paused = true)]
async fn odd_names_stay_in_the_query() {
    for name in [
        "web.v1",
        r#"x"} or up{y=""#,
        "a&end=0",
        "a#b?c=d%22",
        "café\n",
        "back\\slash",
    ] {
        let server = FakeApiServer::new();
        let subject = pod(name);
        let empty = || curve(json!({}), &[]);
        answers(&server, &subject, OverviewRange::Hour, empty(), empty());
        read(&server, &subject).await.expect("an answer");
        assert!(server.unmatched().is_empty(), "{name}");
        for request in server.requests() {
            assert_eq!(request.path, PATH, "{name}");
            let pairs = request.query_pairs();
            let names: Vec<&str> = pairs.iter().map(|(key, _)| key.as_str()).collect();
            assert_eq!(
                names,
                ["query", "start", "end", "step", "timeout"],
                "{name}"
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_prefix_goes_before_the_path_and_a_wrong_service_sends_nothing() {
    let server = FakeApiServer::new();
    let vm = target("vm/vmselect:8481/select/0/prometheus");
    let _ = read_history(&server, &vm, &pod("web-0"), OverviewRange::Day, NOW).await;
    assert!(server.requests().iter().all(|request| request.path
        == "/api/v1/namespaces/vm/services/vmselect:8481/proxy/select/0/prometheus/api/v1/query_range"));
    assert!(!server.requests().is_empty());

    let server = FakeApiServer::new();
    let mut climbing = prometheus();
    climbing.path = "../../../secrets".to_string();
    let refused = read_history(&server, &climbing, &pod("web-0"), OverviewRange::Day, NOW)
        .await
        .expect_err("not a path of the Service");
    assert_eq!(refused.code, Code::UsageHistoryNotFound);
    assert!(server.requests().is_empty());
}

// ------------------------------------------------------------------ the search

/// A page of Services: namespace, name, type, ports, labels.
type Service<'a> = (&'a str, &'a str, &'a str, &'a str, serde_json::Value);

fn services(rows: &[Service<'_>], next: Option<&str>) -> FakeResponse {
    let column = |name: &str| json!({"name": name, "type": "string", "format": "", "priority": 0});
    let rows: Vec<_> = rows
        .iter()
        .map(|(namespace, name, kind, ports, labels)| {
            json!({
                "cells": [name, kind, "10.0.0.1", "<none>", ports, "1d"],
                "object": {
                    "kind": "PartialObjectMetadata",
                    "apiVersion": "meta.k8s.io/v1",
                    "metadata": {"namespace": namespace, "name": name, "labels": labels},
                },
            })
        })
        .collect();
    let body = json!({
        "kind": "Table",
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {"resourceVersion": "1", "continue": next.unwrap_or_default()},
        "columnDefinitions": [
            column("Name"), column("Type"), column("Cluster-IP"), column("External-IP"),
            column("Port(s)"), column("Age"),
        ],
        "rows": rows,
    });
    FakeResponse::json(200, &body.to_string())
}

async fn found(rows: &[Service<'_>]) -> Vec<String> {
    let server = FakeApiServer::new();
    server.on(RouteMatch::get("/api/v1/services"), services(rows, None));
    find_prometheus(&server)
        .await
        .expect("the Services")
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[tokio::test(start_paused = true)]
async fn the_services_of_the_usual_stacks_are_found() {
    let ip = "ClusterIP";
    let name = "app.kubernetes.io/name";
    let component = "app.kubernetes.io/component";
    let found = found(&[
        ("default", "kubernetes", ip, "443/TCP", json!({})),
        // kube-prometheus-stack and what is around it.
        (
            "monitoring",
            "prometheus-operated",
            ip,
            "9090/TCP",
            json!({"operated-prometheus": "true"}),
        ),
        (
            "monitoring",
            "kps-kube-prometheus-stack-prometheus",
            ip,
            "9090/TCP,8080/TCP",
            json!({"app": "kube-prometheus-stack-prometheus"}),
        ),
        (
            "monitoring",
            "kps-kube-prometheus-stack-operator",
            ip,
            "443/TCP",
            json!({"app": "kube-prometheus-stack-operator"}),
        ),
        (
            "monitoring",
            "kps-kube-prometheus-stack-alertmanager",
            ip,
            "9093/TCP",
            json!({"app": "kube-prometheus-stack-alertmanager"}),
        ),
        (
            "monitoring",
            "kps-prometheus-node-exporter",
            ip,
            "9100/TCP",
            json!({name: "prometheus-node-exporter"}),
        ),
        (
            "monitoring",
            "kps-prometheus-thanos-discovery",
            ip,
            "10901/TCP,10902/TCP",
            json!({"app": "kube-prometheus-stack-thanos-discovery"}),
        ),
        // kube-prometheus.
        (
            "obs",
            "prometheus-k8s",
            ip,
            "9090/TCP,8080/TCP",
            json!({name: "prometheus", component: "prometheus"}),
        ),
        // The chart of Prometheus.
        (
            "prom",
            "prometheus-server",
            ip,
            "80:30080/TCP",
            json!({name: "prometheus", component: "server"}),
        ),
        (
            "prom",
            "prometheus-alertmanager",
            ip,
            "9093/TCP",
            json!({name: "alertmanager"}),
        ),
        (
            "prom",
            "prometheus-pushgateway",
            ip,
            "9091/TCP",
            json!({name: "prometheus-pushgateway"}),
        ),
        // VictoriaMetrics.
        (
            "vm",
            "vmsingle-main",
            ip,
            "8428/TCP",
            json!({name: "vmsingle"}),
        ),
        (
            "vm",
            "vmselect-main",
            ip,
            "8481/TCP",
            json!({name: "vmselect"}),
        ),
        // Thanos.
        (
            "thanos",
            "thanos-query",
            ip,
            "10901/TCP,9090/TCP",
            json!({name: "thanos", component: "query"}),
        ),
        (
            "thanos",
            "thanos-storegateway",
            ip,
            "9090/TCP",
            json!({name: "thanos", component: "storegateway"}),
        ),
        // A name for a host outside the cluster.
        ("shop", "prometheus", "ExternalName", "9090/TCP", json!({})),
    ])
    .await;
    assert_eq!(
        found,
        [
            "monitoring/kps-kube-prometheus-stack-prometheus:9090",
            "obs/prometheus-k8s:9090",
            "prom/prometheus-server:80",
            "monitoring/prometheus-operated:9090",
            "vm/vmsingle-main:8428",
            "vm/vmselect-main:8481/select/0/prometheus",
            "thanos/thanos-query:9090",
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_cluster_without_a_prometheus_gives_none() {
    assert!(
        found(&[("default", "kubernetes", "ClusterIP", "443/TCP", json!({}))])
            .await
            .is_empty()
    );
    assert!(found(&[]).await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_search_reads_every_page_as_a_table() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get("/api/v1/services").query("continue", "a+b="),
        services(
            &[("b", "prometheus", "ClusterIP", "9090/TCP", json!({}))],
            None,
        ),
    );
    server.on(
        RouteMatch::get("/api/v1/services"),
        services(
            &[("a", "web", "ClusterIP", "80/TCP", json!({}))],
            Some("a+b="),
        ),
    );
    let targets = find_prometheus(&server).await.expect("two pages");
    assert_eq!(targets, [target("b/prometheus:9090")]);
    server.assert_accept("/api/v1/services", crate::resources::TABLE_MEDIA_TYPE);
    assert_eq!(server.requests().len(), 2);
    assert!(
        server
            .requests()
            .iter()
            .all(|request| request.query_value("includeObject").as_deref() == Some("Metadata"))
    );
}

#[tokio::test(start_paused = true)]
async fn a_search_that_fails_says_why() {
    for (response, code) in [
        (
            FakeResponse::kube_status(403, "Forbidden", "no"),
            Code::UsageHistorySearchForbidden,
        ),
        (FakeResponse::status(500), Code::UsageHistorySearchFailed),
        (FakeResponse::hang(), Code::UsageHistorySearchFailed),
        (
            FakeResponse::status(200).chunk("no table"),
            Code::UsageHistorySearchFailed,
        ),
    ] {
        let server = FakeApiServer::new();
        server.on(RouteMatch::get("/api/v1/services"), response);
        let refused = find_prometheus(&server).await.expect_err("no list");
        assert_eq!(refused.code, code);
        assert!(refused.params.is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn the_curve_of_a_claim_is_one_request_for_the_bytes_used() {
    let key = ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("", "persistentvolumeclaims")),
        "shop",
        "data-db-0",
    );
    let subject = Subject::of(&key, "PersistentVolumeClaim").expect("a claim");
    let server = FakeApiServer::new();
    let end = 1_794_681_060;
    let bytes = 6 * 1024 * 1024 * 1024_u64;
    let answer = curve(json!({}), &[(end - 60, "1"), (end, &bytes.to_string())]);
    server.always(RouteMatch::get(PATH), answer);
    let history = read(&server, &subject).await.expect("a curve");
    assert!(history.points.is_empty() && !history.containers_only);
    let used: Vec<u64> = history.volume.iter().map(|point| point.used).collect();
    // More than 4 GiB: a number of bytes, not of MiB.
    assert_eq!(used, [1, bytes]);
    let [request] = server.requests().try_into().expect("one request");
    assert_eq!(
        request.query_value("query").as_deref(),
        Some(
            "max by (cluster) (kubelet_volume_stats_used_bytes{namespace=\"shop\", \
             persistentvolumeclaim=\"data-db-0\"})"
        )
    );
}
