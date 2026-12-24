//! The reading of a text of manifests: its documents, its lists, the lines of its errors,
//! and what is not an object.

use kd_api::codes::param;
use kd_api::create::MAX_CREATE_OBJECTS;
use kd_api::edit::MAX_DRAFT_BYTES;
use kd_api::{Code, Params};
use serde_json::json;

use super::{Manifest, ManifestRefusal, SERVER_FIELDS, read_manifests};

fn read(text: &str) -> Vec<Manifest> {
    read_manifests(text).unwrap_or_else(|refusals| panic!("{refusals:?}"))
}

/// The line, the code and the line said of every refusal.
fn refused(text: &str) -> Vec<(Option<u32>, Code, Option<String>)> {
    let refusals = read_manifests(text).expect_err("refused");
    refusals
        .into_iter()
        .map(|refusal| {
            let said = refusal.params.get(param::LINE).cloned();
            (refusal.line, refusal.code, said)
        })
        .collect()
}

#[test]
fn the_documents_keep_the_line_they_start_at() {
    let text = "# The shop\n%YAML 1.2\n---\n\napiVersion: v1\nkind: Namespace\nmetadata:\n  \
                name: shop\n--- # the api\napiVersion: apps/v1\nkind: Deployment\nmetadata:\n  \
                name: api\n  namespace: shop\n---\n# nothing\n---\n...\n";
    for text in [text.to_string(), text.replace('\n', "\r\n")] {
        let manifests = read(&text);
        let seen: Vec<_> = manifests
            .iter()
            .map(|manifest| {
                (
                    manifest.line,
                    manifest.group.as_str(),
                    manifest.version.as_str(),
                    manifest.kind_name.as_str(),
                    manifest.namespace.as_deref(),
                    manifest.name.as_str(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (5, "", "v1", "Namespace", None, "shop"),
                (10, "apps", "v1", "Deployment", Some("shop"), "api"),
            ]
        );
    }
}

/// `---` inside a block of text is text: it does not start its line.
#[test]
fn a_mark_inside_a_block_of_text_is_text() {
    let manifests = read(
        "\u{feff}apiVersion: v1\nkind: ConfigMap\nmetadata: {name: notes}\ndata:\n  a: |\n    \
         ---\n    b\n  c: '---'\n",
    );
    assert_eq!(manifests.len(), 1);
    assert_eq!(
        manifests[0].object["data"],
        json!({"a": "---\nb\n", "c": "---"})
    );
}

#[test]
fn the_values_are_the_ones_kubectl_reads() {
    let manifests = read(
        "apiVersion: v1\nkind: Pod\nmetadata: {name: api}\nspec:\n  volumes:\n  - name: keys\n    \
         secret: {secretName: keys, defaultMode: 0400}\n  hostNetwork: true\n",
    );
    assert_eq!(
        manifests[0]
            .object
            .pointer("/spec/volumes/0/secret/defaultMode"),
        Some(&json!(256))
    );
    assert_eq!(
        manifests[0].object.pointer("/spec/hostNetwork"),
        Some(&json!(true))
    );
}

#[test]
fn a_list_stands_for_its_items() {
    let manifests = read(
        "apiVersion: v1\nkind: List\nitems:\n- {apiVersion: v1, kind: ConfigMap, metadata: {name: \
         a}}\n- {apiVersion: v1, kind: ConfigMap, metadata: {generateName: b-}}\n",
    );
    let seen: Vec<_> = manifests
        .iter()
        .map(|manifest| (manifest.name.as_str(), manifest.generated, manifest.line))
        .collect();
    assert_eq!(seen, [("a", false, 1), ("b-", true, 1)]);
    // A kind that ends with "List" and has no items is an object like another.
    let custom = read("{apiVersion: acme.io/v1, kind: AllowList, metadata: {name: a}}");
    assert_eq!(custom[0].kind_name, "AllowList");
}

/// The YAML of an object that was read creates it again elsewhere.
#[test]
fn what_the_server_writes_is_left_out() {
    let manifests = read(
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: a\n  uid: u\n  resourceVersion: \
         '4'\n  creationTimestamp: null\n  generation: 2\n  managedFields: []\n  selfLink: /a\n  \
         labels: {app: a}\n",
    );
    assert_eq!(
        manifests[0].object["metadata"],
        json!({"name": "a", "labels": {"app": "a"}})
    );
    assert_eq!(SERVER_FIELDS.len(), 6);
}

/// The lines are the ones of the whole text, and every document is read.
#[test]
fn an_error_names_the_line_of_the_text() {
    let text = "apiVersion: v1\nkind: ConfigMap\nmetadata: {name: a}\n---\napiVersion: v1\nkind: \
                ConfigMap\nkind: Secret\n---\nkind: Pod\nmetadata: {name: b}\n---\n- 1\n";
    let refusals = refused(text);
    assert_eq!(refusals.len(), 3, "{refusals:?}");
    assert_eq!(refusals[0].1, Code::EditInvalidYaml);
    let line = refusals[0].0.expect("a line");
    assert!((6..=7).contains(&line), "{refusals:?}");
    assert_eq!(refusals[0].2, Some(line.to_string()));
    assert_eq!(refusals[1], (Some(9), Code::CreateNotAnObject, None));
    assert_eq!(refusals[2], (Some(12), Code::CreateNotAnObject, None));
}

#[test]
fn an_empty_text_and_a_text_too_long_are_refused() {
    for text in ["", "\n\n", "# only words\n---\n---\n", "--- null\n"] {
        assert_eq!(refused(text), [(None, Code::CreateEmpty, None)], "{text:?}");
    }
    let long = "#".repeat(MAX_DRAFT_BYTES + 1);
    assert_eq!(refused(&long), [(None, Code::DetailTooLarge, None)]);
    let many = "---\n{apiVersion: v1, kind: ConfigMap, metadata: {name: a}}\n"
        .repeat(MAX_CREATE_OBJECTS + 1);
    assert_eq!(
        read_manifests(&many),
        Err(vec![ManifestRefusal {
            line: None,
            code: Code::CreateTooMany,
            params: Params::from([(param::COUNT.to_string(), MAX_CREATE_OBJECTS.to_string())]),
        }])
    );
}

#[test]
fn a_manifest_never_prints_its_values() {
    let manifests = read(
        "apiVersion: v1\nkind: Secret\nmetadata: {name: db}\nstringData: {password: hunter2}\n",
    );
    let printed = format!("{manifests:?}");
    assert!(
        printed.contains("db") && !printed.contains("hunter2"),
        "{printed}"
    );
}
