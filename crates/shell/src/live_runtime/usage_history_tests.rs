//! The CPU and memory of the past over the in-process fake cluster: the charts of a Pod ask
//! the Prometheus the user picked, through the API server, and nothing else does. A 403
//! gives the `kubectl auth can-i` command of the request refused.

use kd_api::codes::param;
use kd_api::usage_history::{HistoryState, PrometheusSearch, PrometheusTarget};
use kd_api::{Code, Command, Event, Kind, ObjectKey, OverviewRange, Params};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::json;

use super::protected_tests::{CONTEXT, next_matching, send};
use super::tests::{Fixture, dataset_pods, pods_cluster, start_live, wait_live};
use crate::live::LiveHost;

const QUERY_RANGE: &str =
    "/api/v1/namespaces/monitoring/services/prometheus-operated:9090/proxy/api/v1/query_range";

fn connected(fixture: &Fixture, server: &FakeApiServer) -> LiveHost {
    let host = start_live(fixture.config(Some(CONTEXT)), server);
    wait_live(&host, |status| status.connection.identity.is_confirmed());
    host
}

fn show(name: &str, range: OverviewRange) -> Command {
    Command::ShowUsageHistory {
        key: ObjectKey::namespaced(Kind::Pod, "payments", name),
        range,
        prometheus: PrometheusTarget::parse("monitoring/prometheus-operated:9090")
            .expect("a Service"),
    }
}

/// The next state of the charts that is not a wait.
fn settled(host: &LiveHost) -> HistoryState {
    let event = next_matching(host, &mut Vec::new(), |event| {
        matches!(event, Event::UsageHistoryUpdated { history, .. }
            if *history != HistoryState::Reading)
    });
    match event {
        Event::UsageHistoryUpdated { history, .. } => history,
        other => panic!("{other:?}"),
    }
}

fn searched(host: &LiveHost) -> PrometheusSearch {
    let event = next_matching(host, &mut Vec::new(), |event| {
        matches!(event, Event::PrometheusFound { search }
            if *search != PrometheusSearch::Searching)
    });
    match event {
        Event::PrometheusFound { search } => search,
        other => panic!("{other:?}"),
    }
}

fn command_of(params: &Params) -> Option<&str> {
    params.get(param::COMMAND).map(String::as_str)
}

#[test]
fn the_charts_ask_the_prometheus_through_the_api_server() {
    let server = pods_cluster("jane", &dataset_pods(1));
    let now = crate::clock::system_now() / 60_000 * 60;
    let answer = json!({"status": "success", "data": {"resultType": "matrix", "result": [
        {"metric": {}, "values": [[now - 60, "0.5"], [now, "1"]]},
    ]}});
    server.always(
        RouteMatch::get(QUERY_RANGE),
        FakeResponse::json(200, &answer.to_string()),
    );
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let asked = || server.requests_to(QUERY_RANGE).len();
    assert_eq!(asked(), 0, "nothing before a chart shows");

    send(&host, show("api-0", OverviewRange::Hour));
    let HistoryState::Read { history } = settled(&host) else {
        panic!("the curves");
    };
    assert_eq!(history.points.len(), 2);
    assert_eq!(history.points[1].cpu_milli, Some(1_000));
    assert_eq!(asked(), 2, "one request for the CPU, one for the memory");
    for request in server.requests_to(QUERY_RANGE) {
        let query = request.query_value("query").expect("a query");
        assert!(
            query.contains(r#"namespace="payments", pod="api-0""#),
            "{query}"
        );
    }

    send(&host, show("api-0", OverviewRange::Day));
    assert!(matches!(settled(&host), HistoryState::Read { .. }));
    assert_eq!(asked(), 4);
    // Back to the first period: what was read shows again.
    send(&host, show("api-0", OverviewRange::Hour));
    assert!(matches!(settled(&host), HistoryState::Read { .. }));
    send(&host, Command::HideUsageHistory);
    assert_eq!(asked(), 4);
}

#[test]
fn a_refused_service_gives_the_command_to_check_the_permission() {
    let server = pods_cluster("jane", &dataset_pods(1));
    server.always(
        RouteMatch::get(QUERY_RANGE),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    // The route the readings of the Overview use too.
    server.always(
        RouteMatch::get("/api/v1/services").query("limit", "500"),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);

    send(&host, show("api-0", OverviewRange::Hour));
    let HistoryState::Failed { code, params } = settled(&host) else {
        panic!("a refusal");
    };
    assert_eq!(code, Code::UsageHistoryForbidden);
    assert_eq!(
        command_of(&params),
        Some(
            format!(
                "kubectl auth can-i get services/prometheus-operated:9090 --subresource=proxy \
                 --namespace=monitoring --context={CONTEXT}"
            )
            .as_str()
        )
    );
    assert_eq!(params.get(param::USER).map(String::as_str), Some("jane"));

    send(&host, Command::FindPrometheus);
    let PrometheusSearch::Failed { code, params } = searched(&host) else {
        panic!("a refusal");
    };
    assert_eq!(code, Code::UsageHistorySearchForbidden);
    assert_eq!(
        command_of(&params),
        Some(
            format!("kubectl auth can-i list services --all-namespaces --context={CONTEXT}")
                .as_str()
        )
    );
}
