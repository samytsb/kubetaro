//! The open detail of an object of the generic browser follows its object, over the
//! in-process fake cluster: it is read again when its row changes in the watch of its
//! table, and it says so when the object is gone.

use kd_api::detail::{DetailPresence, DetailView};
use kd_api::{Command, Event, EventMessage, Kind, ObjectKey, ResourceId};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{CONTEXT, capture_turn, next_matching, send};
use super::tests::{Fixture, fake_server_with, serve, serve_events, start_live, wait_live};
use crate::live::LiveHost;

const LIST: &str = "/apis/argoproj.io/v1alpha1/applications";
const ONE: &str = "/apis/argoproj.io/v1alpha1/namespaces/argocd/applications/shop";

fn metadata(version: u32) -> Value {
    json!({"name": "shop", "namespace": "argocd",
        "uid": "0b7c1d4e-0000-4000-8000-0000000000a1",
        "resourceVersion": version.to_string(), "creationTimestamp": "2026-12-01T08:00:00Z"})
}

/// The Application at a version of the cluster, once it deployed `deployed` times.
fn application(version: u32, deployed: usize) -> FakeResponse {
    let source = json!({"repoURL": "https://git.example.com/shop.git", "path": "deploy"});
    let history: Vec<Value> = (1..=deployed)
        .map(|id| {
            json!({"id": id, "revision": format!("commit-{id}"),
                "deployedAt": "2026-12-20T10:00:00Z", "source": source.clone()})
        })
        .collect();
    let object = json!({"apiVersion": "argoproj.io/v1alpha1", "kind": "Application",
        "metadata": metadata(version), "spec": {"source": source},
        "status": {"sync": {"status": "Synced"}, "history": history}});
    FakeResponse::json(200, &object.to_string())
}

/// Its row in the table of the Applications.
fn table(version: u32) -> String {
    json!({"kind": "Table", "apiVersion": "meta.k8s.io/v1",
        "metadata": {"resourceVersion": version.to_string()},
        "columnDefinitions": [
            {"name": "Name", "type": "string", "format": "name", "priority": 0},
            {"name": "Sync Status", "type": "string", "format": "", "priority": 0}],
        "rows": [{"cells": ["shop", "Synced"],
            "object": {"kind": "PartialObjectMetadata", "apiVersion": "meta.k8s.io/v1",
                "metadata": metadata(version)}}]})
    .to_string()
}

/// The host of `server`, connected, once it knows the kind of the Applications.
fn connected(fixture: &Fixture, server: &FakeApiServer) -> LiveHost {
    serve(server, "/api/v1/pods", "PodList", "v1", &[]);
    serve_events(server, &[]);
    let host = start_live(fixture.config(Some(CONTEXT)), server);
    let kinds = host.kinds();
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && kinds.load().get(kind()).is_some()
    });
    host
}

fn kind() -> ResourceId {
    ResourceId::of("argoproj.io", "applications")
}

/// The next detail of the Application that is `wanted`.
fn shown(
    host: &LiveHost,
    seen: &mut Vec<EventMessage>,
    wanted: impl Fn(&DetailView) -> bool,
) -> Box<DetailView> {
    let event = next_matching(
        host,
        seen,
        |event| matches!(event, Event::DetailUpdated { detail } if wanted(detail)),
    );
    let Event::DetailUpdated { detail } = event else {
        unreachable!("matched above");
    };
    detail
}

/// How many times the Application was deployed, as its detail says.
fn deployed(detail: &DetailView) -> usize {
    match &detail.summary {
        kd_api::detail::DetailSummary::Resource(summary) => summary
            .application
            .as_ref()
            .map_or(0, |application| application.versions.len()),
        _ => 0,
    }
}

#[test]
fn an_open_detail_follows_its_object_until_it_is_gone() {
    let _turn = capture_turn();
    let server = fake_server_with("jane", true, true);
    // Read three times: when it opens, when its row changes, when its row goes.
    server.on(RouteMatch::get(ONE), application(31, 1));
    server.on(RouteMatch::get(ONE), application(32, 2));
    server.always(
        RouteMatch::get(ONE),
        FakeResponse::kube_status(404, "NotFound", "applications \"shop\" not found"),
    );
    // Registered first: a watch is a GET of the list too.
    let changes = FakeResponse::watch()
        .event("MODIFIED", &table(32))
        .event_after(std::time::Duration::from_secs(4), "DELETED", &table(33))
        .then_hang();
    server.on(RouteMatch::get(LIST).query("watch", "true"), changes);
    server.always(RouteMatch::get(LIST), FakeResponse::json(200, &table(31)));

    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let mut seen = Vec::new();
    let key = ObjectKey::namespaced(Kind::Resource(kind()), "argocd", "shop");
    // Its detail first, then its table: every change comes after the first read.
    send(&host, Command::OpenDetail { key });
    shown(&host, &mut seen, |detail| deployed(detail) == 1);
    send(&host, Command::OpenKind { kind: kind() });
    shown(&host, &mut seen, |detail| deployed(detail) == 2);
    assert_eq!(server.requests_to(ONE).len(), 2, "one read for one change");
    let gone = shown(&host, &mut seen, |detail| {
        detail.presence != DetailPresence::Present
    });
    assert!(matches!(gone.presence, DetailPresence::Deleted { .. }));
    assert_eq!(deployed(&gone), 2, "what was read stays");
    host.shutdown().expect("host stops");
}
