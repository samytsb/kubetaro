use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

const PASSWORD: &str = "kd-witness-password-value";
const OTHER: &str = "kd-witness-other-value";
const LAST_APPLIED: &str = "kd-witness-last-applied";
const STRING_DATA: &str = "kd-witness-string-data";
const PATH: &str = "/api/v1/namespaces/payments/secrets/db";

fn base64(text: &[u8]) -> String {
    STANDARD.encode(text)
}

/// The Secret `payments/db` as the API server sends it in full, with `data`.
fn secret(data: serde_json::Value) -> String {
    json!({
        "kind": "Secret",
        "apiVersion": "v1",
        "metadata": {
            "name": "db",
            "namespace": "payments",
            "resourceVersion": "42",
            "annotations": {
                "kubectl.kubernetes.io/last-applied-configuration":
                    format!("{{\"data\":{{\"other\":\"{LAST_APPLIED}\"}}}}"),
            },
            "managedFields": [{"manager": "kubectl", "fieldsV1": {"f:data": {"f:password": {}}}}],
        },
        "type": "Opaque",
        "data": data,
        "stringData": {"password": STRING_DATA},
    })
    .to_string()
}

fn read() -> SecretRead {
    SecretRead {
        namespace: "payments".to_string(),
        name: "db".to_string(),
    }
}

fn values(outcome: SecretValuesOutcome) -> SecretValues {
    match outcome {
        SecretValuesOutcome::Read(values) => values,
        SecretValuesOutcome::Failed { code, .. } => panic!("{code}"),
    }
}

fn failure(outcome: SecretValuesOutcome) -> (Code, Params) {
    match outcome {
        SecretValuesOutcome::Failed { code, params } => (code, params),
        SecretValuesOutcome::Read(values) => panic!("read: {values:?}"),
    }
}

fn served(response: FakeResponse) -> Arc<FakeApiServer> {
    let server = FakeApiServer::new();
    server.always(RouteMatch::get(PATH), response);
    Arc::new(server)
}

#[test]
fn every_key_is_decoded_sorted_and_labelled() {
    let raw = [0xff_u8, 0xfe, 0x00, 0x41];
    let body = secret(json!({
        "password": base64(PASSWORD.as_bytes()),
        "binary": base64(&raw),
        "empty": "",
        "a-other": base64(OTHER.as_bytes()),
    }));
    let read = values_of(body.as_bytes(), &read()).unwrap_or_else(|code| panic!("{code}"));
    assert_eq!(read.resource_version.as_deref(), Some("42"));
    let seen: Vec<(&str, RevealedEncoding, &str)> = read
        .values
        .iter()
        .map(|pair| {
            (
                pair.key.as_str(),
                pair.value.encoding(),
                pair.value.expose(),
            )
        })
        .collect();
    let binary = base64(&raw);
    assert_eq!(
        seen,
        [
            ("a-other", RevealedEncoding::Text, OTHER),
            ("binary", RevealedEncoding::Base64, binary.as_str()),
            ("empty", RevealedEncoding::Text, ""),
            ("password", RevealedEncoding::Text, PASSWORD),
        ]
    );
}

#[test]
fn a_null_data_an_empty_data_and_another_kind_are_told_apart() {
    let header = json!({"name": "db", "namespace": "payments"});
    for body in [
        json!({"kind": "Secret", "metadata": header, "data": null}),
        json!({"kind": "Secret", "metadata": header, "data": {}}),
        json!({"kind": "Secret", "metadata": header}),
    ] {
        let read = values_of(body.to_string().as_bytes(), &read());
        assert!(
            read.as_ref().is_ok_and(|read| read.values.is_empty()),
            "{body}: {read:?}"
        );
    }
    for body in [
        json!({"kind": "PartialObjectMetadata", "metadata": header, "data": {"password": base64(b"x")}}),
        json!({"metadata": header, "data": {"password": base64(b"x")}}),
        json!({"kind": "SecretList", "metadata": {}, "items": [{"kind": "Secret", "metadata": header}]}),
        json!({"kind": "Secret", "metadata": header, "data": {"password": "not base64 !"}}),
        json!({"kind": "Secret", "metadata": header, "data": {"password": 5}}),
        json!({"kind": "Secret", "metadata": header, "data": "kd-witness-not-a-map"}),
    ] {
        assert_eq!(
            values_of(body.to_string().as_bytes(), &read()).err(),
            Some(Code::RevealInvalidAnswer),
            "{body}"
        );
    }
    assert_eq!(
        values_of(b"{not json", &read()).err(),
        Some(Code::RevealInvalidAnswer)
    );
    assert_eq!(
        values_of(b"{\"kind\":\"Secret\"} {}", &read()).err(),
        Some(Code::RevealInvalidAnswer)
    );
}

#[test]
fn an_answer_for_another_secret_is_refused() {
    for (namespace, name) in [
        (Some("payments"), Some("other")),
        (Some("web"), Some("db")),
        (None, Some("db")),
        (Some("payments"), None),
    ] {
        let mut metadata = serde_json::Map::new();
        if let Some(namespace) = namespace {
            metadata.insert("namespace".to_string(), json!(namespace));
        }
        if let Some(name) = name {
            metadata.insert("name".to_string(), json!(name));
        }
        let body = json!({
            "kind": "Secret",
            "metadata": metadata,
            "data": {"password": base64(PASSWORD.as_bytes())},
        })
        .to_string();
        assert_eq!(
            values_of(body.as_bytes(), &read()).err(),
            Some(Code::RevealInvalidAnswer),
            "{namespace:?}/{name:?}"
        );
        assert_eq!(
            header_of(body.as_bytes(), &read()).err(),
            Some(Code::RevealInvalidAnswer)
        );
    }
}

#[test]
fn the_body_buffer_is_sized_once_from_the_announced_length() {
    let chunk = [b'x'; 1000];
    let mut buffer = BodyBuffer::new(Some(10 * chunk.len()));
    let (capacity, address) = (buffer.capacity(), buffer.address());
    assert_eq!(capacity, 10 * chunk.len());
    for _ in 0..10 {
        assert_eq!(buffer.push(&chunk), Ok(()));
        assert_eq!(buffer.capacity(), capacity, "never grown in place");
        assert_eq!(buffer.address(), address, "never moved by Vec itself");
    }
    assert_eq!(buffer.bytes().len(), 10 * chunk.len());
    // An announced length over the cap starts at the cap.
    assert_eq!(
        BodyBuffer::new(Some(usize::MAX)).capacity(),
        MAX_SECRET_BODY_BYTES
    );
}

#[test]
fn the_body_buffer_grows_only_by_hand_and_stops_at_the_cap() {
    let chunk = vec![b'y'; FIRST_BODY_CAPACITY / 2 + 1];
    let mut buffer = BodyBuffer::new(None);
    let first = buffer.capacity();
    assert_eq!(first, FIRST_BODY_CAPACITY);
    assert_eq!(buffer.push(&chunk), Ok(()));
    assert_eq!(buffer.capacity(), first, "the first chunk fits");
    // The second chunk does not fit: a new buffer, the bytes copied, the old one
    // dropped (and wiped). Every growth comes from `push`, never from `Vec`.
    assert_eq!(buffer.push(&chunk), Ok(()));
    assert!(buffer.capacity() >= 2 * chunk.len());
    assert_eq!(
        buffer.bytes(),
        [chunk.as_slice(), chunk.as_slice()].concat()
    );
    let mut capped = BodyBuffer::new(None);
    let big = vec![b'z'; MAX_SECRET_BODY_BYTES];
    assert_eq!(capped.push(&big), Ok(()));
    assert_eq!(capped.capacity(), MAX_SECRET_BODY_BYTES);
    assert_eq!(capped.push(b"!"), Err(TooLarge));
    assert_eq!(capped.into_bytes().len(), MAX_SECRET_BODY_BYTES);
}

#[tokio::test(start_paused = true)]
async fn the_read_is_one_full_get_and_its_answers_map_to_codes() {
    let body = secret(json!({
        "other": base64(OTHER.as_bytes()),
        "password": base64(PASSWORD.as_bytes()),
    }));
    let server = served(FakeResponse::json(200, &body));
    let read_values = values(read_secret_values(&*server, &read()).await);
    let keys: Vec<&str> = read_values
        .values
        .iter()
        .map(|pair| pair.key.as_str())
        .collect();
    assert_eq!(keys, ["other", "password"]);
    assert_eq!(read_values.values[1].value.expose(), PASSWORD);
    let sent = server.requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, http::Method::GET);
    assert_eq!(sent[0].path, PATH);
    assert!(sent[0].query_pairs().is_empty(), "{:?}", sent[0]);
    assert_eq!(sent[0].accept(), Some("application/json"));

    let forbidden = served(FakeResponse::kube_status(
        403,
        "Forbidden",
        "secrets \"db\" is forbidden",
    ));
    let (code, params) = failure(read_secret_values(&*forbidden, &read()).await);
    assert_eq!(code, Code::RevealForbidden);
    assert_eq!(params.get(param::NAME).map(String::as_str), Some("db"));
    assert_eq!(
        params.get(param::NAMESPACE).map(String::as_str),
        Some("payments")
    );
    assert!(!params.contains_key(param::KEY));
    assert_eq!(forbidden.requests().len(), 1, "one GET, no retry");

    let absent = served(FakeResponse::kube_status(404, "NotFound", "not found"));
    assert_eq!(
        failure(read_secret_values(&*absent, &read()).await).0,
        Code::RevealSecretAbsent
    );

    for content_type in [
        "application/json;as=Table;g=meta.k8s.io;v=v1",
        "application/json;as=PartialObjectMetadata;g=meta.k8s.io;v=v1",
        "application/vnd.kubernetes.protobuf",
    ] {
        let other = served(FakeResponse::json(200, &body).content_type(content_type));
        assert_eq!(
            failure(read_secret_values(&*other, &read()).await).0,
            Code::RevealInvalidAnswer,
            "{content_type}"
        );
    }
    let list = json!({"kind": "SecretList", "apiVersion": "v1", "items": [serde_json::from_str::<serde_json::Value>(&body).unwrap_or_default()]});
    let listed = served(FakeResponse::json(200, &list.to_string()));
    assert_eq!(
        failure(read_secret_values(&*listed, &read()).await).0,
        Code::RevealInvalidAnswer
    );

    let announced = served(
        FakeResponse::json(200, &body)
            .header("content-length", &(MAX_SECRET_BODY_BYTES + 1).to_string()),
    );
    assert_eq!(
        failure(read_secret_values(&*announced, &read()).await).0,
        Code::RevealTooLarge
    );
    let huge = format!(
        "{{\"kind\":\"Secret\",\"data\":{{\"password\":\"{}\"}}}}",
        "A".repeat(MAX_SECRET_BODY_BYTES)
    );
    let large = served(FakeResponse::json(200, &huge));
    assert_eq!(
        failure(read_secret_values(&*large, &read()).await).0,
        Code::RevealTooLarge
    );

    let hung = served(FakeResponse::hang());
    let started = tokio::time::Instant::now();
    assert_eq!(
        failure(read_secret_values(&*hung, &read()).await).0,
        Code::WatchUnreachable
    );
    assert_eq!(started.elapsed(), SECRET_READ_DEADLINE);

    let broken = served(FakeResponse::status(500));
    assert_eq!(
        failure(read_secret_values(&*broken, &read()).await).0,
        Code::WatchError
    );
}

#[tokio::test]
async fn the_values_never_reach_debug() {
    let body = secret(json!({
        "other": base64(OTHER.as_bytes()),
        "password": base64(PASSWORD.as_bytes()),
    }));
    let server = served(FakeResponse::json(200, &body));
    let outcome = read_secret_values(&*server, &read()).await;
    let debug = format!("{outcome:?}");
    assert!(
        debug.contains("password") && debug.contains("other"),
        "{debug}"
    );
    assert!(debug.contains("42"), "{debug}");
    for witness in [PASSWORD, OTHER, LAST_APPLIED, STRING_DATA, "kd-witness"] {
        assert!(!debug.contains(witness), "{witness}: {debug}");
    }
    let SecretValuesOutcome::Read(read) = outcome else {
        panic!("{debug}");
    };
    let debug = format!("{:?}", read.values);
    assert!(!debug.contains("kd-witness"), "{debug}");
}

#[tokio::test]
async fn the_yaml_of_a_secret_holds_its_data_in_base64_like_kubectl() {
    let encoded = base64(PASSWORD.as_bytes());
    let body = secret(json!({"password": encoded}));
    let server = served(FakeResponse::json(200, &body));
    let outcome = read_secret_yaml(&*server, &read()).await;
    let debug = format!("{outcome:?}");
    assert!(
        !debug.contains("kd-witness") && !debug.contains(&encoded),
        "{debug}"
    );
    let SecretYamlOutcome::Ready(text, base) = outcome else {
        panic!("{debug}");
    };
    // The base the host keeps for an edit is the Secret read, never in `Debug`.
    assert!(base.is_secret());
    assert_eq!(format!("{base:?}"), "EditBase(Secret)");
    let text = text.as_str();
    assert!(
        text.starts_with(
            "apiVersion: v1\nkind: Secret\nmetadata:\n  name: db\n  namespace: payments\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(&format!("data:\n  password: {encoded}\n")),
        "{text}"
    );
    assert!(text.contains("type: Opaque"), "{text}");
    for gone in [
        "managedFields",
        LAST_APPLIED,
        STRING_DATA,
        "stringData",
        PASSWORD,
    ] {
        assert!(!text.contains(gone), "{gone}: {text}");
    }
    let sent = server.requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].accept(), Some("application/json"));

    let absent = served(FakeResponse::kube_status(404, "NotFound", "not found"));
    assert!(matches!(
        read_secret_yaml(&*absent, &read()).await,
        SecretYamlOutcome::Absent
    ));
    let other = served(FakeResponse::json(
        200,
        &json!({"kind": "Secret", "metadata": {"name": "other", "namespace": "payments"}, "data": {"password": encoded}}).to_string(),
    ));
    assert!(matches!(
        read_secret_yaml(&*other, &read()).await,
        SecretYamlOutcome::Failed {
            code: Code::RevealInvalidAnswer,
            ..
        }
    ));
    let metadata = served(
        FakeResponse::json(200, &body)
            .content_type("application/json;as=PartialObjectMetadata;g=meta.k8s.io;v=v1"),
    );
    assert!(matches!(
        read_secret_yaml(&*metadata, &read()).await,
        SecretYamlOutcome::Failed {
            code: Code::RevealInvalidAnswer,
            ..
        }
    ));
}

#[tokio::test]
async fn a_forbidden_yaml_read_says_forbidden_and_reads_nothing_more() {
    let server = served(FakeResponse::kube_status(
        403,
        "Forbidden",
        "secrets \"db\" is forbidden",
    ));
    assert!(matches!(
        read_secret_yaml(&*server, &read()).await,
        SecretYamlOutcome::Forbidden
    ));
    let sent = server.requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].accept(), Some("application/json"));
}

#[tokio::test]
async fn a_secret_read_never_builds_a_collection_url() {
    let server = Arc::new(FakeApiServer::new());
    for (namespace, name) in [
        ("payments", ""),
        ("", "db"),
        ("payments", "."),
        ("payments", ".."),
        (".", "db"),
        ("payments", "a/b"),
        ("payments", "A"),
        ("payments", "x?watch=1"),
        ("payments", "db#x"),
    ] {
        let key = ObjectKey::namespaced(Kind::Secret, namespace, name);
        assert_eq!(SecretRead::of(&key), None, "{namespace}/{name}");
        let read = SecretRead {
            namespace: namespace.to_string(),
            name: name.to_string(),
        };
        assert_eq!(
            read.build().err(),
            Some(Code::ProtectedInvalidTarget),
            "{namespace}/{name}"
        );
        assert_eq!(
            failure(read_secret_values(&*server, &read).await).0,
            Code::ProtectedInvalidTarget
        );
        assert!(matches!(
            read_secret_yaml(&*server, &read).await,
            SecretYamlOutcome::Failed {
                code: Code::ProtectedInvalidTarget,
                ..
            }
        ));
    }
    assert!(server.requests().is_empty(), "{:?}", server.requests());
    // Another kind or a cluster key is no Secret to read.
    assert_eq!(
        SecretRead::of(&ObjectKey::namespaced(Kind::ConfigMap, "payments", "db")),
        None
    );
    assert_eq!(
        SecretRead::of(&ObjectKey::cluster(Kind::Secret, "db")),
        None
    );
    assert_eq!(
        SecretRead::of(&ObjectKey::namespaced(Kind::Secret, "payments", "db")),
        Some(read())
    );
    let built = read().build().unwrap_or_else(|code| panic!("{code}"));
    assert_eq!(built.uri().path(), PATH);
    assert_eq!(built.uri().query(), None);
}

#[test]
fn delta_version_reads_the_key_and_the_resource_version() {
    let delta = |line: serde_json::Value| -> Delta {
        serde_json::from_value(line).unwrap_or_else(|error| panic!("{error}"))
    };
    let applied = delta(json!({
        "seq": 1, "at_ms": 5, "kind": "Secret", "namespace": "payments", "op": "applied",
        "object": {"kind": "PartialObjectMetadata", "metadata": {
            "name": "db", "namespace": "payments", "resourceVersion": "43",
        }},
    }));
    assert_eq!(
        delta_version(&applied),
        Some((
            ObjectKey::namespaced(Kind::Secret, "payments", "db"),
            Some("43".to_string())
        ))
    );
    // No resource version: known key, unknown version.
    let unversioned = delta(json!({
        "seq": 2, "at_ms": 5, "kind": "Secret", "namespace": "payments", "op": "deleted",
        "object": {"metadata": {"name": "db"}},
    }));
    assert_eq!(
        delta_version(&unversioned),
        Some((ObjectKey::namespaced(Kind::Secret, "payments", "db"), None))
    );
    // No object, another kind, no name: nothing.
    let done = delta(
        json!({"seq": 3, "at_ms": 5, "kind": "Secret", "namespace": "payments", "op": "init_done"}),
    );
    assert_eq!(delta_version(&done), None);
    let pod = delta(json!({
        "seq": 4, "at_ms": 5, "kind": "Pod", "namespace": "payments", "op": "applied",
        "object": {"metadata": {"name": "db", "namespace": "payments", "resourceVersion": "1"}},
    }));
    assert_eq!(delta_version(&pod), None);
    let nameless = delta(json!({
        "seq": 5, "at_ms": 5, "kind": "Secret", "op": "applied",
        "object": {"metadata": {"namespace": "payments"}},
    }));
    assert_eq!(delta_version(&nameless), None);
}
