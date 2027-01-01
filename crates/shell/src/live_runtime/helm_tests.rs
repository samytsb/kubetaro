//! The releases of Helm of the live host over an in-process fake cluster
//! (`FakeApiServer`, the real auth layer, the real I/O thread): the list and the history
//! ask for metadata only; one full GET per content asked for, never before; a change of
//! the release and leaving it hide the content; an account that cannot list the Secrets
//! of every namespace sees those of the namespaces followed; nothing can write to a
//! release; no value in the `Debug` or the JSON of an event, a log line or the store.
//! Every release is invented.

use std::sync::atomic::Ordering;
use std::time::Duration;

use kd_api::codes::param;
use kd_api::detail::DetailSummary;
use kd_api::helm::{release_key, releases};
use kd_api::protected::ProtectedAction;
use kd_api::resources::{CellValue, KindMode, KindStatus};
use kd_api::secret_values::HideReason;
use kd_api::{Code, Command, Event, EventMessage, Kind, ObjectKey, TableId};
use kd_core::decode_meta::METADATA_MEDIA_TYPE;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{
    CAPTURING, CONTEXT, base64, capture_turn, captured_logs, next_matching, send,
};
use super::tests::{Fixture, dataset_pods, pods_cluster, serve, start_live, wait_live};
use crate::live::LiveHost;

/// Values of the release: shown in `ReleaseShown`, nowhere else.
const SET: &str = "kd-witness-helm-set";
const DEFAULT: &str = "kd-witness-helm-default";
const NOTE: &str = "kd-witness-helm-note";
/// In the manifest and the templates: never shown at all.
const MANIFEST: &str = "kd-witness-helm-manifest";

/// The metadata of the Secret of one revision of `web`.
fn revision(namespace: &str, number: u32, status: &str) -> Value {
    json!({
        "kind": "PartialObjectMetadata",
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {
            "name": format!("sh.helm.release.v1.web.v{number}"),
            "namespace": namespace,
            "uid": format!("uid-{namespace}-{number}"),
            "resourceVersion": number.to_string(),
            "creationTimestamp": "2026-03-01T10:00:00Z",
            "labels": {"owner": "helm", "name": "web", "status": status,
                "version": number.to_string()},
        },
    })
}

fn metadata_list(items: &[Value]) -> FakeResponse {
    let body = json!({
        "kind": "PartialObjectMetadataList",
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {"resourceVersion": "100"},
        "items": items,
    });
    FakeResponse::json(200, &body.to_string()).content_type(METADATA_MEDIA_TYPE)
}

/// The full Secret of revision 2 of `web`: a release that is not compressed, as Helm
/// also reads it.
fn full_secret(namespace: &str) -> String {
    let release = json!({
        "name": "web",
        "version": 2,
        "info": {"notes": NOTE, "description": "Upgrade complete"},
        "chart": {
            "metadata": {"name": "web-chart", "version": "1.4.2"},
            "values": {"token": DEFAULT},
            "templates": [{"name": "t", "data": base64(MANIFEST.as_bytes())}],
        },
        "config": {"password": SET},
        "manifest": format!(
            "---\napiVersion: v1\nkind: Secret\nmetadata:\n  name: web\nstringData:\n  \
             password: {MANIFEST}\n"
        ),
    });
    let packed = base64(release.to_string().as_bytes());
    json!({
        "kind": "Secret",
        "apiVersion": "v1",
        "metadata": {"name": "sh.helm.release.v1.web.v2", "namespace": namespace,
            "resourceVersion": "2"},
        "type": "helm.sh/release.v1",
        "data": {"release": base64(packed.as_bytes())},
    })
    .to_string()
}

fn is_answer(event: &Event) -> bool {
    matches!(
        event,
        Event::ReleaseShown { .. } | Event::ReleaseFailed { .. } | Event::ReleaseHidden { .. }
    )
}

/// The history of the last detail of `key` sent on `host`.
fn history(host: &LiveHost, seen: &mut Vec<EventMessage>, key: &ObjectKey) -> Vec<u32> {
    let is_read = |event: &Event| match event {
        Event::DetailUpdated { detail } if &detail.key == key => match &detail.summary {
            DetailSummary::Resource(summary) => summary.release.is_some(),
            _ => false,
        },
        _ => false,
    };
    let Event::DetailUpdated { detail } = next_matching(host, seen, is_read) else {
        panic!("a detail");
    };
    let DetailSummary::Resource(summary) = detail.summary else {
        panic!("a summary");
    };
    summary
        .release
        .expect("a history")
        .history
        .iter()
        .map(|revision| revision.revision)
        .collect()
}

/// The releases of the table: the namespace, the status and the revision of each.
fn rows(host: &LiveHost) -> Vec<(String, String, i64)> {
    let view = host.kind_view().load();
    if view.kind != Some(releases()) {
        return Vec::new();
    }
    view.table
        .window(0, view.table.row_count())
        .map(|row| match (&row.cells[1], &row.cells[2]) {
            (CellValue::Text(status), CellValue::Integer(revision)) => (
                row.key.namespace.clone().unwrap_or_default(),
                status.clone(),
                *revision,
            ),
            cells => panic!("the cells of a release: {cells:?}"),
        })
        .collect()
}

fn wait_rows(host: &LiveHost, expected: &[(&str, &str, i64)]) {
    let expected: Vec<(String, String, i64)> = expected
        .iter()
        .map(|(namespace, status, revision)| (namespace.to_string(), status.to_string(), *revision))
        .collect();
    assert!(
        host.wait_for(Duration::from_secs(10), |_| rows(host) == expected),
        "{:?}",
        rows(host)
    );
}

/// Every request on a Secret that is not a list or a watch.
fn content_reads(server: &FakeApiServer) -> usize {
    server
        .requests()
        .iter()
        .filter(|request| request.path.contains("/secrets/"))
        .count()
}

#[test]
fn a_release_is_read_from_labels_until_its_content_is_asked_for() {
    let _turn = capture_turn();
    let logs = captured_logs();
    CAPTURING.store(true, Ordering::SeqCst);
    let fixture = Fixture::new();
    let pods = dataset_pods(1);
    let server = pods_cluster("jane", &pods);
    let every = "/api/v1/secrets";
    let one = "/api/v1/namespaces/shop/secrets";
    let content = "/api/v1/namespaces/shop/secrets/sh.helm.release.v1.web.v2";
    let first = [
        revision("shop", 1, "superseded"),
        revision("shop", 2, "deployed"),
    ];
    let second = [
        revision("shop", 1, "superseded"),
        revision("shop", 2, "superseded"),
        revision("shop", 3, "failed"),
    ];
    server.always(
        RouteMatch::get(every).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    // Listed again after an upgrade.
    server.on(RouteMatch::get(every), metadata_list(&first));
    server.always(RouteMatch::get(every), metadata_list(&second));
    server.on(RouteMatch::get(one), metadata_list(&first));
    server.always(RouteMatch::get(one), metadata_list(&second));
    server.always(
        RouteMatch::get(content).accept("application/json"),
        // Slow enough for a second click while it is read.
        FakeResponse::json(200, &full_secret("shop")).delay(Duration::from_millis(300)),
    );

    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == pods.len() && status.connection.identity.is_confirmed()
    });
    let mut seen: Vec<EventMessage> = Vec::new();
    let web = release_key("shop", "web");
    let read = |revision: u32| Command::ReadRelease {
        release: web.clone(),
        revision,
    };

    // 1. The list, then the detail: labels only.
    send(&host, Command::OpenKind { kind: releases() });
    wait_rows(&host, &[("shop", "deployed", 2)]);
    // Not the open detail: refused.
    send(&host, read(2));
    let refused = next_matching(&host, &mut seen, is_answer);
    assert!(
        matches!(
            &refused,
            Event::ReleaseFailed {
                code: Code::ProtectedInvalidTarget,
                ..
            }
        ),
        "{refused:?}"
    );
    send(&host, Command::OpenDetail { key: web.clone() });
    assert_eq!(history(&host, &mut seen, &web), [2, 1]);
    // A revision its history does not hold: refused too.
    send(&host, read(9));
    let refused = next_matching(&host, &mut seen, is_answer);
    assert!(
        matches!(&refused, Event::ReleaseFailed { revision: 9, .. }),
        "{refused:?}"
    );
    // Its YAML, which no tab shows, would hold the same labels.
    send(&host, Command::RequestYaml { key: web.clone() });
    let yaml = next_matching(&host, &mut seen, |event| {
        matches!(event, Event::YamlReady { .. } | Event::YamlFailed { .. })
    });
    assert!(
        matches!(&yaml, Event::YamlReady { text, .. } if text.as_str().contains("name: web")),
        "{yaml:?}"
    );
    assert_eq!(content_reads(&server), 0, "nothing read before the click");
    for request in server.requests() {
        if request.path.ends_with("/secrets") {
            assert!(
                request
                    .accept()
                    .is_some_and(|accept| accept.contains("as=PartialObjectMetadata")),
                "{:?}",
                request.accept()
            );
        }
        assert!(!request.path.contains("helm.sh"), "{}", request.path);
    }

    // 2. The content: one GET for two clicks.
    send(&host, read(2));
    send(&host, read(2));
    let shown = next_matching(&host, &mut seen, is_answer);
    let Event::ReleaseShown {
        release,
        revision: 2,
        content: shown,
    } = &shown
    else {
        panic!("{shown:?}");
    };
    assert_eq!(release, &web);
    let text = |value: &Option<kd_api::RevealedValue>| {
        value.as_ref().expect("a text").expose().to_string()
    };
    assert_eq!(text(&shown.user_values), format!("password: {SET}\n"));
    assert_eq!(
        text(&shown.all_values),
        format!("password: {SET}\ntoken: {DEFAULT}\n")
    );
    assert_eq!(text(&shown.notes), NOTE);
    assert_eq!(shown.objects.len(), 1);
    assert_eq!(
        server.requests_to(content).len(),
        1,
        "one GET for two clicks"
    );

    // 3. An upgrade: the content goes, the history is read again.
    send(&host, Command::Refresh);
    let hidden = next_matching(&host, &mut seen, is_answer);
    assert!(
        matches!(
            &hidden,
            Event::ReleaseHidden {
                reason: HideReason::Changed,
                ..
            }
        ),
        "{hidden:?}"
    );
    wait_rows(&host, &[("shop", "failed", 3)]);
    assert_eq!(history(&host, &mut seen, &web), [3, 2, 1]);

    // 4. Closing the detail while shown.
    send(&host, read(2));
    let shown = next_matching(&host, &mut seen, is_answer);
    assert!(matches!(shown, Event::ReleaseShown { .. }), "{shown:?}");
    send(&host, Command::CloseDetail);
    let closed = next_matching(&host, &mut seen, is_answer);
    assert!(
        matches!(
            &closed,
            Event::ReleaseHidden {
                reason: HideReason::Navigation,
                ..
            }
        ),
        "{closed:?}"
    );

    // 5. A release has no uid: a delete is refused, nothing is sent.
    send(
        &host,
        Command::RequestProtectedAction {
            action: ProtectedAction::Delete {
                object: web.clone(),
            },
        },
    );
    let refused = next_matching(&host, &mut seen, |event| {
        matches!(
            event,
            Event::ActionUnavailable { .. } | Event::ConfirmationRequired { .. }
        )
    });
    assert!(
        matches!(&refused, Event::ActionUnavailable { .. }),
        "{refused:?}"
    );
    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);
    assert_eq!(content_reads(&server), 2, "one GET per content asked for");
    assert!(
        server.requests().iter().all(|request| {
            request.method == http::Method::GET || request.path.contains("selfsubject")
        }),
        "a write was sent"
    );

    // 6. No value anywhere but in the event that shows it.
    let mut texts = Vec::new();
    for message in &seen {
        texts.push(format!("{message:?}"));
        texts.push(serde_json::to_string(message).unwrap_or_default());
    }
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged = String::from_utf8_lossy(&logged);
    assert!(
        logged.contains("helm release read"),
        "the capture does not work"
    );
    let stored = fixture.stored_bytes();
    let stored = String::from_utf8_lossy(&stored);
    for value in [SET, DEFAULT, NOTE, MANIFEST] {
        for witness in [value.to_string(), base64(value.as_bytes())] {
            for text in &texts {
                assert!(!text.contains(&witness), "{witness} in an event: {text}");
            }
            assert!(!logged.contains(&witness), "{witness} in the logs");
            assert!(!stored.contains(&witness), "{witness} in the store");
        }
    }
}

/// An account that may not list the Secrets of every namespace: the releases of the
/// namespaces whose Secrets the app follows show, and the table says it is limited. The
/// refused read of a content names the Secret, and gives the command that checks the right.
#[test]
fn a_limited_account_sees_the_releases_of_the_namespaces_followed() {
    let fixture = Fixture::new();
    let pods = dataset_pods(1);
    let namespace = pods[0]["metadata"]["namespace"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let pod = ObjectKey::namespaced(
        Kind::Pod,
        &namespace,
        pods[0]["metadata"]["name"].as_str().unwrap_or_default(),
    );
    let server = pods_cluster("jane", &pods);
    server.always(
        RouteMatch::get("/api/v1/secrets"),
        FakeResponse::kube_status(403, "Forbidden", "secrets is forbidden"),
    );
    let path = format!("/api/v1/namespaces/{namespace}/secrets");
    serve(
        &server,
        &path,
        "PartialObjectMetadataList",
        "meta.k8s.io/v1",
        &[revision(&namespace, 1, "deployed")],
    );
    server.always(
        RouteMatch::get(&format!("{path}/sh.helm.release.v1.web.v1")),
        FakeResponse::kube_status(403, "Forbidden", "secrets is forbidden"),
    );
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == pods.len() && status.connection.identity.is_confirmed()
    });
    let mut seen: Vec<EventMessage> = Vec::new();
    // Nothing is followed yet: refused, without a row.
    send(&host, Command::OpenKind { kind: releases() });
    let refused = KindStatus::Forbidden {
        verb: "list".to_string(),
    };
    assert!(
        host.wait_for(Duration::from_secs(10), |_| {
            let view = host.kind_view().load();
            view.kind == Some(releases()) && view.status == refused
        }),
        "{:?}",
        host.kind_view().load().status
    );
    // The Secrets of the namespace of the selected Pod are followed.
    send(
        &host,
        Command::Select {
            table: TableId::Pods,
            key: Some(pod),
        },
    );
    wait_rows(&host, &[(namespace.as_str(), "deployed", 1)]);
    let view = host.kind_view().load();
    assert_eq!(view.status, refused, "the table says that it is limited");
    assert_eq!(view.mode, KindMode::Watching);

    let web = release_key(&namespace, "web");
    send(&host, Command::OpenDetail { key: web.clone() });
    assert_eq!(history(&host, &mut seen, &web), [1]);
    send(
        &host,
        Command::ReadRelease {
            release: web,
            revision: 1,
        },
    );
    let failed = next_matching(&host, &mut seen, is_answer);
    let Event::ReleaseFailed { code, params, .. } = &failed else {
        panic!("{failed:?}");
    };
    assert_eq!(*code, Code::RevealForbidden);
    assert_eq!(
        params.get(param::NAME).map(String::as_str),
        Some("sh.helm.release.v1.web.v1")
    );
    let check =
        format!("kubectl auth can-i get secrets --namespace={namespace} --context={CONTEXT}");
    assert_eq!(params.get(param::COMMAND), Some(&check));
    assert_eq!(params.get(param::USER).map(String::as_str), Some("jane"));
    host.shutdown().expect("host stops");
}
