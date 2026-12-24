//! The requests an operator carries out, from the popup to the cluster, over the
//! in-process fake cluster: nothing that changes the cluster leaves before the button of
//! the popup; then exactly one change, after a read for a sync and a renewal. A 403 gives
//! the `kubectl auth can-i` command of the request refused, a 409 its code. A sync that
//! runs already has no popup.

use http::Method;
use kd_api::codes::param;
use kd_api::protected::{ConfirmationRequest, ProtectedAction, WriteNote};
use kd_api::{Code, Command, Event, EventMessage, Kind, ObjectKey, ResourceId, UnixMillis};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RecordedRequest, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{
    CONTEXT, ask, capture_turn, is_protected_answer, next_matching, press, send, writes,
};
use super::tests::{Fixture, fake_server_with, serve, serve_events, start_live, wait_live};
use crate::live::LiveHost;

const APPLICATION: &str = "/apis/argoproj.io/v1alpha1/namespaces/argocd/applications/shop";
const APPLICATION_UID: &str = "0b7c1d4e-0000-4000-8000-0000000000a1";
const CERTIFICATE: &str = "/apis/cert-manager.io/v1/namespaces/payments/certificates/web";
const CERTIFICATE_UID: &str = "0b7c1d4e-0000-4000-8000-0000000000a2";
const EXTERNAL_SECRET: &str = "/apis/external-secrets.io/v1/namespaces/payments/externalsecrets/db";
const EXTERNAL_SECRET_UID: &str = "0b7c1d4e-0000-4000-8000-0000000000a3";

fn application_json(phase: &str) -> Value {
    json!({
        "apiVersion": "argoproj.io/v1alpha1", "kind": "Application",
        "metadata": {"name": "shop", "namespace": "argocd", "uid": APPLICATION_UID,
            "resourceVersion": "31", "creationTimestamp": "2026-12-01T08:00:00Z"},
        "spec": {"source": {"repoURL": "https://git.example.com/shop.git", "path": "deploy",
            "targetRevision": "main"}},
        "status": {"sync": {"status": "OutOfSync", "revision": "4f1c2a4"},
            "operationState": {"phase": phase},
            "resources": [{"kind": "ConfigMap", "namespace": "shop", "name": "old",
                "status": "OutOfSync", "requiresPruning": true}]},
    })
}

fn certificate_json() -> Value {
    json!({
        "apiVersion": "cert-manager.io/v1", "kind": "Certificate",
        "metadata": {"name": "web", "namespace": "payments", "uid": CERTIFICATE_UID,
            "resourceVersion": "8", "generation": 2,
            "creationTimestamp": "2026-12-01T08:00:00Z"},
        "spec": {"secretName": "web-tls"},
        "status": {"conditions": [{"type": "Ready", "status": "True"}]},
    })
}

/// The cluster of these tests: Argo CD, cert-manager and External Secrets, with one object
/// of each. The ExternalSecret has no periodic refresh.
fn cluster() -> FakeApiServer {
    let server = fake_server_with("jane", true, true);
    serve(&server, "/api/v1/pods", "PodList", "v1", &[]);
    serve_events(&server, &[]);
    let eso = "/apis/external-secrets.io/v1";
    let external_secret = json!({
        "apiVersion": "external-secrets.io/v1", "kind": "ExternalSecret",
        "metadata": {"name": "db", "namespace": "payments", "uid": EXTERNAL_SECRET_UID,
            "resourceVersion": "5", "creationTimestamp": "2026-12-01T08:00:00Z"},
        "spec": {"refreshInterval": "0s", "secretStoreRef": {"name": "vault"},
            "data": [{"secretKey": "password", "remoteRef": {"key": "db"}}]},
    });
    for (plural, list, items) in [
        (
            "externalsecrets",
            "ExternalSecretList",
            vec![external_secret],
        ),
        ("secretstores", "SecretStoreList", Vec::new()),
        ("clustersecretstores", "ClusterSecretStoreList", Vec::new()),
    ] {
        serve(
            &server,
            &format!("{eso}/{plural}"),
            list,
            "external-secrets.io/v1",
            &items,
        );
    }
    server.always(
        RouteMatch::get(CERTIFICATE),
        FakeResponse::json(200, &certificate_json().to_string()),
    );
    server
}

/// The host of `server`, connected as jane, with every kind known.
fn connected(fixture: &Fixture, server: &FakeApiServer) -> LiveHost {
    let host = start_live(fixture.config(Some(CONTEXT)), server);
    let kinds = host.kinds();
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed()
            && status.object_count(Kind::ExternalSecret) == 1
            && kinds
                .load()
                .get(ResourceId::of("argoproj.io", "applications"))
                .is_some()
    });
    host
}

fn application() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("argoproj.io", "applications")),
        "argocd",
        "shop",
    )
}

/// Opens the detail of `key` and waits until its object is read (its uid is known then).
fn open(host: &LiveHost, seen: &mut Vec<EventMessage>, key: &ObjectKey) {
    send(host, Command::OpenDetail { key: key.clone() });
    next_matching(host, seen, |event| {
        matches!(event, Event::DetailUpdated { detail }
            if &detail.key == key && detail.metadata.created_at != UnixMillis::default())
    });
}

/// The popup of the sync `action` once its Application is read.
fn sync_popup(
    host: &LiveHost,
    seen: &mut Vec<EventMessage>,
    action: &ProtectedAction,
) -> Box<ConfirmationRequest> {
    let first = ask(host, seen, action);
    assert!(first.write.is_some_and(|facts| facts.sync.is_none()));
    let Event::ConfirmationRequired { request } = next_matching(host, seen, is_protected_answer)
    else {
        panic!("no second popup: {:?}", seen.last());
    };
    request
}

fn body(sent: &RecordedRequest) -> Value {
    serde_json::from_slice(&sent.body).unwrap_or(Value::Null)
}

fn code_and_command(event: &Event) -> (Code, Option<&str>) {
    match event {
        Event::WriteFailed { code, params, .. } => {
            (*code, params.get(param::COMMAND).map(String::as_str))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_refresh_and_a_sync_of_an_application_reach_the_cluster_after_their_popup() {
    // Not while another test counts the log lines of its requests.
    let _turn = capture_turn();
    let server = cluster();
    server.always(
        RouteMatch::get(APPLICATION),
        FakeResponse::json(200, &application_json("Succeeded").to_string()),
    );
    let patch = || RouteMatch::new(Method::PATCH, APPLICATION);
    let accepted = || FakeResponse::json(200, "{}");
    let refusal = |status, reason| FakeResponse::kube_status(status, reason, "refused");
    server.on(patch(), accepted());
    server.on(patch(), accepted());
    server.on(patch(), refusal(403, "Forbidden"));
    server.on(patch(), refusal(409, "Conflict"));
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let mut seen = Vec::new();
    let key = application();
    open(&host, &mut seen, &key);

    // The refresh, then turned into a hard one in its popup.
    let refresh = ProtectedAction::Refresh {
        object: key.clone(),
        hard: false,
    };
    let popup = ask(&host, &mut seen, &refresh);
    let facts = popup.write.as_ref().expect("the write facts");
    assert_eq!(
        (facts.kind_name.as_str(), facts.uid.as_str()),
        ("Application", APPLICATION_UID)
    );
    send(
        &host,
        Command::ChangeProtectedOption {
            request: popup.request,
            on: true,
        },
    );
    let Event::ConfirmationRequired { request: hard } =
        next_matching(&host, &mut seen, is_protected_answer)
    else {
        panic!("{:?}", seen.last());
    };
    assert_eq!(hard.action, refresh.clone().with_option(true));
    assert!(writes(&server).is_empty(), "nothing before the button");
    let applied = press(&host, &mut seen, hard.request);
    assert!(
        matches!(&applied, Event::WriteApplied { action, .. } if *action == hard.action),
        "{applied:?}"
    );
    let sent = writes(&server);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        body(&sent[0]),
        json!({"metadata": {"uid": APPLICATION_UID,
            "annotations": {"argocd.argoproj.io/refresh": "hard"}}})
    );

    // The sync: its popup reads the Application, and changes nothing.
    let sync = ProtectedAction::Sync {
        object: key.clone(),
        prune: false,
    };
    let popup = sync_popup(&host, &mut seen, &sync);
    let facts = popup
        .write
        .as_ref()
        .and_then(|facts| facts.sync.as_ref())
        .expect("what it deploys");
    assert_eq!(facts.sources[0].target.as_deref(), Some("main"));
    assert_eq!(facts.sources[0].compared.as_deref(), Some("4f1c2a4"));
    assert_eq!(facts.prunable, ["ConfigMap shop/old"]);
    assert_eq!(writes(&server).len(), 1);
    let applied = press(&host, &mut seen, popup.request);
    assert!(matches!(applied, Event::WriteApplied { .. }), "{applied:?}");
    let sent = writes(&server);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(
        body(&sent[1]),
        json!({
            "metadata": {"uid": APPLICATION_UID, "resourceVersion": "31"},
            "operation": {"initiatedBy": {"username": "jane"},
                "sync": {"prune": false, "syncStrategy": {"hook": {}}}},
        })
    );

    // Refused, then changed in between.
    let popup = sync_popup(&host, &mut seen, &sync);
    let refused = press(&host, &mut seen, popup.request);
    let command = format!(
        "kubectl auth can-i patch applications.argoproj.io --namespace=argocd --context={CONTEXT}"
    );
    assert_eq!(
        code_and_command(&refused),
        (Code::WriteForbidden, Some(command.as_str()))
    );
    let popup = sync_popup(&host, &mut seen, &sync);
    let conflict = press(&host, &mut seen, popup.request);
    assert_eq!(code_and_command(&conflict), (Code::WriteConflict, None));
    host.shutdown().expect("host stops");
    assert!(
        writes(&server)
            .iter()
            .all(|sent| sent.method == Method::PATCH && sent.path == APPLICATION),
        "no DELETE, no POST: Argo CD does the work"
    );
}

#[test]
fn a_sync_that_runs_already_has_no_popup() {
    let _turn = capture_turn();
    let server = cluster();
    server.always(
        RouteMatch::get(APPLICATION),
        FakeResponse::json(200, &application_json("Running").to_string()),
    );
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let mut seen = Vec::new();
    let key = application();
    open(&host, &mut seen, &key);
    ask(
        &host,
        &mut seen,
        &ProtectedAction::Sync {
            object: key,
            prune: false,
        },
    );
    let answer = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(&answer, Event::ActionUnavailable { code: Code::WriteSyncRunning, params, .. }
            if params.get(param::NAME).map(String::as_str) == Some("shop")),
        "{answer:?}"
    );
    host.shutdown().expect("host stops");
    assert!(writes(&server).is_empty());
}

#[test]
fn a_resync_and_a_renewal_reach_the_cluster_after_their_popup() {
    let _turn = capture_turn();
    let server = cluster();
    let status_path = format!("{CERTIFICATE}/status");
    let put = || RouteMatch::new(Method::PUT, &status_path);
    server.on(
        RouteMatch::new(Method::PATCH, EXTERNAL_SECRET),
        FakeResponse::json(200, "{}"),
    );
    server.on(put(), FakeResponse::json(200, "{}"));
    server.on(
        put(),
        FakeResponse::kube_status(403, "Forbidden", "certificates/status is forbidden"),
    );
    server.on(
        put(),
        FakeResponse::kube_status(409, "Conflict", "the object has been modified"),
    );
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let mut seen = Vec::new();

    // The ExternalSecret is in the engine: its uid needs no detail.
    let resync = ProtectedAction::Resync {
        object: ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db"),
    };
    let popup = ask(&host, &mut seen, &resync);
    let facts = popup.write.as_ref().expect("the write facts");
    assert_eq!(facts.uid, EXTERNAL_SECRET_UID);
    assert_eq!(facts.notes, [WriteNote::NoPeriodicRefresh]);
    assert!(writes(&server).is_empty(), "nothing before the button");
    let applied = press(&host, &mut seen, popup.request);
    assert!(matches!(applied, Event::WriteApplied { .. }), "{applied:?}");
    let sent = writes(&server);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        (sent[0].method.clone(), sent[0].path.as_str()),
        (Method::PATCH, EXTERNAL_SECRET)
    );
    let patch = body(&sent[0]);
    assert_eq!(patch["metadata"]["uid"], EXTERNAL_SECRET_UID);
    let at: i64 = patch["metadata"]["annotations"]["force-sync"]
        .as_str()
        .and_then(|seconds| seconds.parse().ok())
        .expect("the time in Unix seconds");
    assert!(at > 1_700_000_000, "{at}");

    let certificate = ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("cert-manager.io", "certificates")),
        "payments",
        "web",
    );
    open(&host, &mut seen, &certificate);
    let renew = ProtectedAction::Renew {
        object: certificate,
    };
    let popup = ask(&host, &mut seen, &renew);
    assert_eq!(writes(&server).len(), 1);
    let applied = press(&host, &mut seen, popup.request);
    assert!(matches!(applied, Event::WriteApplied { .. }), "{applied:?}");
    let sent = writes(&server);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(
        (sent[1].method.clone(), sent[1].path.as_str()),
        (Method::PUT, status_path.as_str())
    );
    let renewed = body(&sent[1]);
    assert_eq!(renewed["metadata"]["resourceVersion"], "8");
    assert_eq!(renewed["spec"], certificate_json()["spec"]);
    let condition = &renewed["status"]["conditions"][1];
    assert_eq!(
        (&condition["type"], &condition["reason"]),
        (&json!("Issuing"), &json!("ManuallyTriggered"))
    );

    let popup = ask(&host, &mut seen, &renew);
    let refused = press(&host, &mut seen, popup.request);
    let command = format!(
        "kubectl auth can-i update certificates.cert-manager.io --subresource=status \
         --namespace=payments --context={CONTEXT}"
    );
    assert_eq!(
        code_and_command(&refused),
        (Code::WriteForbidden, Some(command.as_str()))
    );
    let popup = ask(&host, &mut seen, &renew);
    let conflict = press(&host, &mut seen, popup.request);
    assert_eq!(code_and_command(&conflict), (Code::WriteConflict, None));
    host.shutdown().expect("host stops");
}
