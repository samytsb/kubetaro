//! The Pod decoder never panics, whatever it receives, and it is tolerant: a field sent
//! as JSON `null` reads like a missing field. Fuzzing with cargo-fuzz comes later; these
//! property tests run on every `cargo test`.

use std::sync::OnceLock;

use crate::common;
use kd_core::decode_pod::{decode_pod, decode_pod_list};
use kd_core::model::Interner;
use proptest::prelude::*;
use serde_json::Value;

/// The JSON of `full-pod.yaml`, read once.
fn full_pod_json() -> &'static str {
    static JSON: OnceLock<String> = OnceLock::new();
    JSON.get_or_init(|| common::fixture_as_json("pods/full-pod.yaml"))
}

/// Characters that change the structure of a JSON document.
const JSON_BYTES: &[u8] = b"{}[]\":,0-.en \\";

#[test]
fn every_truncated_pod_is_an_error() {
    let json = full_pod_json();
    let mut interner = Interner::new();
    for end in 0..json.len() {
        if !json.is_char_boundary(end) {
            continue;
        }
        let truncated = &json[..end];
        assert!(
            decode_pod(truncated, &mut interner).is_err(),
            "cut at {end}"
        );
    }
}

proptest! {
    #[test]
    fn corrupted_pod_never_panics(
        position in any::<prop::sample::Index>(),
        replacement in prop::sample::select(JSON_BYTES),
    ) {
        let mut bytes = full_pod_json().as_bytes().to_vec();
        let index = position.index(bytes.len());
        bytes[index] = replacement;
        let corrupted = String::from_utf8_lossy(&bytes);
        let mut interner = Interner::new();
        let _ = decode_pod(&corrupted, &mut interner);
        let list = format!(r#"{{"kind":"PodList","items":[{corrupted},{corrupted}]}}"#);
        let _ = decode_pod_list(&list, &mut interner);
    }

    #[test]
    fn arbitrary_text_never_panics(text in "\\PC{0,256}") {
        let mut interner = Interner::new();
        let _ = decode_pod(&text, &mut interner);
        let _ = decode_pod_list(&text, &mut interner);
    }
}

// ---- null fields ----

/// One member of a JSON object of `full-pod.yaml`.
struct Member {
    /// JSON Pointer of the object that holds the member (`""` for the document).
    parent: String,
    /// Name of the member.
    name: String,
}

impl Member {
    /// JSON Pointer of the member itself (`/spec/containers/0/env`).
    fn pointer(&self) -> String {
        // JSON Pointer escapes `~` as `~0` and `/` as `~1` (annotation and label keys).
        let escaped = self.name.replace('~', "~0").replace('/', "~1");
        format!("{}/{escaped}", self.parent)
    }
}

/// Collects every object member of `value`, depth first, nested ones included.
fn collect_members(value: &Value, pointer: &str, members: &mut Vec<Member>) {
    match value {
        Value::Object(map) => {
            for (name, child) in map {
                let member = Member {
                    parent: pointer.to_string(),
                    name: name.clone(),
                };
                collect_members(child, &member.pointer(), members);
                members.push(member);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                collect_members(child, &format!("{pointer}/{index}"), members);
            }
        }
        _ => {}
    }
}

/// The document with `member` set to `null`.
fn with_null(document: &Value, member: &Member) -> String {
    let mut copy = document.clone();
    let target = copy.pointer_mut(&member.pointer()).expect("member exists");
    *target = Value::Null;
    copy.to_string()
}

/// The document without `member`.
fn without(document: &Value, member: &Member) -> String {
    let mut copy = document.clone();
    let parent = copy.pointer_mut(&member.parent).expect("parent exists");
    parent
        .as_object_mut()
        .expect("parent is an object")
        .remove(&member.name);
    copy.to_string()
}

/// Metadata collections read by the shared sanitizer `model::wire::WireMeta`, which
/// does not accept `null` yet (contract change request).
const WIRE_META_COLLECTIONS: &[&str] = &[
    "/metadata/labels",
    "/metadata/annotations",
    "/metadata/ownerReferences",
    "/metadata/managedFields",
];

/// Members whose `null` (like their absence) rightly rejects the Pod: a Pod needs a name.
const REQUIRED_MEMBERS: &[&str] = &["/metadata", "/metadata/name"];

/// Whether `pointer` is one of `prefixes` or lies inside one of them.
fn is_inside(pointer: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| {
        pointer == *prefix
            || pointer
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// Sets each selected member of `full-pod.yaml` to `null` in turn and returns every case
/// where the decoded result differs from the result without the member, or where the
/// Pod is rejected although the member is not required. Also returns how many members
/// were checked.
fn null_differences(select: impl Fn(&str) -> bool) -> (Vec<String>, usize) {
    let document: Value = serde_json::from_str(full_pod_json()).expect("full-pod.yaml is JSON");
    let mut members = Vec::new();
    collect_members(&document, "", &mut members);

    let mut differences = Vec::new();
    let mut checked = 0;
    for member in &members {
        let pointer = member.pointer();
        if !select(&pointer) {
            continue;
        }
        checked += 1;
        let mut interner = Interner::new();
        let null_result = decode_pod(&with_null(&document, member), &mut interner);
        let missing_result = decode_pod(&without(&document, member), &mut interner);
        if null_result != missing_result {
            differences.push(format!(
                "{pointer}: null gives {:?}, missing gives {:?}",
                null_result.as_ref().err(),
                missing_result.as_ref().err()
            ));
        } else if null_result.is_err() && !REQUIRED_MEMBERS.contains(&pointer.as_str()) {
            differences.push(format!("{pointer}: rejected {:?}", null_result.err()));
        }
    }
    (differences, checked)
}

#[test]
fn a_null_field_reads_like_a_missing_field() {
    let (differences, checked) =
        null_differences(|pointer| !is_inside(pointer, WIRE_META_COLLECTIONS));
    // full-pod.yaml has a few hundred members: make sure the walk saw them.
    assert!(checked > 100, "only {checked} members checked");
    assert!(differences.is_empty(), "\n{}", differences.join("\n"));
}

#[test]
fn a_null_metadata_collection_reads_like_a_missing_one() {
    let (differences, checked) =
        null_differences(|pointer| is_inside(pointer, WIRE_META_COLLECTIONS));
    assert!(checked > 0);
    assert!(differences.is_empty(), "\n{}", differences.join("\n"));
}
