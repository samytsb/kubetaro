//! The page "Right-sizing" over the in-process fake cluster: nothing before it opens, then the
//! autoscalers and three queries through the API server, one GET for the unfolded row, and a
//! refusal with its command.

use kd_api::codes::param;
use kd_api::sizing::{SizingReport, SizingVerdict};
use kd_api::usage_history::PrometheusTarget;
use kd_api::{Code, Command, Event};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{CONTEXT, next_matching, send};
use super::tests::{Fixture, pods_cluster, start_live, wait_live};
use crate::live::LiveHost;

const QUERY: &str =
    "/api/v1/namespaces/monitoring/services/prometheus-operated:9090/proxy/api/v1/query";
const HORIZONTAL: &str = "/apis/autoscaling/v2/horizontalpodautoscalers";
const WORKLOAD: &str = "/apis/apps/v1/namespaces/payments/deployments/api";

fn connected(fixture: &Fixture, server: &FakeApiServer) -> LiveHost {
    let host = start_live(fixture.config(Some(CONTEXT)), server);
    wait_live(&host, |status| status.connection.identity.is_confirmed());
    host
}

fn api_pod() -> Value {
    json!({
        "metadata": {
            "namespace": "payments", "name": "api-7d9f8b6c5d-x2x4z", "resourceVersion": "1",
            "uid": "7b3c1f0e-5a7d-4c1e-9d55-0a4f6b1c2d3e",
            "creationTimestamp": "2026-11-01T00:00:00Z",
            "labels": {"pod-template-hash": "7d9f8b6c5d"},
            "ownerReferences": [{"kind": "ReplicaSet", "name": "api-7d9f8b6c5d",
                "uid": "7b3c1f0e-5a7d-4c1e-9d55-0a4f6b1c2d3f", "controller": true}],
        },
        "spec": {"containers": [{"name": "app", "resources": {
            "requests": {"cpu": "2", "memory": "4Gi"},
        }}]},
        "status": {"phase": "Running"},
    })
}

fn ask() -> Command {
    Command::AskSizing {
        prometheus: PrometheusTarget::parse("monitoring/prometheus-operated:9090")
            .expect("a Service"),
        namespaces: Vec::new(),
    }
}

/// The next report for which `settled`.
fn report(host: &LiveHost, settled: impl Fn(&SizingReport) -> bool) -> SizingReport {
    let event = next_matching(
        host,
        &mut Vec::new(),
        |event| matches!(event, Event::SizingUpdated { report } if settled(report)),
    );
    match event {
        Event::SizingUpdated { report } => *report,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_page_reads_a_week_through_the_api_server_and_one_workload() {
    let server = pods_cluster("jane", &[api_pod()]);
    // The same answer to the three queries: 120 bytes, hours and cores.
    let answer = json!({"status": "success", "data": {"resultType": "vector", "result": [
        {"metric": {"namespace": "payments", "owner": "r/api", "container": "app"},
         "value": [1, "150"]},
    ]}});
    server.always(
        RouteMatch::get(QUERY),
        FakeResponse::json(200, &answer.to_string()),
    );
    server.always(
        RouteMatch::get(HORIZONTAL),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    let workload = json!({"metadata": {"name": "api"}, "spec": {"template": {"spec": {
        "containers": [{"name": "app", "resources": {"requests": {"cpu": "2", "memory": "4Gi"}}}],
    }}}});
    server.always(
        RouteMatch::get(WORKLOAD),
        FakeResponse::json(200, &workload.to_string()),
    );
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let sent = || [QUERY, HORIZONTAL, WORKLOAD].map(|path| server.requests_to(path).len());
    assert_eq!(sent(), [0, 0, 0], "nothing before the page opens");

    send(&host, ask());
    let page = report(&host, |report| report.reading.is_none());
    assert_eq!(sent(), [3, 1, 0]);
    let [api] = page.workloads.as_slice() else {
        panic!("one Deployment: {page:?}");
    };
    // 150 cores for 2, and 1 MiB for 4 GiB.
    assert_eq!(api.verdict, SizingVerdict::Raise);
    assert_eq!(api.cpu.used, Some(150_000));
    assert_eq!(api.memory.new_request, Some(32));
    assert_eq!(page.failed, None);
    let [gap] = page.gaps.as_slice() else {
        panic!("one list is refused: {:?}", page.gaps);
    };
    assert_eq!(gap.code, Code::AccessForbidden);
    assert_eq!(
        gap.params[param::COMMAND],
        format!(
            "kubectl auth can-i list horizontalpodautoscalers.autoscaling --all-namespaces --context={CONTEXT}"
        )
    );
    assert_eq!(gap.params[param::USER], "jane");

    let key = Some(api.key.clone());
    send(&host, Command::UnfoldSizing { key });
    let page = report(&host, |report| {
        report.open.as_ref().is_some_and(|open| !open.reading)
    });
    let open = page.open.expect("the unfolded row");
    let text: Vec<&str> = open.yaml.iter().map(|line| line.text.trim()).collect();
    assert_eq!(
        text,
        [
            "containers:",
            "- name: app",
            "resources:",
            "requests:",
            "cpu: \"150\"",
            "memory: 32Mi",
        ]
    );
    assert_eq!(sent(), [3, 1, 1]);
}

#[test]
fn a_refusal_has_the_command_of_the_request_and_nothing_is_sent_again() {
    let server = pods_cluster("jane", &[api_pod()]);
    server.always(
        RouteMatch::get(QUERY),
        FakeResponse::kube_status(403, "Forbidden", "services is forbidden"),
    );
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    send(&host, ask());
    let page = report(&host, |report| report.reading.is_none());
    let failed = page.failed.expect("a refusal");
    assert_eq!(failed.code, Code::UsageHistoryForbidden);
    let command = &failed.params[param::COMMAND];
    assert!(
        command.contains("get services/prometheus-operated:9090 --subresource=proxy"),
        "{command}"
    );
    assert!(page.workloads.is_empty());
    assert_eq!(page.unread.len(), 1);
    assert_eq!(server.requests_to(QUERY).len(), 1);
    send(&host, Command::ReadMoreSizing);
    report(&host, |report| report.reading.is_none());
    assert_eq!(server.requests_to(QUERY).len(), 2);
}
