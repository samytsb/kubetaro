//! The page of the upgrade over the in-process fake cluster: nothing before it opens, one
//! read of each list, the metrics beside them, and a refusal with its command.

use kd_api::upgrade::{GapWhy, Minor, UpgradeRead, UpgradeReport};
use kd_api::{Command, Event};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::json;

use super::protected_tests::{CONTEXT, next_matching, send};
use super::tests::{Fixture, dataset_pods, pods_cluster, serve, start_live, wait_live};
use crate::live::LiveHost;

/// A cluster in 1.31 with one Node, whose metrics are refused.
fn cluster() -> FakeApiServer {
    let server = pods_cluster("jane", &dataset_pods(1));
    server.always(
        RouteMatch::get("/version"),
        FakeResponse::json(200, r#"{"major":"1","minor":"31","gitVersion":"v1.31.4"}"#),
    );
    let node = json!({"metadata": {"name": "n1", "uid": "n1", "resourceVersion": "1"},
                      "status": {"nodeInfo": {"kubeletVersion": "v1.28.3"}}});
    serve(&server, "/api/v1/nodes", "NodeList", "v1", &[node]);
    server.always(
        RouteMatch::get("/metrics"),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    server
}

/// The next report that waits for nothing.
fn read(host: &LiveHost) -> UpgradeReport {
    let done = |report: &UpgradeReport| {
        let answer = report.answer.as_ref();
        !report.reading && answer.is_some_and(|answer| !answer.apis.reading_calls)
    };
    let event = next_matching(
        host,
        &mut Vec::new(),
        |event| matches!(event, Event::UpgradeUpdated { report } if done(report)),
    );
    match event {
        Event::UpgradeUpdated { report } => *report,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_page_reads_the_cluster_when_it_opens_and_when_asked() {
    let server = cluster();
    let fixture = Fixture::new();
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    wait_live(&host, |status| status.connection.identity.is_confirmed());
    let asked = |path: &str| server.requests_to(path).len();
    assert_eq!(asked("/metrics"), 0, "nothing before the page opens");

    send(&host, Command::AskUpgrade { target: None });
    let report = read(&host);
    let answer = report.answer.expect("the version is known");
    assert_eq!((answer.current, answer.target), (Minor(31), Minor(32)));
    assert_eq!(answer.versions.findings.sure, 1);
    let metrics = report
        .gaps
        .iter()
        .find(|gap| gap.read == UpgradeRead::Calls)
        .expect("the metrics are refused");
    assert_eq!(metrics.why, GapWhy::Forbidden);
    assert_eq!(metrics.user.as_deref(), Some("jane"));
    assert_eq!(
        metrics.command,
        Some(format!(
            "kubectl auth can-i get /metrics --context={CONTEXT}"
        )),
    );
    assert_eq!(asked("/metrics"), 1);

    let target = Some(Minor(33));
    send(&host, Command::AskUpgrade { target });
    assert_eq!(read(&host).answer.map(|answer| answer.target), target);
    assert_eq!(asked("/metrics"), 1, "another target asks nothing");

    send(&host, Command::RefreshUpgrade);
    read(&host);
    assert_eq!(asked("/metrics"), 2);
    for request in server.requests() {
        if request.path.contains("/secrets") {
            // The labels of the Secrets of Helm: never the content of one.
            let accept = request.accept().unwrap_or_default();
            assert!(accept.contains("PartialObjectMetadata"), "{accept}");
        }
    }
    send(&host, Command::LeaveUpgrade);
}
