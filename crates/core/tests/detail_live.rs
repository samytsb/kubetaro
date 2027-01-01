//! The YAML tab and the logs over `FakeApiServer`: a Pod read in full and shown without its
//! `last-applied-configuration`; a Secret read in metadata form only (the assistant's
//! read and the generic detail), and a full Secret body refused; logs refused with 403
//! (`get pods/log`), a stream cut then resumed without duplicates, no previous
//! container, a container not started, and the caps of the log buffer.

use std::time::Duration;

use bytes::Bytes;
use kd_api::codes::param;
use kd_api::detail::{LOG_RING_MAX_BYTES, LOG_RING_MAX_LINES, LogLine, LogRing};
use kd_api::{Code, Kind};
use kd_core::decode_meta::{METADATA_KIND, METADATA_OBJECT_MEDIA_TYPE};
use kd_core::live::ResourceSpec;
use kd_core::live::TransportError;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::pod_logs::{
    LogOpen, LogReader, LogRequest, LogStart, RawLogLine, ResumeFilter, ResumePoint, open_logs,
};
use kd_core::watch::{GetOutcome, get_metadata, get_object};
use kd_core::yaml::{MAX_YAML_SOURCE_BYTES, object_yaml};
use serde_json::json;

/// A value that must never reach a YAML text.
const WITNESS: &str = "kd-witness-secret-value";

const LOG_PATH: &str = "/api/v1/namespaces/payments/pods/api-0/log";

fn log_request(start: LogStart) -> LogRequest {
    LogRequest {
        namespace: "payments".to_string(),
        pod: "api-0".to_string(),
        container: "app".to_string(),
        previous: false,
        follow: true,
        start,
    }
}

/// Every line of a reader.
async fn read_all(reader: &mut LogReader) -> (Vec<RawLogLine>, Option<TransportError>) {
    let mut lines = Vec::new();
    while let Some(batch) = reader.next_batch().await {
        match batch {
            Ok(batch) => lines.extend(batch),
            Err(error) => return (lines, Some(error)),
        }
    }
    (lines, None)
}

fn texts(lines: &[RawLogLine]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

#[tokio::test(start_paused = true)]
async fn the_yaml_of_a_pod_is_its_full_object_without_unlisted_annotations() {
    let server = FakeApiServer::new();
    let pod = json!({
        "kind": "Pod",
        "apiVersion": "v1",
        "metadata": {
            "name": "api-0",
            "namespace": "payments",
            "annotations": {
                "kubectl.kubernetes.io/last-applied-configuration": format!("{{\"stringData\":{{\"p\":\"{WITNESS}\"}}}}"),
            },
            "managedFields": [{"manager": "kubectl"}],
        },
        "spec": {"containers": [{"name": "app", "image": "registry.example/api:1.4.2"}]},
        "status": {"phase": "Running"},
    });
    server.on(
        RouteMatch::get("/api/v1/namespaces/payments/pods/api-0"),
        FakeResponse::json(200, &pod.to_string()),
    );
    let outcome = get_object(
        &server,
        &ResourceSpec::pods(),
        Some("payments"),
        "api-0",
        MAX_YAML_SOURCE_BYTES,
    )
    .await;
    let GetOutcome::Found(raw) = outcome else {
        panic!("the Pod is found: {outcome:?}");
    };
    let value: serde_json::Value = serde_json::from_str(raw.json()).unwrap_or_default();
    let text = object_yaml(Kind::Pod, &value);
    assert!(
        text.as_str()
            .starts_with("apiVersion: v1\nkind: Pod\nmetadata:\n  name: api-0\n")
    );
    assert!(text.as_str().contains("image: registry.example/api:1.4.2"));
    assert!(!text.as_str().contains(WITNESS));
    assert!(!text.as_str().contains("annotations"));
    let requests = server.requests();
    assert_eq!(requests[0].accept(), Some("application/json"));
    assert!(server.unmatched().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_full_get_refuses_another_form_and_names_missing_objects() {
    let server = FakeApiServer::new();
    let path = "/api/v1/namespaces/payments/pods/api-0";
    server.on(
        RouteMatch::get(path),
        FakeResponse::json(200, r#"{"kind":"Table","apiVersion":"meta.k8s.io/v1"}"#)
            .content_type("application/json;as=Table;g=meta.k8s.io;v=v1"),
    );
    server.on(
        RouteMatch::get(path),
        FakeResponse::json(200, r#"{"kind":"PodList","items":[]}"#),
    );
    server.on(
        RouteMatch::get(path),
        FakeResponse::kube_status(404, "NotFound", "pods \"api-0\" not found"),
    );
    server.on(
        RouteMatch::get(path),
        FakeResponse::kube_status(403, "Forbidden", "forbidden"),
    );
    server.on(
        RouteMatch::get(path),
        FakeResponse::json(
            200,
            &format!("{{\"kind\":\"Pod\",\"pad\":\"{}\"}}", "x".repeat(200)),
        ),
    );
    let spec = ResourceSpec::pods();
    let get = |limit| get_object(&server, &spec, Some("payments"), "api-0", limit);
    assert!(
        matches!(get(MAX_YAML_SOURCE_BYTES).await, GetOutcome::Failed(failure) if failure.code == Code::ReadFailed)
    );
    assert!(
        matches!(get(MAX_YAML_SOURCE_BYTES).await, GetOutcome::Failed(failure) if failure.code == Code::ReadFailed)
    );
    assert_eq!(get(MAX_YAML_SOURCE_BYTES).await, GetOutcome::Absent);
    assert_eq!(get(MAX_YAML_SOURCE_BYTES).await, GetOutcome::Forbidden);
    assert!(
        matches!(get(100).await, GetOutcome::Failed(failure) if failure.code == Code::DetailTooLarge)
    );
}

#[tokio::test(start_paused = true)]
async fn the_yaml_of_a_secret_is_read_in_metadata_form_only() {
    let server = FakeApiServer::new();
    let path = "/api/v1/namespaces/payments/secrets/db-credentials";
    let partial = json!({
        "kind": METADATA_KIND,
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {
            "name": "db-credentials",
            "namespace": "payments",
            "labels": {"app": "api"},
            "annotations": {"kubectl.kubernetes.io/last-applied-configuration": WITNESS},
        },
    });
    server.on(
        RouteMatch::get(path),
        FakeResponse::json(200, &partial.to_string()).content_type(METADATA_OBJECT_MEDIA_TYPE),
    );
    // A server (or a proxy) that answers with the full Secret, in a list form or as
    // the object: refused before anything is decoded.
    let full_list = json!({
        "kind": "SecretList",
        "apiVersion": "v1",
        "items": [{"kind": "Secret", "metadata": {"name": "db-credentials"}, "data": {"password": WITNESS}}],
    });
    server.on(
        RouteMatch::get(path),
        FakeResponse::json(200, &full_list.to_string()),
    );
    let full = json!({
        "kind": "Secret",
        "apiVersion": "v1",
        "metadata": {"name": "db-credentials", "namespace": "payments"},
        "data": {"password": WITNESS},
    });
    server.on(
        RouteMatch::get(path),
        FakeResponse::json(200, &full.to_string()),
    );
    let spec = ResourceSpec::secrets_metadata();
    let GetOutcome::Found(raw) =
        get_metadata(&server, &spec, Some("payments"), "db-credentials").await
    else {
        panic!("the metadata form is accepted");
    };
    let value: serde_json::Value = serde_json::from_str(raw.json()).unwrap_or_default();
    let text = object_yaml(Kind::Secret, &value);
    assert_eq!(
        text.as_str(),
        "apiVersion: v1\nkind: Secret\nmetadata:\n  name: db-credentials\n  namespace: payments\n  labels:\n    app: api\n"
    );
    for _ in 0..2 {
        let refused = get_metadata(&server, &spec, Some("payments"), "db-credentials").await;
        let GetOutcome::Failed(failure) = refused else {
            panic!("a full Secret is refused: {refused:?}");
        };
        assert_eq!(failure.code, Code::WatchMetadataUnsupported);
        assert!(failure.permanent);
    }
    // Exactly one media type was asked for, the metadata object form, every time.
    for request in server.requests() {
        assert_eq!(request.accept(), Some(METADATA_OBJECT_MEDIA_TYPE));
    }
    assert!(server.unmatched().is_empty());
}

#[tokio::test(start_paused = true)]
async fn logs_refused_with_403_name_the_get_pods_log_permission() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(LOG_PATH),
        FakeResponse::kube_status(
            403,
            "Forbidden",
            "pods \"api-0\" is forbidden: cannot get resource \"pods/log\"",
        ),
    );
    let LogOpen::Failed { code, params } =
        open_logs(&server, &log_request(LogStart::Tail(1_000))).await
    else {
        panic!("a 403 fails");
    };
    assert_eq!(code, Code::RbacForbidden);
    assert_eq!(params.get(param::VERB).map(String::as_str), Some("get"));
    assert_eq!(
        params.get(param::RESOURCE).map(String::as_str),
        Some("pods/log")
    );
    assert_eq!(
        params.get(param::NAMESPACE).map(String::as_str),
        Some("payments")
    );
    assert_eq!(params.get(param::KIND).map(String::as_str), Some("Pod"));
}

#[tokio::test(start_paused = true)]
async fn a_cut_stream_resumes_from_its_last_line_without_duplicates() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(LOG_PATH)
            .query("container", "app")
            .query("follow", "true")
            .query("timestamps", "true")
            .query("tailLines", "1000"),
        FakeResponse::status(200)
            .content_type("text/plain")
            .chunk("2026-11-14T08:00:04.100Z starting\n2026-11-14T08:00:05.200Z \u{1b}[32mready\u{1b}[0m\n")
            .chunk_after(Duration::from_secs(1), "2026-11-14T08:00:05.200Z same time\n2026-11-14T08:00:05.9")
            .then_fail(TransportError::BodyInterrupted),
    );
    // The server answers `sinceTime` from the start of the second: it sends again the
    // lines of 08:00:05, then the new ones.
    server.on(
        RouteMatch::get(LOG_PATH).query("sinceTime", "2026-11-14T08:00:05Z"),
        FakeResponse::status(200)
            .content_type("text/plain")
            .chunk("2026-11-14T08:00:05.200Z ready\n2026-11-14T08:00:05.200Z same time\n")
            .chunk("2026-11-14T08:00:05.900Z new one\n2026-11-14T08:00:07Z later\n"),
    );
    let LogOpen::Streaming(mut reader) =
        open_logs(&server, &log_request(LogStart::Tail(1_000))).await
    else {
        panic!("the stream opens");
    };
    let (first, error) = read_all(&mut reader).await;
    assert_eq!(
        error,
        Some(TransportError::BodyInterrupted),
        "the stream is cut"
    );
    // The half line received before the cut is not a line.
    assert_eq!(texts(&first), ["starting", "ready", "same time"]);
    let mut point = None;
    for line in &first {
        ResumePoint::advance(&mut point, line);
    }
    let Some(point) = point else {
        panic!("lines have timestamps");
    };
    let LogOpen::Streaming(mut resumed) = open_logs(
        &server,
        &log_request(LogStart::Since {
            at_nanos: point.at_nanos,
        }),
    )
    .await
    else {
        panic!("the stream resumes");
    };
    let (again, error) = read_all(&mut resumed).await;
    assert_eq!(error, None, "a stream that ends is not cut");
    let mut filter = ResumeFilter::new(point);
    let kept: Vec<RawLogLine> = again.into_iter().filter(|line| filter.keep(line)).collect();
    assert_eq!(texts(&kept), ["new one", "later"]);
    let resume = &server.requests()[1];
    assert_eq!(resume.query_value("tailLines"), None);
    assert_eq!(resume.query_value("timestamps").as_deref(), Some("true"));
    assert!(server.unmatched().is_empty());
}

#[tokio::test(start_paused = true)]
async fn no_previous_container_and_not_started_containers_are_told_apart() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(LOG_PATH).query("previous", "true"),
        FakeResponse::kube_status(
            400,
            "BadRequest",
            "previous terminated container \"app\" in pod \"api-0\" not found",
        ),
    );
    server.on(
        RouteMatch::get(LOG_PATH),
        FakeResponse::kube_status(
            400,
            "BadRequest",
            "container \"app\" in pod \"api-0\" is waiting to start: ContainerCreating",
        ),
    );
    let mut previous = log_request(LogStart::Tail(1_000));
    previous.previous = true;
    let LogOpen::Failed { code, params } = open_logs(&server, &previous).await else {
        panic!("no previous container fails");
    };
    assert_eq!(code, Code::LogsNoPreviousContainer);
    assert_eq!(
        params.get(param::CONTAINER).map(String::as_str),
        Some("app")
    );
    let waiting = open_logs(&server, &log_request(LogStart::Tail(1_000))).await;
    assert!(
        matches!(&waiting, LogOpen::WaitingToStart { reason: Some(reason) } if reason == "ContainerCreating"),
        "{waiting:?}"
    );
    server.on(
        RouteMatch::get(LOG_PATH),
        FakeResponse::fail(TransportError::BodyInterrupted),
    );
    assert!(matches!(
        open_logs(&server, &log_request(LogStart::Tail(1_000))).await,
        LogOpen::Interrupted {
            code: Code::ReadFailed,
            ..
        }
    ));
}

/// A kubelet that does not answer is said by the API server, in a 5xx: the sentence comes with
/// its status. A body that is no `Status` may hold anything, and is not said.
#[tokio::test(start_paused = true)]
async fn a_log_that_the_cluster_fails_to_give_keeps_what_it_said() {
    let unreachable = "Get \"https://192.0.2.7:10250/containerLogs/payments/api-0/app\": \
        remote error: tls: internal error";
    let page = FakeResponse::status(502)
        .content_type("text/html")
        .chunk("<html>witness</html>");
    for (answer, code, status, said) in [
        (
            FakeResponse::kube_status(500, "InternalError", unreachable),
            Code::ReadFailed,
            "500",
            Some(unreachable),
        ),
        (
            FakeResponse::kube_status(429, "TooManyRequests", "too many requests"),
            Code::WatchThrottled,
            "429",
            Some("too many requests"),
        ),
        (page, Code::ReadFailed, "502", None),
    ] {
        let server = FakeApiServer::new();
        server.on(RouteMatch::get(LOG_PATH), answer);
        let opened = open_logs(&server, &log_request(LogStart::Tail(1_000))).await;
        let LogOpen::Interrupted { code: read, params } = opened else {
            panic!("a cut: {opened:?}");
        };
        let of = |name: &str| params.get(name).map(String::as_str);
        assert_eq!(
            (read, of(param::STATUS), of(param::MESSAGE)),
            (code, Some(status), said)
        );
    }
}

/// The kubelet has no such container (its Node turned the Pod away): nothing is asked again, so
/// what it answered is said, and never the body of an answer that is no `Status`.
#[tokio::test(start_paused = true)]
async fn logs_refused_for_another_reason_give_the_sentence_of_the_kubelet() {
    let server = FakeApiServer::new();
    let said = "container \"app\" in pod \"api-0\" is not available\u{202e}";
    server.on(
        RouteMatch::get(LOG_PATH),
        FakeResponse::kube_status(400, "BadRequest", said),
    );
    server.on(
        RouteMatch::get(LOG_PATH),
        FakeResponse::status(400).chunk(format!("2026-11-14T08:00:05Z {WITNESS}\n")),
    );
    server.on(
        RouteMatch::get(LOG_PATH),
        FakeResponse::kube_status(405, "MethodNotAllowed", "not here"),
    );
    let sentence = "container \"app\" in pod \"api-0\" is not available";
    for (status, message) in [
        ("400", Some(sentence)),
        ("400", None),
        ("405", Some("not here")),
    ] {
        let opened = open_logs(&server, &log_request(LogStart::Tail(1_000))).await;
        let LogOpen::Failed { code, params } = opened else {
            panic!("a refusal: {opened:?}");
        };
        assert_eq!(code, Code::ReadFailed);
        let value = |name: &str| params.get(name).map(String::as_str);
        assert_eq!(value(param::STATUS), Some(status));
        assert_eq!(value(param::MESSAGE), message);
        assert!(!format!("{params:?}").contains(WITNESS));
    }
}

#[tokio::test(start_paused = true)]
async fn the_log_buffer_keeps_ten_thousand_lines_and_sixteen_megabytes() {
    let server = FakeApiServer::new();
    let mut many = String::new();
    for index in 0..(LOG_RING_MAX_LINES + 500) {
        many.push_str(&format!("2026-11-14T08:00:05Z line {index}\n"));
    }
    server.on(
        RouteMatch::get(LOG_PATH),
        FakeResponse::status(200).chunk(Bytes::from(many)),
    );
    // Lines of 4 KiB: 16 MiB hold 4 096 of them.
    let long = "y".repeat(4 * 1024);
    let mut large = String::new();
    for _ in 0..5_000 {
        large.push_str(&format!("2026-11-14T08:00:06Z {long}\n"));
    }
    server.on(
        RouteMatch::get(LOG_PATH),
        FakeResponse::status(200).chunk(Bytes::from(large)),
    );

    for expected_lines in [LOG_RING_MAX_LINES, LOG_RING_MAX_BYTES / long.len()] {
        let LogOpen::Streaming(mut reader) =
            open_logs(&server, &log_request(LogStart::Tail(1_000))).await
        else {
            panic!("the stream opens");
        };
        let (lines, _) = read_all(&mut reader).await;
        let mut ring = LogRing::new();
        let mut seq = 0;
        for line in lines {
            seq += 1;
            ring.push(LogLine {
                seq,
                at: line.at_millis(),
                text: line.text,
                truncated: line.truncated,
                pod: None,
            });
        }
        assert_eq!(ring.len(), expected_lines);
        assert!(ring.bytes() <= LOG_RING_MAX_BYTES);
        assert_eq!(ring.dropped(), seq - expected_lines as u64);
        assert_eq!(
            ring.iter().last().map(|line| line.seq),
            Some(seq),
            "the newest line stays"
        );
    }
}
