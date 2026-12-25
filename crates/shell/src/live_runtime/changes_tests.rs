//! What changed, over the in-process fake cluster: an Application whose revision moves
//! between two readings is read once, and its sync is on the page with the time Argo CD
//! gives. An Application that does not move is never read.

use std::time::Duration;

use kd_api::changes::{ChangeQuery, ChangeWhat};
use kd_api::{Command, Event, Kind};
use kd_core::live::fake::{FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{CONTEXT, next_matching, send};
use super::tests::{Fixture, fake_server_with, serve, serve_events, start_live, wait_live};

const APPLICATIONS: &str = "/apis/argoproj.io/v1alpha1/applications";
const APPLICATION: &str = "/apis/argoproj.io/v1alpha1/namespaces/argocd/applications/shop";

/// The reading of the Applications: `shop` at `revision`, and one that never moves.
fn reading(revision: &str) -> FakeResponse {
    let row = |name: &str, revision: &str| {
        json!({"cells": [name, "Synced", "Healthy", revision],
            "object": {"kind": "PartialObjectMetadata", "apiVersion": "meta.k8s.io/v1",
                "metadata": {"name": name, "namespace": "argocd"}}})
    };
    let column = |name: &str| json!({"name": name, "type": "string", "format": "", "priority": 0});
    let columns: Vec<Value> = ["Name", "Sync Status", "Health Status", "Revision"]
        .into_iter()
        .map(column)
        .collect();
    let table = json!({"kind": "Table", "apiVersion": "meta.k8s.io/v1",
        "metadata": {"resourceVersion": "100"}, "columnDefinitions": columns,
        "rows": [row("shop", revision), row("still", "ccc")]});
    FakeResponse::json(200, &table.to_string())
}

#[test]
fn an_application_that_moved_is_read_once_and_its_sync_is_told() {
    let server = fake_server_with("jane", true, true);
    serve(&server, "/api/v1/pods", "PodList", "v1", &[]);
    serve_events(&server, &[]);
    server.on(RouteMatch::get(APPLICATIONS), reading("aaa"));
    server.always(RouteMatch::get(APPLICATIONS), reading("bbb"));
    let synced = crate::clock::system_now() + 2_000;
    let deployed_at = jiff::Timestamp::from_millisecond(synced)
        .expect("a time")
        .strftime("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    let application = json!({
        "apiVersion": "argoproj.io/v1alpha1", "kind": "Application",
        "metadata": {"name": "shop", "namespace": "argocd"},
        "spec": {"destination": {"namespace": "shop"}},
        "status": {"history": [{"id": 1, "deployedAt": deployed_at, "revision": "bbb",
            "initiatedBy": {"automated": true}}],
            "operationState": {"phase": "Succeeded", "message": "KDCANARY"}}});
    server.always(
        RouteMatch::get(APPLICATION),
        FakeResponse::json(200, &application.to_string()),
    );

    let fixture = Fixture::new();
    let mut config = fixture.config(Some(CONTEXT));
    config.tuning.overview_probe_every = Some(Duration::from_millis(20));
    let host = start_live(config, &server);
    wait_live(&host, |status| status.freshness(Kind::Pod, None).is_some());
    let query = ChangeQuery {
        namespaces: vec!["shop".to_string()],
        ..ChangeQuery::default()
    };
    send(&host, Command::SubscribeChanges { query });
    let mut seen = Vec::new();
    let Event::ChangesUpdated { changes } = next_matching(
        &host,
        &mut seen,
        |event| matches!(event, Event::ChangesUpdated { changes } if changes.changes().next().is_some()),
    ) else {
        panic!("a page of changes");
    };
    let told: Vec<_> = changes.changes().collect();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].object.name, "shop");
    assert_eq!(
        told[0].what,
        ChangeWhat::Synced {
            revision: Some("bbb".to_string()),
            automated: Some(true),
        }
    );
    // Further readings say the same: nothing more is read.
    std::thread::sleep(Duration::from_millis(100));
    drop(host);
    let reads: Vec<String> = server
        .requests()
        .iter()
        .map(|request| request.path.clone())
        .filter(|path| path.contains("/namespaces/argocd/applications/"))
        .collect();
    assert_eq!(reads, [APPLICATION]);
}
