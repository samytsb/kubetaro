//! An Argo CD Application that goes back to a version, from its detail to the cluster, over
//! the in-process fake cluster: the detail says what it deploys and what it deployed with
//! nothing more asked, the popup reads the Application, and one `PATCH` leaves after its
//! button. The password a source carries is in that `PATCH` and nowhere else.

use std::sync::atomic::Ordering;

use http::Method;
use kd_api::application::{ApplicationDepth, ApplicationRollback};
use kd_api::codes::param;
use kd_api::detail::DetailSummary;
use kd_api::protected::{ConfirmationRequest, ProtectedAction};
use kd_api::{Code, Command, Event, EventMessage, Kind, ObjectKey, ResourceId, UnixMillis};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{
    CAPTURING, CONTEXT, ask, capture_turn, captured_logs, is_protected_answer, next_matching,
    press, send, writes,
};
use super::tests::{Fixture, fake_server_with, serve, serve_events, start_live, wait_live};
use crate::live::LiveHost;

const PATH: &str = "/apis/argoproj.io/v1alpha1/namespaces/argocd/applications/shop";
const UID: &str = "0b7c1d4e-0000-4000-8000-0000000000a1";
const PASSWORD: &str = "witness-of-the-helm-values";

/// An Application with three versions; Argo CD syncs it by itself when `automated`.
fn application_json(automated: bool) -> Value {
    let source = json!({
        "repoURL": "https://git.example.com/shop.git", "path": "deploy", "targetRevision": "main",
        "helm": {"parameters": [{"name": "db.password", "value": PASSWORD}]},
    });
    let mut application = json!({
        "apiVersion": "argoproj.io/v1alpha1", "kind": "Application",
        "metadata": {"name": "shop", "namespace": "argocd", "uid": UID,
            "resourceVersion": "31", "creationTimestamp": "2026-12-01T08:00:00Z"},
        "spec": {"source": source.clone(), "destination": {"name": "in-cluster"}},
        "status": {
            "sync": {"status": "Synced", "revision": "ccc"},
            "operationState": {"phase": "Succeeded"},
            "resources": [
                {"kind": "Pod", "version": "v1", "namespace": "shop", "name": "web",
                    "status": "Synced", "health": {"status": "Healthy"}},
                {"kind": "Pod", "version": "v1", "namespace": "shop", "name": "worker",
                    "status": "OutOfSync", "health": {"status": "Healthy"}},
            ],
            "history": [
                {"id": 1, "revision": "aaa", "deployedAt": "2026-12-20T10:00:00Z",
                    "source": source.clone()},
                {"id": 2, "revision": "bbb", "deployedAt": "2026-12-21T10:00:00Z",
                    "source": source.clone()},
                {"id": 3, "revision": "ccc", "deployedAt": "2026-12-22T10:00:00Z",
                    "source": source},
            ],
        },
    });
    if automated {
        application["spec"]["syncPolicy"] = json!({"automated": {}});
    }
    application
}

fn cluster(application: &Value) -> FakeApiServer {
    let server = fake_server_with("jane", true, true);
    serve(&server, "/api/v1/pods", "PodList", "v1", &[]);
    serve_events(&server, &[]);
    server.always(
        RouteMatch::get(PATH),
        FakeResponse::json(200, &application.to_string()),
    );
    server
}

/// The host of `server`, connected as jane, once it knows the kind of the Applications.
fn connected(fixture: &Fixture, server: &FakeApiServer) -> LiveHost {
    let host = start_live(fixture.config(Some(CONTEXT)), server);
    let kinds = host.kinds();
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed()
            && kinds
                .load()
                .get(ResourceId::of("argoproj.io", "applications"))
                .is_some()
    });
    host
}

fn shop() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("argoproj.io", "applications")),
        "argocd",
        "shop",
    )
}

/// Opens the detail of the Application: what it deploys and what it deployed.
fn open(host: &LiveHost, seen: &mut Vec<EventMessage>) -> ApplicationDepth {
    send(host, Command::OpenDetail { key: shop() });
    let event = next_matching(host, seen, |event| {
        matches!(event, Event::DetailUpdated { detail }
            if detail.key == shop() && detail.metadata.created_at != UnixMillis::default())
    });
    let Event::DetailUpdated { detail } = event else {
        panic!("{event:?}");
    };
    let DetailSummary::Resource(summary) = &detail.summary else {
        panic!("{:?}", detail.summary);
    };
    *summary.application.clone().expect("its depth")
}

fn back_to(version: u64) -> ProtectedAction {
    ProtectedAction::RollBackApplication {
        object: shop(),
        version,
        prune: false,
    }
}

/// The popup of `action` once the Application is read, and what it says.
fn read_popup(
    host: &LiveHost,
    seen: &mut Vec<EventMessage>,
    action: &ProtectedAction,
) -> (ConfirmationRequest, ApplicationRollback) {
    let first = ask(host, seen, action);
    assert!(first.write.is_some_and(|facts| facts.application.is_none()));
    let Event::ConfirmationRequired { request } = next_matching(host, seen, is_protected_answer)
    else {
        panic!("no second popup: {:?}", seen.last());
    };
    let said = request
        .write
        .as_ref()
        .and_then(|facts| facts.application.clone())
        .expect("the version it goes back to");
    (*request, *said)
}

fn code_and_command(event: &Event) -> (Code, Option<&str>) {
    match event {
        Event::WriteFailed { code, params, .. } | Event::ActionUnavailable { code, params, .. } => {
            (*code, params.get(param::COMMAND).map(String::as_str))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_version_comes_back_with_one_change_and_its_password_stays_in_it() {
    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
    CAPTURING.store(true, Ordering::SeqCst);
    let server = cluster(&application_json(false));
    let patch = || RouteMatch::new(Method::PATCH, PATH);
    let refusal = |status, reason| FakeResponse::kube_status(status, reason, "refused");
    server.on(patch(), FakeResponse::json(200, "{}"));
    server.on(patch(), refusal(403, "Forbidden"));
    server.on(patch(), refusal(409, "Conflict"));
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let mut seen = Vec::new();

    let asked_before = server.requests().len();
    let depth = open(&host, &mut seen);
    let reads: Vec<String> = server.requests()[asked_before..]
        .iter()
        .filter(|sent| sent.path.contains("argoproj.io"))
        .map(|sent| sent.path.clone())
        .collect();
    assert_eq!(reads, [PATH], "one read of the object fills the two tabs");
    let names: Vec<&str> = depth
        .resources
        .iter()
        .map(|resource| resource.name.as_str())
        .collect();
    assert_eq!(names, ["worker", "web"], "the one that drifts first");
    assert_eq!(
        depth.resources[0].key,
        Some(ObjectKey::namespaced(Kind::Pod, "shop", "worker"))
    );
    assert_eq!(depth.versions.len(), 3);

    let (popup, said) = read_popup(&host, &mut seen, &back_to(1));
    assert_eq!((said.from.id, said.to.id), (3, 1));
    assert_eq!(said.to.sources[0].settings.as_deref(), Some("Helm"));
    assert!(writes(&server).is_empty(), "nothing before the button");
    let applied = press(&host, &mut seen, popup.request);
    assert!(matches!(applied, Event::WriteApplied { .. }), "{applied:?}");
    let sent = writes(&server);
    let [patched] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(
        (&patched.method, patched.path.as_str()),
        (&Method::PATCH, PATH)
    );
    let body: Value = serde_json::from_slice(&patched.body).expect("a JSON patch");
    let operation = &body[2]["value"];
    assert_eq!(operation["initiatedBy"]["username"], "jane");
    assert_eq!(operation["sync"]["revision"], "aaa");
    assert_eq!(operation["sync"]["prune"], false);
    assert!(
        operation.to_string().contains(PASSWORD),
        "the source comes back whole"
    );

    // Refused, then changed in between.
    let (popup, _) = read_popup(&host, &mut seen, &back_to(1));
    let refused = press(&host, &mut seen, popup.request);
    let command = format!(
        "kubectl auth can-i patch applications.argoproj.io --namespace=argocd --context={CONTEXT}"
    );
    assert_eq!(
        code_and_command(&refused),
        (Code::WriteForbidden, Some(command.as_str()))
    );
    let (popup, _) = read_popup(&host, &mut seen, &back_to(1));
    let conflict = press(&host, &mut seen, popup.request);
    assert_eq!(code_and_command(&conflict), (Code::WriteConflict, None));
    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);

    // Nothing the UI, the assistant or a report could show holds the password.
    let events = serde_json::to_string(&seen).expect("the events as JSON");
    assert!(!events.contains(PASSWORD), "in an event");
    let logged = logs
        .lock()
        .map(|buffer| String::from_utf8_lossy(&buffer[logged_before..]).into_owned())
        .expect("the log lines");
    assert!(logged.contains("application rollback"), "its own log line");
    assert!(!logged.contains(PASSWORD), "in a log line");
}

#[test]
fn what_argo_cd_refuses_has_no_popup_and_sends_nothing() {
    let _turn = capture_turn();
    for (application, version, code) in [
        (application_json(true), 1, Code::WriteAutoSync),
        (application_json(false), 9, Code::WriteRevisionGone),
        (application_json(false), 3, Code::WriteRevisionCurrent),
    ] {
        let server = cluster(&application);
        let fixture = Fixture::new();
        let host = connected(&fixture, &server);
        let mut seen = Vec::new();
        let depth = open(&host, &mut seen);
        assert_eq!(depth.auto_sync, code == Code::WriteAutoSync);
        ask(&host, &mut seen, &back_to(version));
        let answer = next_matching(&host, &mut seen, is_protected_answer);
        assert!(
            matches!(answer, Event::ActionUnavailable { .. }),
            "{answer:?}"
        );
        assert_eq!(code_and_command(&answer), (code, None));
        host.shutdown().expect("host stops");
        assert!(writes(&server).is_empty(), "{code}");
    }
}
