//! Recorded deltas: reading and recording.

use crate::common;
use kd_api::{Code, Kind, UnixMillis};
use kd_core::model::{Delta, DeltaOp};
use kd_core::store::{DeltaRecorder, StoreError, parse_deltas, read_deltas};

/// 2025-11-14T08:00:00Z, the `at_ms` of the first recorded delta.
const RECORDED_START: UnixMillis = 1_763_107_200_000;

fn fixture() -> Vec<Delta> {
    read_deltas(&common::fixture_path("replay/small-session.jsonl")).expect("replay fixture")
}

fn seqs(deltas: &[Delta]) -> Vec<u64> {
    deltas.iter().map(|delta| delta.seq).collect()
}

#[test]
fn recorded_fixture_reads_in_seq_order() {
    let deltas = fixture();

    assert_eq!(seqs(&deltas), (1..=14).collect::<Vec<u64>>());
    let ops: Vec<DeltaOp> = deltas.iter().map(|delta| delta.op).collect();
    use DeltaOp::*;
    assert_eq!(
        ops,
        vec![
            InitStarted,
            InitApplied,
            InitApplied,
            InitDone, // Pods, cluster-wide
            InitStarted,
            InitApplied,
            InitDone, // ExternalSecrets in payments
            InitStarted,
            InitApplied,
            InitDone, // Secrets in payments
            Applied,
            Heartbeat,
            Deleted,
            WatchError,
        ]
    );
    for delta in &deltas {
        let carries_object = matches!(delta.op, InitApplied | Applied | Deleted);
        assert_eq!(
            delta.object_json().is_some(),
            carries_object,
            "seq {}",
            delta.seq
        );
    }
    assert_eq!(deltas[0].namespace, None);
    assert_eq!(deltas[5].kind, Kind::ExternalSecret);
    assert_eq!(deltas[5].namespace.as_deref(), Some("payments"));
    assert!(
        deltas[8]
            .object_json()
            .unwrap()
            .contains(r#""kind":"PartialObjectMetadata""#)
    );
    assert_eq!(deltas[13].error, Some(Code::WatchError));
    assert_eq!(deltas[13].at_ms, RECORDED_START + 70_000);
}

#[test]
fn recorder_output_reads_back_identically() {
    let deltas = fixture();
    let mut recorder = DeltaRecorder::new(Vec::new());
    for delta in &deltas {
        recorder.record(delta).unwrap();
    }
    assert_eq!(recorder.len(), 14);
    let debug = format!("{recorder:?}");
    assert!(!debug.contains("api-0"), "{debug}");
    let bytes = recorder.finish().unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(text.lines().count(), 14);
    assert_eq!(parse_deltas(&text).unwrap(), deltas);
}

fn secret_delta(object: &str) -> Delta {
    let line = format!(
        r#"{{"seq":1,"at_ms":0,"kind":"Secret","namespace":"payments","op":"applied","object":{object}}}"#
    );
    parse_deltas(&line).expect("valid delta").remove(0)
}

#[test]
fn recorder_refuses_secrets_that_could_carry_values() {
    let full_secret = secret_delta(
        r#"{"apiVersion":"v1","kind":"Secret","metadata":{"name":"db"},"data":{"password":"a2Qtd2l0bmVzcw=="}}"#,
    );
    let last_applied = secret_delta(
        r#"{"apiVersion":"meta.k8s.io/v1","kind":"PartialObjectMetadata","metadata":{"name":"db","annotations":{"kubectl.kubernetes.io/last-applied-configuration":"{\"stringData\":{\"password\":\"kd-witness\"}}"}}}"#,
    );
    let mut recorder = DeltaRecorder::new(Vec::new());

    let error = recorder.record(&full_secret).unwrap_err();
    assert!(
        matches!(&error, StoreError::InvalidPayload { line: 1, json_path } if json_path == "object.kind"),
        "{error:?}"
    );
    let error = recorder.record(&last_applied).unwrap_err();
    assert!(
        matches!(&error, StoreError::InvalidPayload { line: 1, json_path } if json_path == "object.metadata.annotations"),
        "{error:?}"
    );
    assert!(recorder.is_empty());
    assert!(recorder.finish().unwrap().is_empty());
}

fn delta_of(kind: &str, object: &str) -> Delta {
    let line = format!(
        r#"{{"seq":1,"at_ms":0,"kind":"{kind}","namespace":"payments","op":"applied","object":{object}}}"#
    );
    parse_deltas(&line).expect("valid delta").remove(0)
}

/// Records one delta and returns the JSON path of the refusal, `None` when recorded.
fn refusal(delta: &Delta) -> Option<String> {
    let mut recorder = DeltaRecorder::new(Vec::new());
    match recorder.record(delta) {
        Ok(()) => None,
        Err(StoreError::InvalidPayload { line: 1, json_path }) => {
            assert!(recorder.is_empty());
            Some(json_path)
        }
        Err(other) => panic!("unexpected {other:?}"),
    }
}

#[test]
fn recorder_refuses_values_whatever_the_delta_kind_says() {
    let cases = [
        (
            "metadata-only form with data",
            delta_of(
                "Secret",
                r#"{"kind":"PartialObjectMetadata","metadata":{"name":"db"},"data":{"password":"a2Qtd2l0bmVzcw=="}}"#,
            ),
            "object.data",
        ),
        (
            "a full Secret labelled Pod",
            delta_of(
                "Pod",
                r#"{"apiVersion":"v1","kind":"Secret","metadata":{"name":"db"},"data":{"password":"a2Qtd2l0bmVzcw=="}}"#,
            ),
            "object.kind",
        ),
        (
            "a Secret without kind labelled Pod",
            delta_of(
                "Pod",
                r#"{"metadata":{"name":"db"},"stringData":{"password":"kd-witness"}}"#,
            ),
            "object.stringData",
        ),
        (
            "a full ConfigMap",
            delta_of(
                "ConfigMap",
                r#"{"apiVersion":"v1","kind":"ConfigMap","metadata":{"name":"settings"}}"#,
            ),
            "object.kind",
        ),
        (
            "binaryData",
            delta_of(
                "ConfigMap",
                r#"{"kind":"PartialObjectMetadata","metadata":{"name":"settings"},"binaryData":{"k":"a2Qtd2l0bmVzcw=="}}"#,
            ),
            "object.binaryData",
        ),
        (
            "last-applied-configuration on a Pod",
            delta_of(
                "Pod",
                r#"{"kind":"Pod","metadata":{"name":"api-0","annotations":{"kubectl.kubernetes.io/last-applied-configuration":"{\"env\":\"kd-witness\"}"}}}"#,
            ),
            "object.metadata.annotations",
        ),
        (
            "an env literal value in an init container",
            delta_of(
                "Pod",
                r#"{"kind":"Pod","metadata":{"name":"api-0"},"spec":{"containers":[{"name":"api","env":[{"name":"A","valueFrom":{}}]}],"initContainers":[{"name":"init","env":[{"name":"A","valueFrom":{}},{"name":"TOKEN","value":"kd-witness"}]}]}}"#,
            ),
            "object.spec.initContainers[0].env[1].value",
        ),
        (
            "provider settings of a SecretStore",
            delta_of(
                "SecretStore",
                r#"{"kind":"SecretStore","metadata":{"name":"fake"},"spec":{"provider":{"fake":{"data":[{"key":"k","value":"kd-witness"}]}}}}"#,
            ),
            "object.spec.provider.fake",
        ),
        (
            "an ExternalSecret template",
            delta_of(
                "ExternalSecret",
                r#"{"kind":"ExternalSecret","metadata":{"name":"db"},"spec":{"target":{"name":"db","template":{"data":{"url":"postgres://kd-witness"}}}}}"#,
            ),
            "object.spec.target.template",
        ),
    ];
    for (case, delta, expected_path) in cases {
        assert_eq!(refusal(&delta).as_deref(), Some(expected_path), "{case}");
    }
}

#[test]
fn recorder_accepts_objects_without_values() {
    let cases = [
        (
            "a SecretStore reduced to its provider name",
            delta_of(
                "SecretStore",
                r#"{"kind":"SecretStore","metadata":{"name":"vault"},"spec":{"provider":{"vault":{}}}}"#,
            ),
        ),
        (
            "a ClusterSecretStore",
            delta_of(
                "ClusterSecretStore",
                r#"{"kind":"ClusterSecretStore","metadata":{"name":"shared"},"spec":{"provider":{"fake":null}}}"#,
            ),
        ),
        (
            "an allowlisted annotation and null values",
            delta_of(
                "Pod",
                r#"{"kind":"Pod","metadata":{"name":"api-0","annotations":{"kubernetes.io/description":"api"}},"data":null,"spec":{"containers":[{"name":"api","env":[{"name":"A","value":null}]}]}}"#,
            ),
        ),
        (
            "an ExternalSecret without template",
            delta_of(
                "ExternalSecret",
                r#"{"kind":"ExternalSecret","metadata":{"name":"db"},"spec":{"target":{"name":"db","creationPolicy":"Owner"}}}"#,
            ),
        ),
    ];
    for (case, delta) in cases {
        assert_eq!(refusal(&delta), None, "{case}");
    }
}

#[test]
fn recorder_refuses_an_object_it_cannot_check() {
    let delta = delta_of(
        "Pod",
        r#"{"kind":"Pod","metadata":{"name":"api-0"},"spec":{"containers":"not a list"}}"#,
    );
    assert_eq!(refusal(&delta).as_deref(), Some("object.spec.containers"));
}

#[test]
fn a_bad_line_in_a_file_reports_its_line_number() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("broken.jsonl");
    std::fs::write(
        &path,
        "{\"seq\":1,\"at_ms\":0,\"kind\":\"Pod\",\"op\":\"init_started\"}\n\
         \n\
         {\"seq\":2,\"at_ms\":0,\"kind\":\"Deployment\",\"op\":\"applied\"}\n",
    )
    .unwrap();

    let error = read_deltas(&path).unwrap_err();

    assert!(
        matches!(&error, StoreError::InvalidPayload { line: 3, json_path } if json_path == "kind"),
        "{error:?}"
    );
}
