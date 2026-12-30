//! "Afficher les valeurs" of the live host over an in-process fake cluster
//! (`FakeApiServer`, the real auth layer, the real I/O thread): no popup; refused
//! outside the open detail; one full GET (`Accept: application/json`) per show, a
//! second click while reading sends nothing; every key decoded and sorted, a value that
//! is not UTF-8 as labelled base64, an empty Secret; a 403 with the
//! `kubectl auth can-i get secrets` command; "Masquer" and leaving the detail hide the
//! values; the YAML tab of a Secret in full (base64), on a 403 the metadata the host
//! holds, without a second GET; no witness in the `Debug` of an event, a log line or
//! the store.

use std::sync::atomic::Ordering;
use std::time::Duration;

use kd_api::codes::param;
use kd_api::secret_values::{HideReason, RevealedEncoding};
use kd_api::{Code, Command, Event, EventMessage, Kind, ObjectKey};
use kd_core::decode_meta::{METADATA_KIND, METADATA_OBJECT_MEDIA_TYPE};
use kd_core::live::fake::{FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{
    CAPTURING, CONTEXT, base64, capture_turn, captured_logs, next_matching, send,
};
use super::tests::{Fixture, dataset_pods, pods_cluster, start_live, wait_live};

/// The values of `db`: shown in `SecretValuesShown`, nowhere else.
const PASSWORD: &str = "kd-witness-shown-password";
const OTHER: &str = "kd-witness-shown-other";

/// What the values never are: `last-applied-configuration` and `managedFields`.
const NEVER: &str = "kd-witness-last-applied";

fn secret_body(namespace: &str, name: &str, data: Value) -> String {
    json!({
        "kind": "Secret",
        "apiVersion": "v1",
        "metadata": {
            "name": name,
            "namespace": namespace,
            "resourceVersion": "42",
            "annotations": {
                "kubectl.kubernetes.io/last-applied-configuration": NEVER,
            },
            "managedFields": [{"manager": "kubectl", "fieldsV1": {"f:data": {"f:password": {}}}}],
        },
        "type": "Opaque",
        "data": data,
    })
    .to_string()
}

fn is_values_answer(event: &Event) -> bool {
    matches!(
        event,
        Event::SecretValuesShown { .. }
            | Event::SecretValuesFailed { .. }
            | Event::SecretValuesHidden { .. }
            | Event::ConfirmationRequired { .. }
    )
}

fn show(host: &crate::live::LiveHost, secret: &ObjectKey) {
    send(
        host,
        Command::ShowSecretValues {
            secret: secret.clone(),
        },
    );
}

#[test]
fn show_values_of_the_live_host_follow_the_plan() {
    let _turn = capture_turn();
    let logs = captured_logs();
    CAPTURING.store(true, Ordering::SeqCst);
    let fixture = Fixture::new();
    let pods = dataset_pods(1);
    let namespace = pods[0]["metadata"]["namespace"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let server = pods_cluster("jane", &pods);
    let api = format!("/api/v1/namespaces/{namespace}/secrets");
    let json_type = "application/json";
    server.always(
        RouteMatch::get(&format!("{api}/db")).accept(json_type),
        FakeResponse::json(
            200,
            &secret_body(
                &namespace,
                "db",
                json!({
                    "password": base64(PASSWORD.as_bytes()),
                    "other": base64(OTHER.as_bytes()),
                }),
            ),
        )
        // Slow enough for a second click while it is read.
        .delay(Duration::from_millis(300)),
    );
    server.always(
        RouteMatch::get(&format!("{api}/locked")).accept(json_type),
        FakeResponse::kube_status(403, "Forbidden", "secrets \"locked\" is forbidden"),
    );
    // A careless metadata answer with `data`: the detail reads it, and keeps none of it.
    let careless = json!({
        "kind": METADATA_KIND,
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {"name": "locked", "namespace": namespace},
        "data": {"password": base64(PASSWORD.as_bytes())},
    });
    server.always(
        RouteMatch::get(&format!("{api}/locked")).accept(METADATA_OBJECT_MEDIA_TYPE),
        FakeResponse::json(200, &careless.to_string()).content_type(METADATA_OBJECT_MEDIA_TYPE),
    );
    server.always(
        RouteMatch::get(&format!("{api}/binary")).accept(json_type),
        FakeResponse::json(
            200,
            &secret_body(
                &namespace,
                "binary",
                json!({"cert": base64(&[0xde, 0xad, 0xbe, 0xef])}),
            ),
        ),
    );
    server.always(
        RouteMatch::get(&format!("{api}/empty")).accept(json_type),
        FakeResponse::json(200, &secret_body(&namespace, "empty", Value::Null)),
    );

    for name in ["db", "binary", "empty"] {
        let metadata = json!({
            "kind": METADATA_KIND,
            "apiVersion": "meta.k8s.io/v1",
            "metadata": {"name": name, "namespace": namespace, "resourceVersion": "42"},
        });
        server.always(
            RouteMatch::get(&format!("{api}/{name}")).accept(METADATA_OBJECT_MEDIA_TYPE),
            FakeResponse::json(200, &metadata.to_string()).content_type(METADATA_OBJECT_MEDIA_TYPE),
        );
    }

    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == pods.len() && status.connection.identity.is_confirmed()
    });
    let mut seen: Vec<EventMessage> = Vec::new();
    // The full GETs of a Secret; any other one asks for its metadata alone.
    let secret_reads = |name: &str| {
        let (full, others): (Vec<_>, Vec<_>) = (server.requests_to(&format!("{api}/{name}")))
            .into_iter()
            .partition(|request| request.accept() == Some(json_type));
        for request in others {
            assert_eq!(request.accept(), Some(METADATA_OBJECT_MEDIA_TYPE), "{name}");
        }
        full
    };

    // 1. Not the open detail: refused, nothing read.
    let db = ObjectKey::namespaced(Kind::Secret, &namespace, "db");
    show(&host, &db);
    let refused = next_matching(&host, &mut seen, is_values_answer);
    assert!(
        matches!(
            &refused,
            Event::SecretValuesFailed {
                code: Code::ProtectedInvalidTarget,
                ..
            }
        ),
        "{refused:?}"
    );
    assert!(secret_reads("db").is_empty());

    // 2. Opening the detail reads no value; a show is one full GET, even clicked twice.
    send(&host, Command::OpenDetail { key: db.clone() });
    show(&host, &db);
    show(&host, &db);
    let shown = next_matching(&host, &mut seen, is_values_answer);
    let Event::SecretValuesShown {
        secret,
        resource_version,
        values,
    } = &shown
    else {
        panic!("{shown:?}");
    };
    assert_eq!(secret, &db);
    assert_eq!(resource_version.as_deref(), Some("42"));
    let keys: Vec<&str> = values.iter().map(|value| value.key.as_str()).collect();
    assert_eq!(keys, ["other", "password"]);
    assert_eq!(values[0].value.expose(), OTHER);
    assert_eq!(values[1].value.expose(), PASSWORD);
    assert!(
        values
            .iter()
            .all(|value| value.value.encoding() == RevealedEncoding::Text)
    );
    assert_eq!(secret_reads("db").len(), 1, "one GET for two clicks");

    // 3. "Masquer".
    send(&host, Command::HideSecretValues);
    let hidden = next_matching(&host, &mut seen, is_values_answer);
    assert!(
        matches!(
            hidden,
            Event::SecretValuesHidden {
                reason: HideReason::Asked,
                ..
            }
        ),
        "{hidden:?}"
    );

    // 4. 403: the can-i command and the user.
    let locked = ObjectKey::namespaced(Kind::Secret, &namespace, "locked");
    send(
        &host,
        Command::OpenDetail {
            key: locked.clone(),
        },
    );
    show(&host, &locked);
    let failed = next_matching(&host, &mut seen, is_values_answer);
    let Event::SecretValuesFailed { code, params, .. } = &failed else {
        panic!("{failed:?}");
    };
    assert_eq!(*code, Code::RevealForbidden);
    assert_eq!(
        params.get(param::COMMAND).map(String::as_str),
        Some(
            format!("kubectl auth can-i get secrets --namespace={namespace} --context={CONTEXT}")
                .as_str()
        )
    );
    assert_eq!(params.get(param::USER).map(String::as_str), Some("jane"));

    // 5. A value that is not UTF-8, and a Secret without data.
    let binary = ObjectKey::namespaced(Kind::Secret, &namespace, "binary");
    send(
        &host,
        Command::OpenDetail {
            key: binary.clone(),
        },
    );
    show(&host, &binary);
    let shown = next_matching(&host, &mut seen, is_values_answer);
    let Event::SecretValuesShown { values, .. } = &shown else {
        panic!("{shown:?}");
    };
    assert_eq!(values.len(), 1);
    assert_eq!(values[0].key, "cert");
    assert_eq!(values[0].value.encoding(), RevealedEncoding::Base64);
    assert_eq!(values[0].value.expose(), base64(&[0xde, 0xad, 0xbe, 0xef]));
    let empty = ObjectKey::namespaced(Kind::Secret, &namespace, "empty");
    send(&host, Command::OpenDetail { key: empty.clone() });
    // Leaving `binary` hides its values first.
    let navigated = next_matching(&host, &mut seen, is_values_answer);
    assert!(
        matches!(
            &navigated,
            Event::SecretValuesHidden {
                secret,
                reason: HideReason::Navigation,
            } if *secret == binary
        ),
        "{navigated:?}"
    );
    show(&host, &empty);
    let shown = next_matching(&host, &mut seen, is_values_answer);
    assert!(
        matches!(&shown, Event::SecretValuesShown { values, .. } if values.is_empty()),
        "{shown:?}"
    );

    // 6. Closing the detail while shown.
    send(&host, Command::CloseDetail);
    let closed = next_matching(&host, &mut seen, is_values_answer);
    assert!(
        matches!(
            closed,
            Event::SecretValuesHidden {
                reason: HideReason::Navigation,
                ..
            }
        ),
        "{closed:?}"
    );

    // 7. The YAML tab: `db` in full (base64, never decoded), `locked` from the metadata
    // the host holds.
    send(&host, Command::OpenDetail { key: db.clone() });
    send(&host, Command::RequestYaml { key: db.clone() });
    let yaml = next_matching(&host, &mut seen, |event| {
        matches!(event, Event::YamlReady { .. } | Event::YamlFailed { .. })
    });
    let Event::YamlReady {
        text,
        metadata_only,
        ..
    } = &yaml
    else {
        panic!("{yaml:?}");
    };
    assert!(!metadata_only);
    assert!(
        text.as_str()
            .contains(&format!("password: {}\n", base64(PASSWORD.as_bytes()))),
        "{}",
        text.as_str()
    );
    assert!(!text.as_str().contains(PASSWORD));
    assert!(!text.as_str().contains(NEVER));
    assert!(!text.as_str().contains("managedFields"));
    assert_eq!(secret_reads("db").len(), 2, "one more full GET");
    send(
        &host,
        Command::OpenDetail {
            key: locked.clone(),
        },
    );
    send(
        &host,
        Command::RequestYaml {
            key: locked.clone(),
        },
    );
    let yaml = next_matching(&host, &mut seen, |event| {
        matches!(event, Event::YamlReady { .. } | Event::YamlFailed { .. })
    });
    let Event::YamlReady {
        text,
        metadata_only,
        ..
    } = &yaml
    else {
        panic!("{yaml:?}");
    };
    assert!(metadata_only);
    assert!(!text.as_str().contains("\ndata:"), "{}", text.as_str());
    assert!(!text.as_str().contains(&base64(PASSWORD.as_bytes())));
    assert!(text.as_str().contains("name: locked"), "{}", text.as_str());
    assert_eq!(
        secret_reads("locked").len(),
        2,
        "the show, then the YAML: one full GET each"
    );
    assert!(
        !seen
            .iter()
            .any(|message| matches!(message.body, Event::ConfirmationRequired { .. })),
        "never a popup"
    );

    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);

    // 8. No witness in the Debug of an event (nor in the JSON of a values event), the
    // logs or the store.
    let mut texts = Vec::new();
    for message in &seen {
        texts.push(format!("{message:?}"));
        if !matches!(message.body, Event::YamlReady { .. }) {
            texts.push(serde_json::to_string(message).unwrap_or_default());
        }
    }
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    assert!(
        !logged.is_empty(),
        "the host logged nothing: the capture does not work"
    );
    let stored = fixture.stored_bytes();
    let mut witnesses = Vec::new();
    for value in [PASSWORD, OTHER, NEVER] {
        witnesses.push(value.to_string());
        witnesses.push(base64(value.as_bytes()));
    }
    for witness in &witnesses {
        for text in &texts {
            assert!(
                !text.contains(witness.as_str()),
                "{witness} in an event: {text}"
            );
        }
        let in_bytes = |bytes: &[u8]| {
            bytes
                .windows(witness.len())
                .any(|window| window == witness.as_bytes())
        };
        assert!(!in_bytes(&logged), "{witness} in the logs");
        assert!(!in_bytes(&stored), "{witness} in the store");
    }
}
