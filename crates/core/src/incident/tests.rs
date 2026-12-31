//! The container that fails, the warnings that are the same, and a log without its secrets.

use std::time::Duration;

use bytes::Bytes;
use kd_api::Freshness;
use serde_json::{Value, json};

use super::*;
use crate::decode_meta::decode_event;
use crate::decode_pod::decode_pod;
use crate::live::TransportError;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use crate::model::Interner;

/// 2026-11-13T18:00:00Z.
const NOW: UnixMillis = 1_794_592_800_000;
const MINUTE: i64 = 60_000;
const LOG: &str = "/api/v1/namespaces/shop/pods/api-0/log";

fn at(minute: u32) -> String {
    format!("2026-11-13T18:{minute:02}:00Z")
}

/// The uid of what `text` names: one of its own, in the form of a uid.
fn uid(text: &str) -> String {
    let sum = text.bytes().fold(7u64, |sum, byte| {
        sum.wrapping_mul(31).wrapping_add(u64::from(byte))
    });
    format!("00000000-0000-4000-8000-{:012x}", sum & 0xffff_ffff_ffff)
}

/// A container status: its state, its restarts, and how it ended last with the minute.
fn status(name: &str, state: Value, restarts: u32, last: Option<(i32, u32)>) -> Value {
    let mut status =
        json!({"name": name, "ready": false, "restartCount": restarts, "state": state});
    if let Some((code, minute)) = last {
        status["lastState"] = json!({"terminated": {
            "exitCode": code, "reason": "OOMKilled", "finishedAt": at(minute),
        }});
    }
    status
}

fn waiting(reason: &str) -> Value {
    json!({"waiting": {"reason": reason}})
}

fn running() -> Value {
    json!({"running": {"startedAt": at(0)}})
}

fn pod(name: &str, statuses: &[Value]) -> Value {
    let containers: Vec<Value> = statuses
        .iter()
        .map(|status| json!({"name": status["name"]}))
        .collect();
    json!({
        "metadata": {
            "name": name, "namespace": "shop", "uid": uid(name),
            "creationTimestamp": at(0),
            "labels": {"pod-template-hash": "7d9f"},
            "ownerReferences": [{
                "apiVersion": "apps/v1", "kind": "ReplicaSet", "name": "api-7d9f",
                "uid": "11111111-1111-4111-8111-111111111111", "controller": true,
            }],
        },
        "spec": {"containers": containers},
        "status": {"phase": "Running", "containerStatuses": statuses},
    })
}

/// A Warning Event about a Pod or another object of the namespace.
fn warning(kind: &str, name: &str, reason: &str, message: &str, count: u32, last: u32) -> Value {
    json!({
        "metadata": {
            "name": format!("{name}.{reason}.{last}.{count}"), "namespace": "shop",
            "uid": uid(&format!("{name}-{reason}-{last}-{message}")), "creationTimestamp": at(0),
        },
        "involvedObject": {
            "kind": kind, "name": name, "namespace": "shop", "uid": uid(name),
        },
        "type": "Warning", "reason": reason, "message": message, "count": count,
        "firstTimestamp": at(1), "lastTimestamp": at(last),
    })
}

fn state(pods: &[Value], events: &[Value]) -> State {
    let mut state = State::default();
    let mut interner = Interner::new();
    for pod in pods {
        let pod = decode_pod(&pod.to_string(), &mut interner).expect("a Pod");
        state.pods.insert(pod.meta.key(Kind::Pod), pod);
    }
    for event in events {
        let event = decode_event(&event.to_string(), &mut interner).expect("an Event");
        state.events.insert(event.meta.key(Kind::Event), event);
    }
    state
}

fn named(kind: Kind, word: &str, name: &str) -> IncidentObject {
    IncidentObject {
        key: ObjectKey::namespaced(kind, "shop", name),
        kind: word.to_string(),
    }
}

fn a_pod(name: &str) -> IncidentObject {
    named(Kind::Pod, "Pod", name)
}

fn deployment(name: &str) -> IncidentObject {
    named(
        Kind::Resource(ResourceId::of("apps", "deployments")),
        "Deployment",
        name,
    )
}

const OPEN: Span = Span {
    since: None,
    until: None,
};

/// The Pod, the container and the run that are read.
fn read_of(held: &Held) -> Option<(&str, &str, bool)> {
    let request = held.request.as_ref()?;
    Some((&request.pod, &request.container, request.previous))
}

#[test]
fn a_crash_loop_is_read_in_the_run_before() {
    let state = state(
        &[pod(
            "api-0",
            &[
                status("proxy", running(), 0, None),
                status("app", waiting("CrashLoopBackOff"), 36, Some((137, 43))),
            ],
        )],
        &[],
    );
    let held = held(&state, &[a_pod("api-0")], OPEN);
    assert_eq!(read_of(&held), Some(("api-0", "app", true)));
    assert_eq!(held.log, IncidentLog::Reading);
    let container = held.container.expect("the container that fails");
    assert_eq!(
        (container.view.restart_count, container.pod.name.as_str()),
        (36, "api-0")
    );
    let request = held.request.expect("a request");
    // One more than what is shown: it says whether there was more.
    assert_eq!(
        (request.start, request.follow),
        (LogStart::Tail(201), false)
    );
}

#[test]
fn the_pods_of_a_workload_are_searched_and_the_last_to_fail_wins() {
    let crash = |restarts, minute| {
        status(
            "app",
            waiting("CrashLoopBackOff"),
            restarts,
            Some((1, minute)),
        )
    };
    let mut fine = pod("api-1", &[status("app", running(), 0, None)]);
    fine["status"]["containerStatuses"][0]["ready"] = json!(true);
    let state = state(
        &[
            pod("api-0", &[crash(40, 20)]),
            fine,
            pod("api-2", &[crash(3, 41)]),
            pod(
                "api-3",
                &[status(
                    "app",
                    waiting("CreateContainerConfigError"),
                    0,
                    None,
                )],
            ),
        ],
        &[],
    );
    assert_eq!(
        read_of(&held(&state, &[deployment("api")], OPEN)),
        Some(("api-2", "app", true))
    );
    // The owner of a Pod, as a chain names it.
    let owner = named(Kind::Owner, "ReplicaSet", "api-7d9f");
    assert_eq!(
        read_of(&held(&state, &[owner], OPEN)),
        Some(("api-2", "app", true))
    );
}

#[test]
fn a_container_that_never_started_wrote_nothing() {
    let state = state(
        &[pod(
            "api-0",
            &[
                status("proxy", waiting("ContainerCreating"), 0, None),
                status("app", waiting("CreateContainerConfigError"), 0, None),
            ],
        )],
        &[],
    );
    let held = held(&state, &[a_pod("api-0")], OPEN);
    assert_eq!(held.request, None);
    assert_eq!(
        held.log,
        IncidentLog::NotStarted {
            reason: Some("CreateContainerConfigError".to_string())
        }
    );
    assert_eq!(
        held.container.map(|own| own.view.name).as_deref(),
        Some("app")
    );
}

#[test]
fn a_problem_without_a_failing_container_reads_nothing() {
    let mut fine = pod("api-0", &[status("app", running(), 0, None)]);
    fine["status"]["containerStatuses"][0]["ready"] = json!(true);
    let mut done = pod(
        "job-0",
        &[status(
            "app",
            json!({"terminated": {"exitCode": 0}}),
            0,
            None,
        )],
    );
    done["status"]["phase"] = json!("Succeeded");
    let state = state(&[fine, done], &[]);
    let node = IncidentObject {
        key: ObjectKey::cluster(Kind::Resource(ResourceId::of("", "nodes")), "node-1"),
        kind: "Node".to_string(),
    };
    let held = held(
        &state,
        &[node, a_pod("api-0"), a_pod("job-0"), a_pod("gone")],
        OPEN,
    );
    assert_eq!(
        (held.log, held.container, held.request),
        (IncidentLog::NoContainer, None, None)
    );
}

#[test]
fn a_container_that_came_back_is_read_in_the_run_that_failed() {
    // It runs between two failures, and the one before the problem is not of it.
    let between = |ready: bool| {
        let mut pod = pod("api-0", &[status("app", running(), 4, Some((137, 30)))]);
        pod["status"]["containerStatuses"][0]["ready"] = json!(ready);
        state(&[pod], &[])
    };
    let span = |since: i64, until: Option<i64>| Span {
        since: Some(NOW + since * MINUTE),
        until: until.map(|until| NOW + until * MINUTE),
    };
    let read = |state: &State, span| held(state, &[a_pod("api-0")], span);
    assert_eq!(
        read_of(&read(&between(true), span(20, None))),
        Some(("api-0", "app", true))
    );
    // It fails now, and what it says now is what counts.
    assert_eq!(
        read_of(&read(&between(false), span(40, None))),
        Some(("api-0", "app", false))
    );
    assert_eq!(
        read(&between(true), span(40, None)).log,
        IncidentLog::NoContainer
    );
    // A problem that is over: what failed while it lasted, not what fails since.
    assert_eq!(
        read_of(&read(&between(false), span(20, Some(35)))),
        Some(("api-0", "app", true))
    );
    assert_eq!(
        read(&between(false), span(10, Some(20))).log,
        IncidentLog::NoContainer
    );
}

#[test]
fn the_same_warning_on_several_pods_is_one() {
    let back_off = |name: &str, count, last| {
        let message = format!(
            "Back-off restarting failed container app in pod {name}_shop({})",
            uid(name)
        );
        warning("Pod", name, "BackOff", &message, count, last)
    };
    let mut normal = warning("Pod", "api-0", "Pulled", "image pulled", 1, 50);
    normal["type"] = json!("Normal");
    let state = state(
        &[],
        &[
            back_off("api-0", 30, 40),
            back_off("api-1", 7, 43),
            warning(
                "Pod",
                "api-0",
                "Unhealthy",
                "Readiness probe failed",
                12,
                41,
            ),
            warning("Deployment", "api", "Failed", "quota exceeded", 1, 5),
            // Of another object, and not a warning.
            warning("Pod", "other", "BackOff", "Back-off", 9, 44),
            normal,
        ],
    );
    let objects = [deployment("api"), a_pod("api-0"), a_pod("api-1")];
    let held = held(&state, &objects, OPEN);
    let seen: Vec<_> = held
        .events
        .iter()
        .map(|event| {
            (
                event.reason.as_deref().unwrap_or_default(),
                &*event.name,
                event.objects,
                event.count,
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("BackOff", "api-1", 2, 37),
            ("Unhealthy", "api-0", 1, 12),
            ("Failed", "api", 1, 1)
        ]
    );
    let first = &held.events[0];
    assert!(
        first
            .message
            .as_deref()
            .is_some_and(|text| text.contains("api-1_shop")),
        "{first:?}"
    );
    assert_eq!(
        (first.first_at, first.last_at),
        (NOW + MINUTE, NOW + 43 * MINUTE)
    );
    assert_eq!(held.more_events, 0);
}

#[test]
fn two_messages_of_one_reason_are_both_told_and_a_long_list_is_cut() {
    let mut events = vec![
        warning("Pod", "api-0", "Failed", "Error: ErrImagePull", 3, 58),
        warning(
            "Pod",
            "api-0",
            "Failed",
            "failed to pull: unauthorized",
            3,
            59,
        ),
    ];
    for number in 0..40u32 {
        events.push(warning(
            "Pod",
            "api-0",
            "Odd",
            &format!("line {number}"),
            1,
            number + 2,
        ));
    }
    let state = state(&[], &events);
    let held = held(&state, &[a_pod("api-0")], OPEN);
    assert_eq!(held.events.len(), INCIDENT_MAX_EVENTS);
    assert_eq!(held.more_events, 12);
    let messages: Vec<_> = held.events[..2]
        .iter()
        .filter_map(|event| event.message.as_deref())
        .collect();
    assert_eq!(
        messages,
        ["failed to pull: unauthorized", "Error: ErrImagePull"]
    );
}

/// The kubelet writes whole seconds and the scheduler a fraction: within one second the last
/// warning written comes first, and the same one on two Pods names the last of them.
#[test]
fn the_warnings_of_one_second_are_told_the_last_written_first() {
    let written = |name: &str, reason: &str, version: &str| {
        let mut event = warning("Pod", name, reason, "said", 1, 40);
        event["metadata"]["resourceVersion"] = json!(version);
        event
    };
    let mut scheduled = written("api-0", "FailedScheduling", "998");
    scheduled["lastTimestamp"] = Value::Null;
    scheduled["eventTime"] = json!(at(40).replace('Z', ".400000Z"));
    let events = [
        written("api-0", "BackOff", "1001"),
        written("api-1", "BackOff", "1002"),
        written("api-0", "Unhealthy", "1003"),
        scheduled,
    ];
    let held = held(
        &state(&[], &events),
        &[a_pod("api-0"), a_pod("api-1")],
        OPEN,
    );
    let seen: Vec<_> = (held.events.iter())
        .map(|event| (event.reason.as_deref().unwrap_or_default(), &*event.name))
        .collect();
    assert_eq!(
        seen,
        [
            ("Unhealthy", "api-0"),
            ("BackOff", "api-1"),
            ("FailedScheduling", "api-0")
        ]
    );
}

/// Where the Events are refused, or were never read, that none is held says nothing.
#[test]
fn a_report_knows_that_the_events_of_a_namespace_are_refused() {
    let mut state = state(&[], &[]);
    let failed = |state: &State| held(state, &[a_pod("api-0")], Span::default()).events_failed;
    let refused = |state: &State| held(state, &[a_pod("api-0")], Span::default()).events_refused;
    assert!(!refused(&state));
    let scope = |namespace: Option<&str>| kd_api::Scope {
        kind: Kind::Event,
        namespace: namespace.map(str::to_string),
    };
    state.set_freshness(scope(None), Freshness::Forbidden { at: NOW });
    assert!(refused(&state));
    // They are read there, namespace by namespace.
    state.set_freshness(scope(Some("shop")), Freshness::Live);
    assert!(!refused(&state) && !failed(&state));
    state
        .awaited
        .insert(scope(None), crate::model::FirstList::Failed);
    assert!(failed(&state));
}

#[test]
fn a_resolved_problem_leaves_out_what_came_after_it() {
    let mut late = warning("Pod", "api-0", "Late", "after", 1, 50);
    late["firstTimestamp"] = json!(at(45));
    let state = state(
        &[],
        &[warning("Pod", "api-0", "BackOff", "during", 1, 20), late],
    );
    let span = Span {
        since: Some(NOW + 10 * MINUTE),
        until: Some(NOW + 30 * MINUTE),
    };
    let held = held(&state, &[a_pod("api-0")], span);
    let reasons: Vec<_> = held
        .events
        .iter()
        .filter_map(|event| event.reason.as_deref())
        .collect();
    assert_eq!(reasons, ["BackOff"]);
}

fn request(previous: bool) -> LogRequest {
    LogRequest {
        namespace: "shop".to_string(),
        pod: "api-0".to_string(),
        container: "app".to_string(),
        previous,
        follow: false,
        start: LogStart::Tail(INCIDENT_LOG_LINES + 1),
    }
}

/// A `text/plain` answer.
fn log(text: &str) -> FakeResponse {
    FakeResponse::status(200).chunk(Bytes::copy_from_slice(text.as_bytes()))
}

/// Reads, with a deadline: a test never waits for a server that does not answer.
async fn read(server: &FakeApiServer, request: &LogRequest) -> IncidentLog {
    tokio::time::timeout(Duration::from_secs(10), read_log(server, request))
        .await
        .expect("an answer in time")
}

#[tokio::test]
async fn no_secret_of_a_log_leaves_the_core() {
    let server = FakeApiServer::new();
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let body = format!(
        "{0} starting\n{0} using {token}\n{0} postgres://shop:hunter2@db:5432/shop\n\
         {0} DB_PASSWORD=hunter2 level=info\n{0} -----BEGIN RSA PRIVATE KEY-----\n\
         {0} MIIEowIBAAKC\n{0} c2hvcnQ=\n{0} -----END RSA PRIVATE KEY-----\n{0} out of memory\n",
        at(43)
    );
    server.on(RouteMatch::get(LOG).query("previous", "true"), log(&body));
    let IncidentLog::Read {
        previous,
        lines,
        more,
    } = read(&server, &request(true)).await
    else {
        panic!("the lines");
    };
    assert_eq!((previous, more), (true, false));
    let text = lines
        .iter()
        .map(|line| &*line.text)
        .collect::<Vec<_>>()
        .join("\n");
    for secret in [&*token, "hunter2", "MIIE", "c2hvcnQ"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
    assert!(text.starts_with("starting\nusing [REDACTED]\n"), "{text}");
    assert!(text.ends_with("\nout of memory"), "{text}");
    // The key is one line, and the line after it keeps its own time.
    assert_eq!(lines.len(), 6);
    assert_eq!(lines.iter().map(|line| line.hidden).sum::<u32>(), 4);
    assert_eq!(lines[5].at, Some(NOW + 43 * MINUTE));
}

#[tokio::test]
async fn the_last_lines_are_kept_and_a_long_one_is_cut_after_its_secrets() {
    let server = FakeApiServer::new();
    let mut body = String::new();
    for number in 0..=INCIDENT_LOG_LINES {
        body.push_str(&format!("line {number}\n"));
    }
    // The token stands across the place of the cut.
    let token = "a1B2c3D4".repeat(8);
    body.push_str(&format!(
        "{} token={token} {}",
        "x ".repeat(490),
        "y ".repeat(300)
    ));
    server.on(RouteMatch::get(LOG), log(&body));
    let IncidentLog::Read { lines, more, .. } = read(&server, &request(false)).await else {
        panic!("the lines");
    };
    assert!(more);
    assert_eq!(lines.len(), INCIDENT_LOG_LINES as usize);
    assert_eq!(lines[0].text, "line 2");
    let last = &lines[lines.len() - 1].text;
    assert!(
        last.chars().count() <= INCIDENT_LOG_LINE_CHARS + 1 && last.ends_with('…'),
        "{last}"
    );
    assert!(!last.contains("a1B2c3D4"), "{last}");
}

#[tokio::test]
async fn without_a_run_before_the_current_one_is_read() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(LOG).query("previous", "true"),
        FakeResponse::kube_status(
            400,
            "BadRequest",
            "previous terminated container \"app\" in pod \"api-0\" not found",
        ),
    );
    server.on(RouteMatch::get(LOG), log("hello\n"));
    let IncidentLog::Read {
        previous, lines, ..
    } = read(&server, &request(true)).await
    else {
        panic!("the lines");
    };
    assert_eq!((previous, lines.len()), (false, 1));
    assert_eq!(server.requests().len(), 2);
}

#[tokio::test]
async fn a_log_that_cannot_be_read_says_why_without_the_server() {
    let refused = FakeApiServer::new();
    refused.on(
        RouteMatch::get(LOG),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    let IncidentLog::Failed { code, params } = read(&refused, &request(false)).await else {
        panic!("a refusal");
    };
    assert_eq!(code, Code::RbacForbidden);
    assert_eq!(
        params.get(param::RESOURCE).map(String::as_str),
        Some("pods/log")
    );

    // The status is said; the sentence names the Node.
    for status in [500, 422] {
        let failed = FakeApiServer::new();
        let message = "Get \"https://192.0.2.7:10250/containerLogs\": connect: connection refused";
        failed.on(
            RouteMatch::get(LOG),
            FakeResponse::kube_status(status, "InternalError", message),
        );
        assert_eq!(
            read(&failed, &request(false)).await,
            IncidentLog::Failed {
                code: Code::ReadFailed,
                params: Params::from([(param::STATUS.to_string(), status.to_string())]),
            }
        );
    }

    let gone = || TransportError::ConnectionLost {
        server: "https://api.prod.example.com:6443".to_string(),
        reason: "reset".to_string(),
    };
    let lost = FakeApiServer::new();
    lost.on(RouteMatch::get(LOG), FakeResponse::fail(gone()));
    let cut = FakeApiServer::new();
    cut.on(RouteMatch::get(LOG), log("starting\n").then_fail(gone()));
    for server in [lost, cut] {
        let answer = read(&server, &request(false)).await;
        assert_eq!(
            answer,
            IncidentLog::Failed {
                code: Code::WatchUnreachable,
                params: Params::new(),
            }
        );
    }

    let waits = FakeApiServer::new();
    let message = "container \"app\" in pod \"api-0\" is waiting to start: ContainerCreating";
    waits.on(
        RouteMatch::get(LOG),
        FakeResponse::kube_status(400, "BadRequest", message),
    );
    assert_eq!(
        read(&waits, &request(false)).await,
        IncidentLog::NotStarted {
            reason: Some("ContainerCreating".to_string())
        }
    );
}
