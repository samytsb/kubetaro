//! The chain JSON against its published schema `schema/why.v1.json`: no field outside
//! the schema, codes from the registry, no free text outside raw messages, and raw
//! messages copied from the cluster only.
//!
//! The schema is checked by a small validator written here. It knows only the keywords
//! the schema uses, and fails on any other keyword, so it never skips a rule silently.

use std::collections::BTreeSet;

use crate::common;
use kd_api::codes::CodeFamily;
use kd_api::{ChainDocument, Code, ObjectKey};
use kd_core::chain::compute_chain;
use kd_core::model::pod::ContainerState;
use kd_core::model::{State, StateFixture};
use serde_json::{Map, Value};

/// Keywords that only document the schema.
const ANNOTATIONS: &[&str] = &["$schema", "$id", "title", "description", "$defs"];

/// The only `pattern` of the schema: dotted codes.
const CODE_PATTERN: &str = "^[a-z]+\\.[a-z_]+$";

fn published_schema() -> Value {
    let path =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schema/why.v1.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_str(&text).expect("the schema is valid JSON")
}

/// Every case of the chain fixture folder: its state, start and `now`.
fn fixture_cases() -> Vec<(String, StateFixture, ObjectKey)> {
    let folder = common::fixture_path("chain");
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .expect("chain fixture folder")
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let file_name = entry.file_name().to_string_lossy().to_string();
            file_name
                .strip_suffix(".state.yaml")
                .map(|name| name.to_string())
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let fixture = common::state_fixture(&format!("chain/{name}.state.yaml"));
            let expected: Value = serde_saphyr::from_str(&common::read_fixture(&format!(
                "chain/{name}.expected.yaml"
            )))
            .expect("expected YAML");
            let start: ObjectKey =
                serde_json::from_value(expected["start"].clone()).expect("start key");
            (name, fixture, start)
        })
        .collect()
}

fn documents() -> Vec<(String, State, ChainDocument)> {
    fixture_cases()
        .into_iter()
        .map(|(name, fixture, start)| {
            let now = fixture.now;
            let state = fixture.into_state();
            let document = compute_chain(&state, &start, now);
            (name, state, document)
        })
        .collect()
}

// ---- The validator ----

fn resolve<'a>(root: &'a Value, reference: &str) -> &'a Value {
    let pointer = reference
        .strip_prefix('#')
        .unwrap_or_else(|| panic!("only local references: {reference}"));
    root.pointer(pointer)
        .unwrap_or_else(|| panic!("unknown reference {reference}"))
}

fn type_matches(expected: &str, value: &Value) -> bool {
    match expected {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "integer" => value.is_i64() || value.is_u64(),
        other => panic!("unknown type {other}"),
    }
}

/// `^[a-z]+\.[a-z_]+$` without a regex crate.
fn is_dotted_code(text: &str) -> bool {
    let Some((family, name)) = text.split_once('.') else {
        return false;
    };
    let family_ok = !family.is_empty() && family.chars().all(|c| c.is_ascii_lowercase());
    let name_ok = !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '_');
    family_ok && name_ok
}

/// Validates `value` against `schema`; pushes one line per error.
fn validate(root: &Value, schema: &Value, value: &Value, path: &str, errors: &mut Vec<String>) {
    let Some(keywords) = schema.as_object() else {
        panic!("schema at {path} is not an object");
    };
    for (keyword, argument) in keywords {
        match keyword.as_str() {
            "$ref" => {
                let target = resolve(root, argument.as_str().expect("string $ref"));
                validate(root, target, value, path, errors);
            }
            "type" => {
                let allowed: Vec<&str> = match argument {
                    Value::String(single) => vec![single.as_str()],
                    Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
                    _ => panic!("bad type at {path}"),
                };
                if !allowed.iter().any(|kind| type_matches(kind, value)) {
                    errors.push(format!("{path}: expected type {allowed:?}, got {value}"));
                }
            }
            "const" => {
                if value != argument {
                    errors.push(format!("{path}: expected {argument}, got {value}"));
                }
            }
            "enum" => {
                let choices = argument.as_array().expect("enum array");
                if !choices.contains(value) {
                    errors.push(format!("{path}: {value} not in {argument}"));
                }
            }
            "minimum" => {
                let minimum = argument.as_i64().expect("integer minimum");
                if value.as_i64().is_some_and(|number| number < minimum) {
                    errors.push(format!("{path}: {value} below {minimum}"));
                }
            }
            "pattern" => {
                assert_eq!(argument, CODE_PATTERN, "update is_dotted_code");
                if value.as_str().is_some_and(|text| !is_dotted_code(text)) {
                    errors.push(format!("{path}: {value} is not a dotted code"));
                }
            }
            "required" => {
                for name in argument.as_array().expect("required array") {
                    let name = name.as_str().expect("required name");
                    if value
                        .as_object()
                        .is_some_and(|object| !object.contains_key(name))
                    {
                        errors.push(format!("{path}: missing field {name}"));
                    }
                }
            }
            "properties" => validate_properties(root, argument, value, path, errors),
            "additionalProperties" => {
                validate_additional(root, keywords, argument, value, path, errors);
            }
            "items" => {
                for (index, item) in value.as_array().into_iter().flatten().enumerate() {
                    validate(root, argument, item, &format!("{path}[{index}]"), errors);
                }
            }
            "oneOf" => {
                let branches = argument.as_array().expect("oneOf array");
                let matching = branches
                    .iter()
                    .filter(|branch| {
                        let mut branch_errors = Vec::new();
                        validate(root, branch, value, path, &mut branch_errors);
                        branch_errors.is_empty()
                    })
                    .count();
                if matching != 1 {
                    errors.push(format!("{path}: {matching} oneOf branches match {value}"));
                }
            }
            other if ANNOTATIONS.contains(&other) => {}
            other => panic!("the validator does not know keyword {other} (at {path})"),
        }
    }
}

fn validate_properties(
    root: &Value,
    properties: &Value,
    value: &Value,
    path: &str,
    errors: &mut Vec<String>,
) {
    let Some(object) = value.as_object() else {
        return;
    };
    for (name, property_schema) in properties.as_object().expect("properties object") {
        if let Some(field) = object.get(name) {
            validate(
                root,
                property_schema,
                field,
                &format!("{path}.{name}"),
                errors,
            );
        }
    }
}

fn validate_additional(
    root: &Value,
    keywords: &Map<String, Value>,
    additional: &Value,
    value: &Value,
    path: &str,
    errors: &mut Vec<String>,
) {
    let Some(object) = value.as_object() else {
        return;
    };
    let declared: BTreeSet<&str> = keywords
        .get("properties")
        .and_then(Value::as_object)
        .map(|properties| properties.keys().map(String::as_str).collect())
        .unwrap_or_default();
    for (name, field) in object {
        if declared.contains(name.as_str()) {
            continue;
        }
        match additional {
            Value::Bool(false) => {
                errors.push(format!("{path}: field {name} is outside the schema"))
            }
            Value::Bool(true) => {}
            schema => validate(root, schema, field, &format!("{path}.{name}"), errors),
        }
    }
}

fn schema_errors(value: &Value) -> Vec<String> {
    let root = published_schema();
    let mut errors = Vec::new();
    validate(&root, &root, value, "$", &mut errors);
    errors
}

// ---- Tests ----

#[test]
fn every_fixture_document_matches_the_published_schema() {
    for (name, _, document) in documents() {
        let value = serde_json::to_value(&document).expect("serializable");
        let errors = schema_errors(&value);
        assert!(errors.is_empty(), "case {name}: {errors:#?}");
    }
}

#[test]
fn a_field_outside_the_schema_is_refused() {
    let (_, _, document) = documents()
        .into_iter()
        .find(|(name, _, _)| name == "key-missing-sync-failed-env")
        .expect("case");
    let mut value = serde_json::to_value(&document).expect("serializable");
    value["field_from_the_future"] = Value::Bool(true);
    value["nodes"][0]["secret_value"] = Value::String("a2Qtd2l0bmVzcw==".to_string());
    let errors = schema_errors(&value);
    assert_eq!(errors.len(), 2, "{errors:#?}");
    assert!(
        errors
            .iter()
            .all(|error| error.contains("outside the schema"))
    );
}

#[test]
fn documents_round_trip_byte_identical() {
    for (name, _, document) in documents() {
        let json = serde_json::to_string(&document).expect("serializable");
        let back: ChainDocument = serde_json::from_str(&json).expect("readable");
        assert_eq!(back, document, "case {name}");
        let again = serde_json::to_string(&back).expect("serializable");
        assert_eq!(again, json, "case {name}");
    }
}

#[test]
fn every_code_is_known_and_of_its_family() {
    let check = |code: Code, family: CodeFamily, name: &str| {
        assert_ne!(code, Code::Unknown, "case {name}");
        assert_eq!(code.family(), family, "case {name}: {code}");
    };
    for (name, _, document) in documents() {
        for node in &document.nodes {
            check(node.reason, CodeFamily::Reason, &name);
            if let Some(rule) = node.rule {
                check(rule, CodeFamily::Rule, &name);
            }
        }
        for edge in &document.edges {
            check(edge.code, CodeFamily::Edge, &name);
        }
        for track in &document.tracks {
            check(track.rule, CodeFamily::Rule, &name);
        }
        for fix in &document.fixes {
            check(fix.code, CodeFamily::Fix, &name);
        }
    }
}

/// Every string leaf outside `raw_message`, with its JSON path.
fn string_leaves(value: &Value, path: &str, leaves: &mut Vec<(String, String)>) {
    match value {
        Value::String(text) => leaves.push((path.to_string(), text.clone())),
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                string_leaves(item, &format!("{path}[{index}]"), leaves);
            }
        }
        Value::Object(fields) => {
            for (name, field) in fields {
                if name != "raw_message" {
                    string_leaves(field, &format!("{path}.{name}"), leaves);
                }
            }
        }
        _ => {}
    }
}

/// Outside raw messages, the document holds codes, names, keys and statuses only,
/// never a sentence. No such string contains a space.
#[test]
fn no_free_text_outside_raw_messages() {
    for (name, _, document) in documents() {
        let value = serde_json::to_value(&document).expect("serializable");
        let mut leaves = Vec::new();
        string_leaves(&value, "$", &mut leaves);
        for (path, text) in leaves {
            assert!(
                !text.chars().any(char::is_whitespace),
                "case {name}: free text at {path}: {text:?}"
            );
        }
    }
}

/// Every raw message the cluster sent, as the state keeps it (already sanitized).
fn cluster_messages(state: &State) -> BTreeSet<String> {
    let mut messages = BTreeSet::new();
    for pod in state.pods.values() {
        messages.extend(pod.message.as_ref().map(|m| m.as_str().to_string()));
        let statuses = pod
            .container_statuses
            .iter()
            .chain(pod.init_container_statuses.iter());
        for status in statuses {
            if let ContainerState::Waiting {
                message: Some(message),
                ..
            } = &status.state
            {
                messages.insert(message.as_str().to_string());
            }
        }
        let conditions = pod.conditions.iter();
        messages
            .extend(conditions.filter_map(|c| c.message.as_ref().map(|m| m.as_str().to_string())));
    }
    for external_secret in state.external_secrets.values() {
        let conditions = external_secret.status.conditions.iter();
        messages
            .extend(conditions.filter_map(|c| c.message.as_ref().map(|m| m.as_str().to_string())));
    }
    for store in state.secret_stores.values() {
        let conditions = store.conditions.iter();
        messages
            .extend(conditions.filter_map(|c| c.message.as_ref().map(|m| m.as_str().to_string())));
    }
    for event in state.events.values() {
        if let Some(message) = &event.message {
            messages.insert(message.as_str().to_string());
        }
    }
    messages
}

#[test]
fn raw_messages_come_from_the_cluster_only() {
    for (name, state, document) in documents() {
        let known = cluster_messages(&state);
        for node in &document.nodes {
            if let Some(message) = &node.raw_message {
                assert!(known.contains(message), "case {name}: {message:?}");
            }
        }
    }
}
