//! The creation from a text, from the editor to the cluster, over the in-process fake
//! cluster: a dry run per object, one popup, then one `POST` per object. A name that is
//! taken (409) is refused and never changed; a 403 gives the `kubectl auth can-i` command.
//! The values of a Secret stay in the requests: no event, no log and no file holds them.

use std::sync::atomic::Ordering;

use http::Method;
use kd_api::codes::param;
use kd_api::create::{CreateConfirmation, CreateObject, CreateProblem, CreateReport};
use kd_api::edit::EditDraft;
use kd_api::{Code, Command, Event, EventMessage, ResourceId};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{
    CAPTURING, CONTEXT, capture_turn, captured_logs, next_matching, send, writes,
};
use super::tests::{Fixture, dataset_pods, pods_cluster, start_live, wait_live};
use crate::live::LiveHost;

const SECRETS: &str = "/api/v1/namespaces/shop/secrets";
const DEPLOYMENTS: &str = "/apis/apps/v1/namespaces/default/deployments";
const WITNESS: &str = "kd-witness-created-secret";

const TEXT: &str = "apiVersion: v1
kind: Secret
metadata:
  name: db
  namespace: shop
stringData:
  password: kd-witness-created-secret
---
apiVersion: apps/v1
kind: Deployment
metadata:
  name: api
";

/// `POST` on `path`, as a dry run or not.
fn post(path: &str, dry_run: bool) -> RouteMatch {
    let route = RouteMatch::new(Method::POST, path);
    if dry_run {
        route.query("dryRun", "All")
    } else {
        route
    }
}

fn accepted() -> FakeResponse {
    let body = json!({"kind": "Secret", "data": {"password": WITNESS}});
    FakeResponse::json(201, &body.to_string())
}

fn connected(fixture: &Fixture, server: &FakeApiServer) -> LiveHost {
    let host = start_live(fixture.config(Some(CONTEXT)), server);
    let kinds = host.kinds();
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed()
            && kinds
                .load()
                .get(ResourceId::of("apps", "deployments"))
                .is_some()
    });
    host
}

/// Checks `text` and returns the answer: the popup, or the refusal.
fn check(host: &LiveHost, seen: &mut Vec<EventMessage>, text: &str) -> Event {
    let draft = EditDraft::new(text.to_string());
    send(host, Command::ReviewCreate { draft });
    next_matching(host, seen, |event| {
        matches!(
            event,
            Event::CreateConfirmationRequired { .. } | Event::CreateRejected { .. }
        )
    })
}

fn popup(host: &LiveHost, seen: &mut Vec<EventMessage>) -> CreateConfirmation {
    match check(host, seen, TEXT) {
        Event::CreateConfirmationRequired { confirmation } => *confirmation,
        other => panic!("{other:?}"),
    }
}

fn press(host: &LiveHost, seen: &mut Vec<EventMessage>, request: u64) -> CreateReport {
    send(host, Command::ConfirmCreate { request });
    match next_matching(host, seen, |event| {
        matches!(event, Event::CreateFinished { .. })
    }) {
        Event::CreateFinished { report } => *report,
        other => panic!("{other:?}"),
    }
}

fn names(objects: &[CreateObject]) -> Vec<&str> {
    objects.iter().map(|object| object.name.as_str()).collect()
}

fn command(problem: &CreateProblem) -> Option<&str> {
    problem.params.get(param::COMMAND).map(String::as_str)
}

#[test]
fn a_text_is_checked_then_created_after_its_popup() {
    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
    CAPTURING.store(true, Ordering::SeqCst);
    let server = pods_cluster("jane", &dataset_pods(1));
    for path in [SECRETS, DEPLOYMENTS] {
        server.always(post(path, true), accepted());
    }
    // Created, then taken: the second time, the Secret is there already.
    let taken = FakeResponse::kube_status(
        409,
        "AlreadyExists",
        "secrets \"db\" already exists: kd-witness-created-secret",
    );
    server.on(post(SECRETS, false), accepted());
    server.on(post(SECRETS, false), taken);
    server.always(post(DEPLOYMENTS, false), accepted());
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let mut seen = Vec::new();

    let shown = popup(&host, &mut seen);
    assert_eq!(names(&shown.objects), ["db", "api"]);
    assert_eq!(
        (shown.context.as_str(), shown.identity.as_str()),
        (CONTEXT, "jane")
    );
    // The context names no namespace.
    let defaulted = shown.defaulted.as_ref().expect("the Deployment names none");
    assert_eq!(defaulted.namespace, "default");
    let checks = writes(&server);
    let sent: Vec<_> = checks
        .iter()
        .map(|sent| (sent.path.as_str(), sent.query.as_deref()))
        .collect();
    let dry_run = Some("dryRun=All&fieldValidation=Strict");
    assert_eq!(sent, [(SECRETS, dry_run), (DEPLOYMENTS, dry_run)]);

    let done = press(&host, &mut seen, shown.request);
    assert!(done.is_complete(), "{done:?}");
    assert_eq!(names(&done.created), ["db", "api"]);
    let created = writes(&server).split_off(checks.len());
    let sent: Vec<_> = created
        .iter()
        .map(|sent| {
            (
                sent.method.clone(),
                sent.path.as_str(),
                sent.query.as_deref(),
            )
        })
        .collect();
    let strict = Some("fieldValidation=Strict");
    assert_eq!(
        sent,
        [
            (Method::POST, SECRETS, strict),
            (Method::POST, DEPLOYMENTS, strict)
        ]
    );
    let body: Value = serde_json::from_slice(&created[0].body).expect("a JSON body");
    assert_eq!(
        body,
        json!({"apiVersion": "v1", "kind": "Secret",
            "metadata": {"name": "db", "namespace": "shop"},
            "stringData": {"password": WITNESS}})
    );

    // Taken between the popup and the button: said, nothing after it is sent.
    let shown = popup(&host, &mut seen);
    let sent_before = writes(&server).len();
    let stopped = press(&host, &mut seen, shown.request);
    assert!(stopped.created.is_empty());
    assert_eq!(names(&stopped.not_sent), ["api"]);
    let problem = stopped.stopped.as_ref().expect("what stopped it");
    assert_eq!(problem.code, Code::CreateExists);
    assert!(!problem.params.contains_key(param::MESSAGE));
    assert_eq!(writes(&server).len(), sent_before + 1);
    assert!(
        writes(&server)
            .iter()
            .all(|sent| sent.method == Method::POST),
        "an object that exists is never changed"
    );
    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);

    // The value of the Secret: in the requests only.
    let events = serde_json::to_string(&seen).expect("events");
    assert!(!events.contains(WITNESS) && !format!("{seen:?}").contains(WITNESS));
    let logged = logs
        .lock()
        .map(|buffer| String::from_utf8_lossy(&buffer[logged_before..]).into_owned())
        .unwrap_or_default();
    assert_eq!(logged.matches("create answered").count(), 7, "{logged}");
    assert!(!logged.contains(WITNESS), "{logged}");
    let stored = fixture.stored_bytes();
    let leaked = stored
        .windows(WITNESS.len())
        .any(|window| window == WITNESS.as_bytes());
    assert!(!leaked, "on the disk");
}

#[test]
fn a_refused_check_says_every_problem_and_creates_nothing() {
    let _turn = capture_turn();
    let server = pods_cluster("jane", &dataset_pods(1));
    server.always(
        post(SECRETS, true),
        FakeResponse::kube_status(403, "Forbidden", "secrets is forbidden"),
    );
    server.always(
        post(DEPLOYMENTS, true),
        FakeResponse::kube_status(
            409,
            "AlreadyExists",
            "deployments.apps \"api\" already exists",
        ),
    );
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let mut seen = Vec::new();
    let Event::CreateRejected { problems } = check(&host, &mut seen, TEXT) else {
        panic!("{:?}", seen.last());
    };
    let said: Vec<_> = problems
        .iter()
        .map(|problem| (problem.code, problem.line, command(problem)))
        .collect();
    let can_i = format!("kubectl auth can-i create secrets --namespace=shop --context={CONTEXT}");
    assert_eq!(
        said,
        [
            (Code::CreateForbidden, Some(1), Some(can_i.as_str())),
            (Code::CreateExists, Some(9), None),
        ]
    );

    // A kind the cluster does not serve: no request at all.
    let sent = writes(&server).len();
    let unknown = "apiVersion: acme.io/v1\nkind: Shop\nmetadata: {name: a}\n";
    let Event::CreateRejected { problems } = check(&host, &mut seen, unknown) else {
        panic!("{:?}", seen.last());
    };
    assert_eq!(problems[0].code, Code::CreateUnknownKind);
    host.shutdown().expect("host stops");
    assert_eq!(writes(&server).len(), sent);
    assert!(
        writes(&server)
            .iter()
            .all(|sent| sent.query.as_deref() == Some("dryRun=All&fieldValidation=Strict")),
        "dry runs only"
    );
}
