//! Pod decoder tests: kept fields, leak witnesses, lists,
//! interning and error paths.

use crate::common;
use kd_api::{Code, Kind};
use kd_core::decode_pod::{decode_pod, decode_pod_list};
use kd_core::model::condition::ConditionStatus;
use kd_core::model::{DecodeError, Interner, Pod, Sym, Undecoded};
use serde_json::{Value, json};

const FULL_POD: &str = "pods/full-pod.yaml";
const FULL_POD_EXPECTED: &str = "pods/full-pod.expected.yaml";
const POD_LIST: &str = "pods/pods.list.yaml";

/// The leak marker and its base64 form (tests/fixtures/README.md).
const WITNESSES: [&str; 2] = ["kd-witness", "a2Qtd2l0bmVzcw=="];

fn decode_fixture(relative: &str) -> Pod {
    let json = common::fixture_as_json(relative);
    decode_pod(&json, &mut Interner::new()).expect("fixture decodes")
}

/// Whether two symbols share one allocation (same interner entry).
fn same_allocation(first: &Sym, second: &Sym) -> bool {
    std::ptr::eq(first.as_str().as_ptr(), second.as_str().as_ptr())
}

#[test]
fn full_pod_keeps_exactly_the_plan_fields() {
    let decoded = decode_fixture(FULL_POD);
    let expected: Pod = serde_saphyr::from_str(&common::read_fixture(FULL_POD_EXPECTED))
        .expect("valid expected Pod");
    assert_eq!(decoded, expected);
}

#[test]
fn witness_values_never_reach_the_pod() {
    let json = common::fixture_as_json(FULL_POD);
    for witness in WITNESSES {
        assert!(json.contains(witness), "the fixture must plant {witness}");
    }
    let pod = decode_pod(&json, &mut Interner::new()).unwrap();
    let debug = format!("{pod:?}");
    let pretty_debug = format!("{pod:#?}");
    let serialized = serde_json::to_string(&pod).unwrap();
    for output in [&debug, &pretty_debug, &serialized] {
        for witness in WITNESSES {
            assert!(!output.contains(witness), "{witness} leaked: {output}");
        }
    }
}

#[test]
fn condition_messages_are_kept_only_when_not_true() {
    let pod = decode_fixture(FULL_POD);
    assert!(!pod.conditions.is_empty());
    for condition in &pod.conditions {
        if condition.status == ConditionStatus::True {
            assert_eq!(condition.message, None, "{}", condition.condition_type);
        }
    }
    let ready = pod.condition("Ready").unwrap();
    assert_eq!(ready.status, ConditionStatus::False);
    assert!(ready.message.is_some());
}

/// `True` is the bad state of some: what evicts the Pod is in the message.
#[test]
fn a_condition_that_is_bad_when_true_keeps_its_message() {
    let json = r#"{"metadata":{"name":"a"},"status":{"conditions":[
        {"type":"Ready","status":"True","message":"fine"},
        {"type":"DisruptionTarget","status":"True","reason":"EvictionByEvictionAPI",
         "message":"Eviction API: evicting for Bearer kd-witness-token"},
        {"type":"PodResizePending","status":"True","reason":"Infeasible",
         "message":"Node didn't have enough capacity: cpu"}]}}"#;
    let pod = decode_pod(json, &mut Interner::new()).expect("a Pod");
    let said = |condition_type: &str| {
        let condition = pod.condition(condition_type).expect("a condition");
        condition
            .message
            .as_ref()
            .map(|message| message.as_str().to_string())
    };
    assert_eq!(said("Ready"), None);
    assert_eq!(
        said("DisruptionTarget").as_deref(),
        Some("Eviction API: evicting for Bearer [redacted]")
    );
    assert_eq!(
        said("PodResizePending").as_deref(),
        Some("Node didn't have enough capacity: cpu")
    );
}

/// Until its Node applies a new size, a container runs with the limit of its status. What it asks
/// for is the one of the spec, which the scheduler counts.
#[test]
fn a_size_that_is_not_applied_yet_is_not_the_limit() {
    let pod = |condition: Option<(&str, &str)>, status: Value| {
        let size =
            |cpu: &str| json!({"requests": {"cpu": cpu}, "limits": {"cpu": cpu, "memory": "64Mi"}});
        let mut own = json!({"name": "main", "resources": status});
        if status.is_null() {
            own = json!({"name": "main"});
        }
        let conditions: Vec<Value> = (condition.iter())
            .map(|(name, status)| json!({"type": name, "status": status, "reason": "Deferred"}))
            .collect();
        let json = json!({
            "metadata": {"name": "load"},
            "spec": {
                "containers": [{"name": "main", "resources": size("4")},
                    {"name": "other", "resources": size("4")}],
                "initContainers": [{"name": "proxy", "restartPolicy": "Always", "resources": size("4")}],
            },
            "status": {
                "conditions": conditions,
                // Not in the order of the spec.
                "containerStatuses": [{"name": "other", "resources": size("4")}, own],
                "initContainerStatuses": [{"name": "proxy", "resources": size("200m")}],
            },
        });
        decode_pod(&json.to_string(), &mut Interner::new()).expect("a Pod")
    };
    let applied = json!({"requests": {"cpu": "100m"}, "limits": {"cpu": "100m"}});
    for condition in ["PodResizePending", "PodResizeInProgress"] {
        let pod = pod(Some((condition, "True")), applied.clone());
        let [main, other] = &pod.containers[..] else {
            panic!("two containers");
        };
        assert_eq!(main.resources.cpu_limit, Some(100), "{condition}");
        assert_eq!(main.resources.cpu_request, Some(4_000), "{condition}");
        assert_eq!(main.resources.memory_limit, None, "it runs without one");
        assert_eq!(other.resources.cpu_limit, Some(4_000));
        assert_eq!(pod.init_containers[0].resources.cpu_limit, Some(200));
        assert_eq!(pod.requests.map(|asked| asked.cpu_milli), Some(12_000));
    }
    // Nothing waits, or the cluster is too old to say what is applied.
    for (condition, status) in [
        (None, applied.clone()),
        (Some(("PodResizePending", "False")), applied),
        (Some(("PodResizePending", "True")), Value::Null),
    ] {
        let pod = pod(condition, status);
        let main = &pod.containers[0].resources;
        assert_eq!(
            (main.cpu_limit, main.memory_limit),
            (Some(4_000), Some(64)),
            "{condition:?}"
        );
    }
}

#[test]
fn literal_env_values_are_not_references() {
    let pod = decode_fixture(FULL_POD);
    let api = &pod.containers[0];
    // Three of the five env entries are a literal value or field references.
    assert_eq!(api.env_key_refs.len(), 2);
    let debugger = &pod.ephemeral_containers[0];
    assert_eq!(debugger.env_key_refs.len(), 1);
    assert_eq!(debugger.env_key_refs[0].name.as_str(), "debug-token");
}

#[test]
fn pod_list_keeps_good_items_and_records_bad_ones() {
    let json = common::fixture_as_json(POD_LIST);
    let mut interner = Interner::new();
    let list = decode_pod_list(&json, &mut interner).unwrap();

    let names: Vec<&str> = list
        .items
        .iter()
        .map(|pod| pod.meta.name.as_str())
        .collect();
    assert_eq!(names, ["web-0", "web-1"]);
    assert_eq!(list.resource_version.as_deref(), Some("48213"));

    let undecoded = |namespace: &str, name: &str, code: Code, json_path: &str| Undecoded {
        kind: Kind::Pod,
        namespace: Some(Sym::new(namespace)),
        name: Some(Sym::new(name)),
        api_version: None,
        code,
        json_path: json_path.to_string(),
    };
    assert_eq!(
        list.undecoded,
        [
            undecoded("shop", "bad-uid", Code::DecodeInvalidUid, "metadata.uid"),
            undecoded(
                "shop",
                "bad-restart-count",
                Code::DecodeInvalidValue,
                "status.containerStatuses[0].restartCount"
            ),
            undecoded(
                "payments",
                "bad-finished-at",
                Code::DecodeInvalidTimestamp,
                "status.initContainerStatuses[0].lastState.terminated.finishedAt"
            ),
        ]
    );
}

#[test]
fn strings_are_interned_across_pods() {
    let json = common::fixture_as_json(POD_LIST);
    let mut interner = Interner::new();
    let list = decode_pod_list(&json, &mut interner).unwrap();
    let (first, second) = (&list.items[0], &list.items[1]);
    let first_namespace = first.meta.namespace.as_ref().unwrap();
    let second_namespace = second.meta.namespace.as_ref().unwrap();
    assert!(same_allocation(first_namespace, second_namespace));
    let first_node = first.node_name.as_ref().unwrap();
    let second_node = second.node_name.as_ref().unwrap();
    assert!(same_allocation(first_node, second_node));
}

#[test]
fn decode_errors_never_quote_the_value() {
    let json = r#"{"metadata":{"name":"a"},"status":{"containerStatuses":[{"restartCount":"kd-witness"}]}}"#;
    let mut interner = Interner::new();
    let error = decode_pod(json, &mut interner).unwrap_err();
    assert_eq!(
        error,
        DecodeError::new(
            Code::DecodeInvalidValue,
            "status.containerStatuses[0].restartCount"
        )
    );
    let undecoded = Undecoded::from_failure(Kind::Pod, json, &error, &mut interner);
    for output in [
        format!("{error:?}"),
        error.to_string(),
        format!("{undecoded:?}"),
    ] {
        assert!(!output.contains("kd-witness"), "{output}");
    }
}

#[test]
fn invalid_condition_time_reports_its_json_path() {
    let json = r#"{"metadata":{"name":"a"},"status":{"conditions":[
        {"type":"PodScheduled","status":"True"},
        {"type":"Ready","status":"False","lastTransitionTime":"soon"}]}}"#;
    let error = decode_pod(json, &mut Interner::new()).unwrap_err();
    assert_eq!(
        error,
        DecodeError::new(
            Code::DecodeInvalidTimestamp,
            "status.conditions[1].lastTransitionTime"
        )
    );
}

#[test]
fn missing_name_is_a_missing_field() {
    let json = r#"{"kind":"Pod","metadata":{"namespace":"shop"}}"#;
    let error = decode_pod(json, &mut Interner::new()).unwrap_err();
    assert_eq!(
        error,
        DecodeError::new(Code::DecodeMissingField, "metadata.name")
    );
}

#[test]
fn invalid_json_is_reported() {
    let mut interner = Interner::new();
    let error = decode_pod(r#"{"kind":"Pod","metadata":"#, &mut interner).unwrap_err();
    assert_eq!(error.code, Code::DecodeInvalidJson);
    let error = decode_pod_list("42", &mut interner).unwrap_err();
    assert_eq!(error.code, Code::DecodeInvalidValue);
    let error = decode_pod_list(r#"{"items":["#, &mut interner).unwrap_err();
    assert_eq!(error.code, Code::DecodeInvalidJson);
}

#[test]
fn other_kinds_are_rejected() {
    let mut interner = Interner::new();
    let secret =
        r#"{"kind":"Secret","metadata":{"name":"db"},"data":{"password":"a2Qtd2l0bmVzcw=="}}"#;
    let error = decode_pod(secret, &mut interner).unwrap_err();
    assert_eq!(error, DecodeError::new(Code::DecodeUnexpectedKind, "kind"));
    let kubectl_list =
        r#"{"kind":"List","metadata":{},"items":[{"kind":"Pod","metadata":{"name":"a"}}]}"#;
    assert_eq!(
        decode_pod_list(kubectl_list, &mut interner)
            .unwrap()
            .items
            .len(),
        1
    );
}
