//! The detail view and the logs of the live host over an in-process fake cluster
//! (`FakeApiServer`, the real transport auth layer, the real I/O thread): the YAML of a
//! Pod without its `last-applied-configuration`, the YAML of a Secret read in full
//! (`data` in base64, like kubectl), the metadata the host holds when the full read is
//! refused (no second GET, even when every GET of it is refused), a missing object
//! named, a log stream cut then resumed without duplicates, a 403 that names `get
//! pods/log`, no previous container, the YAML of the stores with their provider as the
//! server sent it (the tab only: the assistant's YAML redacts it), and the answers of a
//! host that is not connected.

use std::time::{Duration, Instant};

use kd_api::codes::param;
use kd_api::detail::{LogLine, LogState};
use kd_api::resources::ResourceId;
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

/// The value of the Secret read in full: in its YAML, in base64 only.
const SHOWN: &str = "kd-shown-detail-password";

fn base64_of(text: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(text.as_bytes())
}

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

/// The command that checks the refused reading of the logs of a Pod of `namespace`.
fn logs_check(namespace: &str) -> String {
    format!(
        "kubectl auth can-i get pods --namespace={namespace} --context=token-context \
         --subresource=log"
    )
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
        object: pod_key(pod),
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

    // Read by the detail that is open.
    serve(&server, &format!("{api}/events"), "EventList", "v1", &[]);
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
    // A Secret read in full: its data shows, in base64; what the tab never shows
    // (`last-applied`, which `kubectl apply` fills with the whole Secret, and
    // `managedFields`) does not.
    let last_applied = json!({
        "kubectl.kubernetes.io/last-applied-configuration": format!("{{\"data\":{{\"password\":\"{WITNESS}\"}}}}"),
    });
    let full_secret = json!({
        "kind": "Secret",
        "apiVersion": "v1",
        "metadata": {
            "name": "db-credentials",
            "namespace": namespace,
            "resourceVersion": "42",
            "annotations": last_applied,
            "managedFields": [{"manager": "kubectl", "fieldsV1": {"f:data": {"f:password": {}}}}],
        },
        "type": "Opaque",
        "data": {"password": base64_of(SHOWN)},
    });
    server.always(
        RouteMatch::get(&format!("{api}/secrets/db-credentials")).accept("application/json"),
        FakeResponse::json(200, &full_secret.to_string()),
    );
    // A Secret whose full read is refused, and whose metadata GET a careless server would
    // answer with its `data`: never asked (the tab shows what the host holds).
    server.always(
        RouteMatch::get(&format!("{api}/secrets/locked")).accept("application/json"),
        FakeResponse::kube_status(403, "Forbidden", "secrets \"locked\" is forbidden"),
    );
    let careless = json!({
        "kind": METADATA_KIND,
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {"name": "locked", "namespace": namespace, "annotations": last_applied},
        "data": {"password": base64_of(WITNESS)},
        "stringData": {"password": WITNESS},
    });
    server.always(
        RouteMatch::get(&format!("{api}/secrets/locked")).accept(METADATA_OBJECT_MEDIA_TYPE),
        FakeResponse::json(200, &careless.to_string()).content_type(METADATA_OBJECT_MEDIA_TYPE),
    );
    // A Secret that cannot be read by name at all (a real `get` refusal: every GET of
    // it answers 403, whatever its `Accept`).
    server.always(
        RouteMatch::get(&format!("{api}/secrets/hidden")),
        FakeResponse::kube_status(403, "Forbidden", "secrets \"hidden\" is forbidden"),
    );
    // Two objects the account may list and not read.
    let deployment = format!("/apis/apps/v1/namespaces/{namespace}/deployments/web");
    let unread = format!(
        "/api/v1/namespaces/{}/pods/{}",
        namespace_of(&pods[1]),
        name_of(&pods[1])
    );
    for path in [&deployment, &unread] {
        server.always(
            RouteMatch::get(path),
            FakeResponse::kube_status(403, "Forbidden", "is forbidden"),
        );
    }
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
    // Its Node turned it away: no container to read.
    server.always(
        RouteMatch::get(&format!("{api}/pods/{}/log", name_of(&pods[2]))),
        FakeResponse::kube_status(400, "BadRequest", "container \"app\" is not available"),
    );
    // Two objects the server fails to give.
    let down = format!("/apis/apps/v1/namespaces/{namespace}/deployments/down");
    for path in [
        &down,
        &format!(
            "/api/v1/namespaces/{}/pods/{}",
            namespace_of(&pods[2]),
            name_of(&pods[2])
        ),
    ] {
        server.always(
            RouteMatch::get(path),
            FakeResponse::kube_status(500, "InternalError", "etcd is gone"),
        );
    }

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

    // YAML of a Secret: one full GET, `data` in base64 like kubectl.
    let secret = ObjectKey::namespaced(Kind::Secret, &namespace, "db-credentials");
    let Event::YamlReady {
        text,
        metadata_only,
        ..
    } = yaml_answer(&host, &secret)
    else {
        panic!("the Secret YAML is ready");
    };
    assert!(!metadata_only);
    assert!(
        text.as_str()
            .starts_with("apiVersion: v1\nkind: Secret\nmetadata:\n"),
        "{}",
        text.as_str()
    );
    assert!(
        text.as_str()
            .contains(&format!("data:\n  password: {}\n", base64_of(SHOWN))),
        "{}",
        text.as_str()
    );
    assert!(!text.as_str().contains(SHOWN), "never decoded");
    assert!(!text.as_str().contains(WITNESS));
    assert!(!text.as_str().contains("last-applied"));
    assert!(!text.as_str().contains("managedFields"));
    let secret_path = format!("{api}/secrets/db-credentials");
    let reads = server.requests_to(&secret_path);
    assert_eq!(reads.len(), 1, "one full GET");
    assert_eq!(reads[0].accept(), Some("application/json"));
    // Its full read refused: the metadata the host holds (here, the host does not watch
    // the Secrets of this namespace: its name and namespace), no second GET, so never
    // what a careless metadata body holds.
    let locked = ObjectKey::namespaced(Kind::Secret, &namespace, "locked");
    let Event::YamlReady {
        text,
        metadata_only,
        ..
    } = yaml_answer(&host, &locked)
    else {
        panic!("the metadata of the locked Secret is ready");
    };
    assert!(metadata_only);
    assert_eq!(
        text.as_str(),
        format!(
            "apiVersion: v1\nkind: Secret\nmetadata:\n  name: locked\n  namespace: {namespace}\n"
        )
    );
    let accepts: Vec<Option<String>> = server
        .requests_to(&format!("{api}/secrets/locked"))
        .iter()
        .map(|request| request.accept().map(str::to_string))
        .collect();
    assert_eq!(accepts, [Some("application/json".to_string())], "one GET");
    // Every GET of it refused, as RBAC does for an account that may not `get secrets`:
    // the metadata all the same, with the note (`metadata_only`), after one GET.
    let hidden = ObjectKey::namespaced(Kind::Secret, &namespace, "hidden");
    let Event::YamlReady {
        text,
        metadata_only,
        ..
    } = yaml_answer(&host, &hidden)
    else {
        panic!("the metadata of the hidden Secret is ready");
    };
    assert!(metadata_only);
    assert_eq!(
        text.as_str(),
        format!(
            "apiVersion: v1\nkind: Secret\nmetadata:\n  name: hidden\n  namespace: {namespace}\n"
        )
    );
    let reads = server.requests_to(&format!("{api}/secrets/hidden"));
    assert_eq!(reads.len(), 1, "one GET");
    assert_eq!(reads[0].accept(), Some("application/json"));
    // Never a collection of Secrets.
    for request in server.requests() {
        assert!(
            !request.path.ends_with("/secrets") && !request.path.ends_with("/secrets/"),
            "{}",
            request.path
        );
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

    // A refused one: the command that checks the right, on this context.
    let web = ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("apps", "deployments")),
        &namespace,
        "web",
    );
    for (key, plural) in [(pod_key(&pods[1]), "pods"), (web, "deployments.apps")] {
        let Event::YamlFailed { code, params, .. } = yaml_answer(&host, &key) else {
            panic!("a 403 fails");
        };
        assert_eq!(code, Code::RbacForbidden);
        let check = format!(
            "kubectl auth can-i get {plural} --namespace={} --context=token-context",
            key.namespace.as_deref().unwrap_or_default()
        );
        assert_eq!(params.get(param::COMMAND), Some(&check));
    }

    // One that failed: read once, so its name and the status, and no watch.
    let down = ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("apps", "deployments")),
        &namespace,
        "down",
    );
    for (key, kind) in [(pod_key(&pods[2]), "Pod"), (down, "Deployment")] {
        let Event::YamlFailed { code, params, .. } = yaml_answer(&host, &key) else {
            panic!("a 500 fails");
        };
        assert_eq!(code, Code::ReadFailed);
        let said = [param::KIND, param::NAMESPACE, param::NAME, param::STATUS]
            .map(|name| params.get(name).map(String::as_str));
        let namespace = key.namespace.as_deref();
        assert_eq!(
            said,
            [Some(kind), namespace, Some(key.name.as_str()), Some("500")]
        );
    }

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
            code: Code::ReadFailed,
            ..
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
    // The command checks this permission: `pods/log` would be a Pod named "log".
    let check = logs_check(&namespace_of(&pods[1]));
    assert_eq!(params.get(param::COMMAND), Some(&check));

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

    // The current run of a Pod that its Node turned away: what the kubelet answered.
    host.events().drain();
    send(&host, start_logs(&pods[2], false));
    let away = read_until(&host, ends_session);
    let Some(LogState::Failed { code, params }) = states(&away).pop() else {
        panic!("a 400 fails");
    };
    assert_eq!(code, Code::ReadFailed);
    let said = [param::STATUS, param::MESSAGE].map(|name| params.get(name).map(String::as_str));
    let sentence = "container \"app\" is not available";
    assert_eq!(said, [Some("400"), Some(sentence)]);
    // "Réessayer" reads them again.
    send(&host, Command::ResumeLogs);
    let again = read_until(&host, ends_session);
    assert!(matches!(
        states(&again).as_slice(),
        [LogState::Connecting, LogState::Failed { .. }]
    ));
    seen.extend(away);
    seen.extend(again);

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
    for command in [start_logs(&pods[0], false), workload_logs("api")] {
        send(&host, command);
        let events = read_until(&host, ends_session);
        assert!(matches!(
            states(&events).pop(),
            Some(LogState::Failed {
                code: Code::DetailOffline,
                ..
            })
        ));
    }
    assert!(
        server.requests().is_empty(),
        "nothing was asked of the cluster"
    );
    host.shutdown().expect("host stops");
}

/// The watches bring the Warning Events only: the detail of a Pod reads all of its Events, and
/// says when it cannot.
#[test]
fn the_detail_of_a_pod_has_every_event_of_it() {
    use kd_api::detail::EventsRead;

    let fixture = Fixture::new();
    let pods = [api_pod("one", 1), api_pod("two", 2)];
    let server = pods_cluster("dev", &pods);
    let of = |pod: &Value| {
        let uid = pod["metadata"]["uid"].as_str().unwrap_or_default();
        RouteMatch::get("/api/v1/namespaces/shop/events")
            .query("fieldSelector", &format!("involvedObject.uid={uid}"))
    };
    let normal = |name: &str, reason: &str, time: &str| {
        json!({"metadata": {"name": name, "namespace": "shop"}, "type": "Normal",
            "reason": reason, "message": "ok", "count": 1, "lastTimestamp": time})
    };
    let events = [
        normal("one.1", "Scheduled", "2026-12-24T09:00:01Z"),
        normal("one.2", "Started", "2026-12-24T09:00:04Z"),
    ];
    server.always(
        of(&pods[0]),
        FakeResponse::json(200, &super::tests::list_body("EventList", "v1", &events)),
    );
    server.always(
        of(&pods[1]),
        FakeResponse::kube_status(500, "InternalError", "etcd is gone"),
    );
    let host = start_live(fixture.config(Some("token-context")), &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == pods.len());

    // The view whose Events were read, and their reasons.
    let read = |pod: &Value| {
        let key = pod_key(pod);
        send(&host, Command::OpenDetail { key: key.clone() });
        let mut shown = None;
        read_until(&host, |messages| {
            if let Some(Event::DetailUpdated { detail }) = messages.last().map(|last| &last.body)
                && detail.key == key
                && detail.events_read != EventsRead::NotYet
            {
                let reasons: Vec<Option<String>> = (detail.events.iter())
                    .map(|event| event.reason.clone())
                    .collect();
                shown = Some((detail.events_read, reasons));
            }
            shown.is_some()
        });
        shown.expect("a view")
    };
    let reasons = ["Started", "Scheduled"].map(|reason| Some(reason.to_string()));
    assert_eq!(read(&pods[0]), (EventsRead::Done, reasons.to_vec()));
    let failed = EventsRead::Failed {
        code: Code::ReadFailed,
    };
    assert_eq!(read(&pods[1]), (failed, Vec::new()));
    host.shutdown().expect("host stops");
}

/// The kubelet writes the name of its Node as the uid of the object of its Events, the
/// controllers write the uid: one request brings both.
#[test]
fn the_detail_of_a_node_has_the_events_of_its_kubelet_too() {
    const UID: &str = "0b7c1d4e-0000-4000-8000-0000000000b1";
    let fixture = Fixture::new();
    let server = pods_cluster("dev", &[]);
    let node = json!({"apiVersion": "v1", "kind": "Node", "spec": {},
        "metadata": {"name": "worker-1", "uid": UID, "resourceVersion": "12",
            "creationTimestamp": "2026-12-01T08:00:00Z"}});
    server.always(
        RouteMatch::get("/api/v1/nodes/worker-1"),
        FakeResponse::json(200, &node.to_string()),
    );
    let event = |name: &str, uid: &str, reason: &str, time: &str| {
        json!({"metadata": {"name": name, "namespace": "default"}, "type": "Normal",
            "involvedObject": {"kind": "Node", "name": "worker-1", "uid": uid},
            "reason": reason, "message": "ok", "count": 1, "lastTimestamp": time})
    };
    let events = [
        event("worker-1.1", "worker-1", "Rebooted", "2026-12-24T09:00:04Z"),
        event("worker-1.2", UID, "RegisteredNode", "2026-12-24T09:00:01Z"),
    ];
    let selector = "involvedObject.kind=Node,involvedObject.name=worker-1";
    server.always(
        RouteMatch::get("/api/v1/events").query("fieldSelector", selector),
        FakeResponse::json(200, &super::tests::list_body("EventList", "v1", &events)),
    );
    let host = start_live(fixture.config(Some("token-context")), &server);
    let kinds = host.kinds();
    let nodes = kd_api::deletion::nodes();
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && kinds.load().get(nodes).is_some()
    });
    let key = ObjectKey::cluster(Kind::Resource(nodes), "worker-1");
    send(&host, Command::OpenDetail { key: key.clone() });
    let mut reasons = Vec::new();
    read_until(&host, |messages| {
        if let Some(Event::DetailUpdated { detail }) = messages.last().map(|last| &last.body)
            && detail.key == key
            && detail.events_read != kd_api::detail::EventsRead::NotYet
        {
            reasons = (detail.events.iter())
                .filter_map(|event| event.reason.clone())
                .collect();
            return true;
        }
        false
    });
    assert_eq!(reasons, ["Rebooted", "RegisteredNode"]);
    let about = |request: &kd_core::live::fake::RecordedRequest| {
        let selector = request.query_value("fieldSelector").unwrap_or_default();
        selector.starts_with("involvedObject.uid") || selector.contains("name=")
    };
    let asked = server.requests_to("/api/v1/events");
    assert_eq!(asked.iter().filter(|request| about(request)).count(), 1);
    host.shutdown().expect("host stops");
}

/// A Pod of the Deployment `api` of `shop`, whose container `app` runs.
fn api_pod(suffix: &str, number: u64) -> Value {
    json!({
        "metadata": {
            "name": format!("api-7d9f-{suffix}"), "namespace": "shop",
            "uid": format!("00000000-0000-4000-8000-{number:012}"),
            "resourceVersion": (100 + number).to_string(),
            "creationTimestamp": "2026-12-24T09:00:00Z",
            "labels": {"pod-template-hash": "7d9f"},
            "ownerReferences": [{
                "apiVersion": "apps/v1", "kind": "ReplicaSet", "name": "api-7d9f",
                "uid": "11111111-1111-4111-8111-111111111111", "controller": true,
            }],
        },
        "spec": {"containers": [{"name": "app"}]},
        "status": {"phase": "Running", "containerStatuses": [
            {"name": "app", "ready": true, "restartCount": 0, "state": {"running": {}}},
        ]},
    })
}

fn deployment(name: &str) -> ObjectKey {
    let kind = Kind::Resource(kd_api::resources::ResourceId::of("apps", "deployments"));
    ObjectKey::namespaced(kind, "shop", name)
}

fn workload_logs(name: &str) -> Command {
    Command::StartLogs {
        object: deployment(name),
        container: "app".to_string(),
        previous: false,
        follow: true,
    }
}

/// The last counts of the Pods read.
fn log_pods(events: &[EventMessage]) -> Option<kd_api::LogPods> {
    events.iter().rev().find_map(|message| match &message.body {
        Event::LogPods { pods, .. } => Some(pods.clone()),
        _ => None,
    })
}

#[test]
fn the_logs_of_a_deployment_are_those_of_its_pods_through_a_rollout() {
    let fixture = Fixture::new();
    let server = fake_server("dev", false);
    let (first, second, third) = (
        api_pod("aaaaa", 1),
        api_pod("bbbbb", 2),
        api_pod("ccccc", 3),
    );
    // A rollout: a new Pod comes, then an old one goes.
    server.on(
        RouteMatch::get("/api/v1/pods").query("watch", "true"),
        FakeResponse::watch()
            .event_after(Duration::from_millis(1_500), "ADDED", &third.to_string())
            .event_after(Duration::from_millis(500), "DELETED", &first.to_string())
            .then_hang(),
    );
    let mut other = api_pod("other", 4);
    other["metadata"]["name"] = json!("worker-58c4-zzzzz");
    other["metadata"]["labels"]["pod-template-hash"] = json!("58c4");
    other["metadata"]["ownerReferences"][0]["name"] = json!("worker-58c4");
    let pods = [first.clone(), second.clone(), other.clone()];
    serve(&server, "/api/v1/pods", "PodList", "v1", &pods);
    serve_events(&server, &[]);
    let log_path = |pod: &Value| format!("/api/v1/namespaces/shop/pods/{}/log", name_of(pod));
    for (pod, second) in [(&first, 1), (&second, 2), (&third, 3)] {
        server.always(
            RouteMatch::get(&log_path(pod)).query("container", "app"),
            FakeResponse::status(200)
                .content_type("text/plain")
                .chunk(format!(
                    "2026-12-24T09:00:0{second}Z from {}\n",
                    name_of(pod)
                ))
                .then_hang(),
        );
    }
    server.always(
        RouteMatch::get(&log_path(&other)),
        FakeResponse::kube_status(403, "Forbidden", "cannot get resource pods/log"),
    );

    let host = start_live(fixture.config(Some("token-context")), &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == pods.len());
    host.events().drain();
    send(&host, workload_logs("api"));
    let events = read_until(&host, |events| {
        lines(events).len() == 3
            && log_pods(events)
                .and_then(|pods| pods.change)
                .is_some_and(|change| !change.left.is_empty())
    });
    // Each line names its Pod.
    for line in lines(&events) {
        assert_eq!(line.text, format!("from {}", line.pod.unwrap_or_default()));
    }
    assert_eq!(states(&events).last(), Some(&LogState::Streaming));
    let counts = log_pods(&events).expect("the Pods read");
    assert_eq!((counts.total, counts.read, counts.over_limit), (2, 2, 0));
    let change = counts.change.expect("a Pod came and one went");
    assert_eq!(change.joined, [name_of(&third)]);
    assert_eq!(change.left, [name_of(&first)]);
    // One request per Pod, none to find them, none for the Pods of another Deployment.
    for pod in [&first, &second, &third] {
        assert_eq!(server.requests_to(&log_path(pod)).len(), 1);
    }
    assert!(server.requests_to(&log_path(&other)).is_empty());

    // The account may not read the logs: said with the permission.
    host.events().drain();
    send(&host, workload_logs("worker"));
    let refused = read_until(&host, ends_session);
    let Some(LogState::Failed { code, params }) = states(&refused).pop() else {
        panic!("a 403 fails");
    };
    assert_eq!(code, Code::RbacForbidden);
    assert_eq!(
        params.get(param::RESOURCE).map(String::as_str),
        Some("pods/log")
    );
    assert_eq!(params.get(param::COMMAND), Some(&logs_check("shop")));

    // A workload without a Pod.
    host.events().drain();
    send(&host, workload_logs("asleep"));
    read_until(&host, |events| {
        states(events).last() == Some(&LogState::NoPod)
    });
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    host.shutdown().expect("host stops");
}

/// Values a store provider holds: the YAML tab shows them as served (the assistant's
/// YAML never does: `kd_core::yaml::object_yaml`).
const STORE_WITNESSES: [&str; 4] = [
    "kd-witness-fake-value",
    "kd-witness-fake-value-map",
    "kd-witness-webhook-header",
    "kd-witness-webhook-body",
];

#[test]
fn the_yaml_of_a_store_shows_its_provider_as_served() {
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
        assert!(!text.as_str().contains("[redacted]"), "{}", text.as_str());
        answers.push(answer);
    }
    let text_of = |answer: &Event| match answer {
        Event::YamlReady { text, .. } => text.as_str().to_string(),
        _ => String::new(),
    };
    let cluster_store = text_of(&answers[0]);
    assert!(cluster_store.contains("kind: ClusterSecretStore"));
    assert!(cluster_store.contains("valueMap:"), "{cluster_store}");
    assert!(cluster_store.contains(value), "{cluster_store}");
    assert!(cluster_store.contains(value_map), "{cluster_store}");
    let store = text_of(&answers[1]);
    assert!(store.contains(header), "{store}");
    assert!(store.contains(body), "{store}");
    // Never in the `Debug` of the event (a length).
    for answer in &answers {
        let debug = format!("{answer:?}");
        for witness in STORE_WITNESSES {
            assert!(!debug.contains(witness), "{witness}: {debug}");
        }
    }
    host.shutdown().expect("host stops");
}
