//! The detail view and the logs of the live host over an in-process fake cluster
//! (`FakeApiServer`, the real transport auth layer, the real I/O thread): the YAML of a
//! Pod without its `last-applied-configuration`, the YAML of a Secret read in metadata
//! form only, a full Secret body refused, a missing object named, a log stream cut then
//! resumed without duplicates, a 403 that names `get pods/log`, no previous container, the
//! YAML of the stores without any provider value, and the answers of a host that is not
//! connected.

use std::time::{Duration, Instant};

use kd_api::codes::param;
use kd_api::detail::{LogLine, LogState};
use kd_api::{Code, Command, Event, EventMessage, Generation, Kind, ObjectKey};
use kd_core::decode_meta::{METADATA_KIND, METADATA_OBJECT_MEDIA_TYPE};
use kd_core::live::TransportError;
use kd_core::live::fake::{FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::tests::{
    Fixture, STEP, dataset_pods, fake_server, pods_cluster, serve, serve_events, start_live,
    wait_live,
};
use crate::generation_of;
use crate::live::LiveHost;

/// A value that must never reach the UI.
const WITNESS: &str = "kd-witness-detail-secret";

fn name_of(pod: &Value) -> String {
    pod["metadata"]["name"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn namespace_of(pod: &Value) -> String {
    pod["metadata"]["namespace"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn pod_key(pod: &Value) -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, &namespace_of(pod), &name_of(pod))
}

fn send(host: &LiveHost, command: Command) {
    let generation: Generation = generation_of(&host.pods().load());
    host.send(generation, command).expect("command sent");
}

/// Reads events until `done` holds for the ones read so far.
fn read_until(host: &LiveHost, mut done: impl FnMut(&[EventMessage]) -> bool) -> Vec<EventMessage> {
    let events = host.events();
    let deadline = Instant::now() + STEP;
    let mut read = Vec::new();
    while Instant::now() < deadline {
        if let Some(message) = events.recv_timeout(Duration::from_millis(50)) {
            read.push(message);
            if done(&read) {
                return read;
            }
        }
    }
    panic!("timed out after {} events", read.len());
}

fn yaml_answer(host: &LiveHost, key: &ObjectKey) -> Event {
    host.events().drain();
    send(host, Command::RequestYaml { key: key.clone() });
    read_until(host, |events| {
        events.iter().any(|message| is_yaml(&message.body))
    })
    .into_iter()
    .map(|message| message.body)
    .find(is_yaml)
    .expect("a YAML answer")
}

fn is_yaml(event: &Event) -> bool {
    matches!(event, Event::YamlReady { .. } | Event::YamlFailed { .. })
}

fn states(events: &[EventMessage]) -> Vec<LogState> {
    events
        .iter()
        .filter_map(|message| match &message.body {
            Event::LogState { state, .. } => Some(state.clone()),
            _ => None,
        })
        .collect()
}

fn lines(events: &[EventMessage]) -> Vec<LogLine> {
    events
        .iter()
        .filter_map(|message| match &message.body {
            Event::LogLines { lines, .. } => Some(lines.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn ends_session(events: &[EventMessage]) -> bool {
    states(events).iter().any(|state| {
        matches!(
            state,
            LogState::Ended | LogState::Cut { .. } | LogState::Failed { .. }
        )
    })
}

fn start_logs(pod: &Value, previous: bool) -> Command {
    Command::StartLogs {
        pod: pod_key(pod),
        container: "app".to_string(),
        previous,
        follow: true,
    }
}

#[test]
fn yaml_and_logs_of_the_live_host_follow_the_plan() {
    let fixture = Fixture::new();
    let pods = dataset_pods(3);
    let server = pods_cluster("dev", &pods);
    let namespace = namespace_of(&pods[0]);
    let api = format!("/api/v1/namespaces/{namespace}");

    // The full Pod, with what the YAML tab never shows.
    let mut full_pod = pods[0].clone();
    full_pod["metadata"]["annotations"] = json!({
        "kubectl.kubernetes.io/last-applied-configuration": WITNESS,
    });
    full_pod["metadata"]["managedFields"] = json!([{"manager": "kubectl"}]);
    // A reference to a Secret key: the YAML shows the reference (never the value).
    full_pod["spec"]["containers"][0]["env"] = json!([{
        "name": "DB_PASSWORD",
        "valueFrom": {"secretKeyRef": {"name": "db-credentials", "key": "password"}},
    }]);
    server.always(
        RouteMatch::get(&format!("{api}/pods/{}", name_of(&pods[0]))),
        FakeResponse::json(200, &full_pod.to_string()),
    );
    // A Secret in metadata form, and one whose server answers with the full object.
    let partial = json!({
        "kind": METADATA_KIND,
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {
            "name": "db-credentials",
            "namespace": namespace,
            // `kubectl apply` keeps the whole Secret here, data included.
            "annotations": {
                "kubectl.kubernetes.io/last-applied-configuration": format!("{{\"data\":{{\"password\":\"{WITNESS}\"}}}}"),
            },
            "managedFields": [{"manager": "kubectl", "fieldsV1": {"f:data": {"f:password": {}}}}],
        },
    });
    server.always(
        RouteMatch::get(&format!("{api}/secrets/db-credentials")),
        FakeResponse::json(200, &partial.to_string()).content_type(METADATA_OBJECT_MEDIA_TYPE),
    );
    let full_secret = json!({
        "kind": "Secret",
        "apiVersion": "v1",
        "metadata": {"name": "full-secret", "namespace": namespace},
        "data": {"password": WITNESS},
    });
    server.always(
        RouteMatch::get(&format!("{api}/secrets/full-secret")),
        FakeResponse::json(200, &full_secret.to_string()),
    );
    // An object that is not there.
    server.always(
        RouteMatch::get(&format!("{api}/configmaps/no-such-map")),
        FakeResponse::kube_status(404, "NotFound", "configmaps \"no-such-map\" not found"),
    );
    // Logs of the first Pod: three lines, a cut, then a resume that repeats the second.
    let log_path = format!("{api}/pods/{}/log", name_of(&pods[0]));
    server.on(
        RouteMatch::get(&log_path).query("tailLines", "1000"),
        FakeResponse::status(200)
            .content_type("text/plain")
            .chunk("2026-11-14T08:00:04.100Z starting\n2026-11-14T08:00:05.200Z ready\n")
            .chunk("2026-11-14T08:00:05.200Z ready again\n")
            .then_fail(TransportError::BodyInterrupted),
    );
    server.on(
        RouteMatch::get(&log_path).query("sinceTime", "2026-11-14T08:00:05Z"),
        FakeResponse::status(200)
            .content_type("text/plain")
            .chunk("2026-11-14T08:00:05.200Z ready\n2026-11-14T08:00:05.200Z ready again\n")
            .chunk("2026-11-14T08:00:06Z \u{1b}[31mnew line\u{1b}[0m\n"),
    );
    // The second Pod: 403. The third: no previous container.
    server.always(
        RouteMatch::get(&format!("{api}/pods/{}/log", name_of(&pods[1]))),
        FakeResponse::kube_status(403, "Forbidden", "cannot get resource pods/log"),
    );
    server.always(
        RouteMatch::get(&format!("{api}/pods/{}/log", name_of(&pods[2]))).query("previous", "true"),
        FakeResponse::kube_status(
            400,
            "BadRequest",
            "previous terminated container \"app\" in pod not found",
        ),
    );

    let host = start_live(fixture.config(Some("token-context")), &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == pods.len());
    let mut seen: Vec<EventMessage> = Vec::new();

    // The summary comes from the engine state.
    host.events().drain();
    send(
        &host,
        Command::OpenDetail {
            key: pod_key(&pods[0]),
        },
    );
    let opened = read_until(&host, |events| {
        events
            .iter()
            .any(|message| matches!(message.body, Event::DetailUpdated { .. }))
    });
    seen.extend(opened);

    // YAML of the Pod: no annotation outside the allowlist, no managedFields.
    let Event::YamlReady {
        text,
        metadata_only,
        ..
    } = yaml_answer(&host, &pod_key(&pods[0]))
    else {
        panic!("the Pod YAML is ready");
    };
    assert!(!metadata_only);
    assert!(
        text.as_str()
            .starts_with("apiVersion: v1\nkind: Pod\nmetadata:\n")
    );
    assert!(text.as_str().contains("secretKeyRef"), "{}", text.as_str());
    assert!(!text.as_str().contains(WITNESS));
    assert!(!text.as_str().contains("managedFields"));
    let Event::YamlReady { text: again, .. } = yaml_answer(&host, &pod_key(&pods[0])) else {
        panic!("the Pod YAML is ready again");
    };
    assert_eq!(again, text, "the same object gives the same text");

    // YAML of a Secret: metadata only, one media type.
    let secret = ObjectKey::namespaced(Kind::Secret, &namespace, "db-credentials");
    let Event::YamlReady {
        text,
        metadata_only,
        ..
    } = yaml_answer(&host, &secret)
    else {
        panic!("the Secret YAML is ready");
    };
    assert!(metadata_only);
    assert!(
        text.as_str()
            .starts_with("apiVersion: v1\nkind: Secret\nmetadata:\n")
    );
    assert!(!text.as_str().contains(WITNESS));
    assert!(!text.as_str().contains("last-applied"));
    assert!(!text.as_str().contains("\ndata:"));
    assert!(!text.as_str().contains("managedFields"));
    let full = ObjectKey::namespaced(Kind::Secret, &namespace, "full-secret");
    let refused = yaml_answer(&host, &full);
    assert!(
        matches!(
            &refused,
            Event::YamlFailed {
                code: Code::WatchMetadataUnsupported,
                ..
            }
        ),
        "{refused:?}"
    );
    for request in server.requests() {
        if request.path.contains("/secrets/") {
            assert_eq!(request.accept(), Some(METADATA_OBJECT_MEDIA_TYPE));
        }
    }

    // An object that is not there is named.
    let missing = ObjectKey::namespaced(Kind::ConfigMap, &namespace, "no-such-map");
    let absent = yaml_answer(&host, &missing);
    assert!(
        matches!(
            &absent,
            Event::YamlFailed {
                code: Code::DetailNotFound,
                ..
            }
        ),
        "{absent:?}"
    );

    // Logs: a cut, then "Reprendre" from the time of the last line.
    host.events().drain();
    send(&host, start_logs(&pods[0], false));
    let first = read_until(&host, ends_session);
    assert_eq!(
        states(&first)[..2],
        [LogState::Connecting, LogState::Streaming]
    );
    let before: Vec<String> = lines(&first).into_iter().map(|line| line.text).collect();
    assert_eq!(before, ["starting", "ready", "ready again"]);
    assert!(matches!(
        states(&first).last(),
        Some(LogState::Cut {
            at: Some(_),
            code: Code::WatchError
        })
    ));
    send(&host, Command::ResumeLogs);
    let resumed = read_until(&host, ends_session);
    let after = lines(&resumed);
    let texts: Vec<&str> = after.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(texts, ["new line"], "no duplicate, no escape sequence");
    assert_eq!(after[0].seq, 4, "the numbering goes on");
    assert_eq!(states(&resumed).last(), Some(&LogState::Ended));
    seen.extend(first);
    seen.extend(resumed);

    // 403: the permission is named.
    host.events().drain();
    send(&host, start_logs(&pods[1], false));
    let forbidden = read_until(&host, ends_session);
    let Some(LogState::Failed { code, params }) = states(&forbidden).pop() else {
        panic!("a 403 fails");
    };
    assert_eq!(code, Code::RbacForbidden);
    assert_eq!(params.get(param::VERB).map(String::as_str), Some("get"));
    assert_eq!(
        params.get(param::RESOURCE).map(String::as_str),
        Some("pods/log")
    );

    // --previous without a previous instance.
    send(&host, start_logs(&pods[2], true));
    let previous = read_until(&host, ends_session);
    assert!(matches!(
        states(&previous).pop(),
        Some(LogState::Failed {
            code: Code::LogsNoPreviousContainer,
            ..
        })
    ));
    seen.extend(forbidden);
    seen.extend(previous);

    // The witness never reached the UI, in any event.
    let json = serde_json::to_string(&seen.iter().map(|message| &message.body).collect::<Vec<_>>())
        .unwrap_or_default();
    assert!(!json.is_empty() && !json.contains(WITNESS));
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    host.shutdown().expect("host stops");
}

#[test]
fn without_a_connection_yaml_and_logs_answer_offline() {
    let fixture = Fixture::new();
    let pods = dataset_pods(1);
    let server = pods_cluster("dev", &pods);
    // The exec plugin of the default context waits for an approval that never comes.
    let host = start_live(fixture.config(None), &server);
    assert!(host.wait_for(STEP, |status| status.connection.approval.is_some()));
    let key = pod_key(&pods[0]);
    let answer = yaml_answer(&host, &key);
    assert!(
        matches!(
            answer,
            Event::YamlFailed {
                code: Code::DetailOffline,
                ..
            }
        ),
        "{answer:?}"
    );
    send(&host, start_logs(&pods[0], false));
    let events = read_until(&host, ends_session);
    assert!(matches!(
        states(&events).pop(),
        Some(LogState::Failed {
            code: Code::DetailOffline,
            ..
        })
    ));
    assert!(
        server.requests().is_empty(),
        "nothing was asked of the cluster"
    );
    host.shutdown().expect("host stops");
}

/// Values a store provider holds that must never reach the UI.
const STORE_WITNESSES: [&str; 4] = [
    "kd-witness-fake-value",
    "kd-witness-fake-value-map",
    "kd-witness-webhook-header",
    "kd-witness-webhook-body",
];

#[test]
fn the_yaml_of_a_store_shows_no_provider_value() {
    let fixture = Fixture::new();
    let pods = dataset_pods(1);
    let server = fake_server("dev", true);
    serve(&server, "/api/v1/pods", "PodList", "v1", &pods);
    serve_events(&server, &[]);
    let eso = "/apis/external-secrets.io/v1";
    for (plural, list) in [
        ("externalsecrets", "ExternalSecretList"),
        ("secretstores", "SecretStoreList"),
        ("clustersecretstores", "ClusterSecretStoreList"),
    ] {
        serve(
            &server,
            &format!("{eso}/{plural}"),
            list,
            "external-secrets.io/v1",
            &[],
        );
    }
    let [value, value_map, header, body] = STORE_WITNESSES;
    let cluster_store = json!({
        "kind": "ClusterSecretStore",
        "apiVersion": "external-secrets.io/v1",
        "metadata": {"name": "fake"},
        "spec": {"provider": {"fake": {"data": [
            {"key": "db", "value": value},
            {"key": "map", "valueMap": {"password": value_map}},
        ]}}},
    });
    server.always(
        RouteMatch::get(&format!("{eso}/clustersecretstores/fake")),
        FakeResponse::json(200, &cluster_store.to_string()),
    );
    let namespace = namespace_of(&pods[0]);
    let store = json!({
        "kind": "SecretStore",
        "apiVersion": "external-secrets.io/v1",
        "metadata": {"name": "webhook", "namespace": namespace},
        "spec": {"provider": {"webhook": {
            "url": "https://hooks.example/secrets",
            "headers": {"Authorization": header},
            "body": format!("{{\"token\":\"{body}\"}}"),
        }}},
    });
    server.always(
        RouteMatch::get(&format!(
            "{eso}/namespaces/{namespace}/secretstores/webhook"
        )),
        FakeResponse::json(200, &store.to_string()),
    );

    let host = start_live(fixture.config(Some("token-context")), &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == pods.len());
    let keys = [
        ObjectKey::cluster(Kind::ClusterSecretStore, "fake"),
        ObjectKey::namespaced(Kind::SecretStore, &namespace, "webhook"),
    ];
    let mut answers = Vec::new();
    for key in &keys {
        let answer = yaml_answer(&host, key);
        let Event::YamlReady { text, .. } = &answer else {
            panic!("the store YAML is ready: {answer:?}");
        };
        assert!(
            text.as_str().contains("\"[redacted]\""),
            "{}",
            text.as_str()
        );
        for witness in STORE_WITNESSES {
            assert!(
                !text.as_str().contains(witness),
                "{witness}: {}",
                text.as_str()
            );
        }
        answers.push(answer);
    }
    // The fake provider of the cluster store keeps its shape: only the values go.
    let Event::YamlReady { text, .. } = &answers[0] else {
        panic!("the cluster store YAML is ready");
    };
    assert!(text.as_str().contains("kind: ClusterSecretStore"));
    assert!(text.as_str().contains("valueMap:"), "{}", text.as_str());
    let json = serde_json::to_string(&answers).unwrap_or_default();
    assert!(!json.is_empty());
    for witness in STORE_WITNESSES {
        assert!(!json.contains(witness), "{witness} reached an event");
    }
    host.shutdown().expect("host stops");
}
