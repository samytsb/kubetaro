//! The incident report over the in-process fake cluster: one `GET` of the log of the container
//! that fails and nothing else, no token of it in an event nor in the log of the app, and no
//! code of the report near a value of a Secret.

use std::path::Path;
use std::time::Duration;

use http::Method;
use kd_api::incident::{IncidentFacts, IncidentLog, IncidentObject, IncidentRequest};
use kd_api::{Code, Command, Event, EventMessage, Kind, ObjectKey};
use kd_core::live::fake::{FakeResponse, RouteMatch};
use serde_json::json;

use super::protected_tests::{CONTEXT, capture_turn, next_matching, send};
use super::tests::{Fixture, dataset_pods, pods_cluster, start_live, wait_live};
use crate::live::LiveHost;

const LOG: &str = "/api/v1/namespaces/shop/pods/api/log";

/// The answer whose log is not being read any more.
fn settled(host: &LiveHost, seen: &mut Vec<EventMessage>) -> IncidentFacts {
    let event = next_matching(
        host,
        seen,
        |event| matches!(event, Event::IncidentUpdated { facts } if facts.log != IncidentLog::Reading),
    );
    match event {
        Event::IncidentUpdated { facts } => *facts,
        other => panic!("{other:?}"),
    }
}

fn ask(id: u64) -> Command {
    Command::Incident {
        request: IncidentRequest::Ask {
            id,
            objects: vec![IncidentObject {
                key: ObjectKey::namespaced(Kind::Pod, "shop", "api"),
                kind: "Pod".to_string(),
            }],
            since: None,
            until: None,
        },
    }
}

#[test]
fn opening_the_report_reads_one_log_and_hides_its_secrets() {
    // Not while another test counts the log lines of its requests.
    let _turn = capture_turn();
    let mut pods = dataset_pods(1);
    pods[0]["metadata"]["namespace"] = json!("shop");
    pods[0]["metadata"]["name"] = json!("api");
    let name = pods[0]["spec"]["containers"][0]["name"].clone();
    pods[0]["status"]["phase"] = json!("Running");
    pods[0]["status"]["containerStatuses"] = json!([{
        "name": name, "ready": false, "restartCount": 4,
        "state": {"waiting": {"reason": "CrashLoopBackOff"}},
        "lastState": {"terminated": {"exitCode": 137, "reason": "OOMKilled"}},
    }]);
    let server = pods_cluster("jane", &pods);
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let text =
        format!("2026-11-13T18:43:00Z cloned with {token}\n2026-11-13T18:43:01Z out of memory\n");
    let route = || {
        RouteMatch::get(LOG)
            .query("previous", "true")
            .query("tailLines", "201")
    };
    // Longer than a tick of the engine: the first answer does not wait for it.
    let lines = FakeResponse::status(200)
        .content_type("text/plain")
        .chunk(text)
        .delay(Duration::from_millis(400));
    server.on(route(), lines);
    let refusal = FakeResponse::kube_status(403, "Forbidden", "no");
    server.always(route(), refusal);
    let fixture = Fixture::new();
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && status.object_count(Kind::Pod) == 1
    });
    assert!(server.requests_to(LOG).is_empty());

    let mut seen = Vec::new();
    send(&host, ask(1));
    let facts = settled(&host, &mut seen);
    let IncidentLog::Read {
        previous, lines, ..
    } = &facts.log
    else {
        panic!("{facts:?}");
    };
    let read: Vec<_> = lines
        .iter()
        .map(|line| (&*line.text, line.hidden))
        .collect();
    assert_eq!(read, [("cloned with [REDACTED]", 1), ("out of memory", 0)]);
    assert!(previous);
    assert!(seen.iter().any(|message| {
        matches!(&message.body, Event::IncidentUpdated { facts } if facts.log == IncidentLog::Reading)
    }));
    for message in &seen {
        let event = serde_json::to_string(&message.body).expect("an event");
        assert!(!event.contains(&token), "{event}");
    }

    // The account may not read it: which right misses, and no server.
    send(&host, ask(2));
    let facts = settled(&host, &mut Vec::new());
    assert!(
        matches!(
            &facts.log,
            IncidentLog::Failed {
                code: Code::RbacForbidden,
                ..
            }
        ),
        "{facts:?}"
    );
    send(
        &host,
        Command::Incident {
            request: IncidentRequest::Leave,
        },
    );
    let logs = server.requests_to(LOG);
    assert_eq!(logs.len(), 2);
    assert!(logs.iter().all(|sent| sent.method == Method::GET));
}

/// No code of the report names a type or a function that holds the values of a Secret, its
/// YAML or the content of a Helm release: whatever a part of the report is, it cannot carry
/// one. What it is made of is under the same test of the assistant (the state, the engine).
#[test]
fn no_report_code_names_a_secret_value_path() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the folder of the crates");
    for file in [
        "api/src/incident.rs",
        "core/src/incident/mod.rs",
        "shell/src/incident.rs",
        "shell/src/incident_host.rs",
        "shell/src/live_runtime/incident_io.rs",
        "catalog/src/incident.rs",
        "ui-dioxus/src/incident.rs",
        "ui-dioxus/src/incident/parts.rs",
        "ui-dioxus/src/ui/incident.rs",
    ] {
        let source = std::fs::read_to_string(crates.join(file)).expect(file);
        for needle in [
            "secret_values",
            "SecretValue",
            "RevealedValue",
            "read_secret",
            "yaml_tab",
            "object_yaml",
            "YamlText",
            "YamlReady",
            "EditBase",
            "ReleaseContent",
            "ReleaseShown",
            "read_content",
            "helm_content",
            "pod_files",
            "terminal",
        ] {
            assert!(!source.contains(needle), "{file} names {needle}");
        }
    }
}
