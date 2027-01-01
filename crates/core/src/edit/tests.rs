use kd_api::edit::{EditChangeKind, MAX_DRAFT_BYTES};
use kd_api::resources::ResourceId;
use serde_json::json;

use super::*;
use crate::yaml::yaml_tab_with_base;

fn deployment() -> Value {
    json!({
        "apiVersion": "apps/v1",
        "kind": "Deployment",
        "metadata": {
            "name": "api",
            "namespace": "payments",
            "uid": "0b7c1d4e-0000-4000-8000-000000000002",
            "resourceVersion": "4711",
            "labels": {"app": "api", "app.kubernetes.io/name": "api"},
            "annotations": {
                "kubectl.kubernetes.io/last-applied-configuration": "{\"spec\":{}}",
                "kubernetes.io/description": "payments api"
            },
            "managedFields": [{"manager": "kubectl"}]
        },
        "spec": {
            "replicas": 3,
            "template": {"spec": {"containers": [{"name": "app", "image": "api:1"}]}}
        },
        "status": {"replicas": 3}
    })
}

fn kind() -> Kind {
    Kind::Resource(ResourceId::of("apps", "deployments"))
}

fn tab(object: &Value) -> (String, EditBase) {
    let (text, base) = yaml_tab_with_base(kind(), &object.to_string()).expect("valid JSON");
    (text.as_str().to_string(), base)
}

fn refusal(base: &EditBase, draft: &str) -> EditRefusal {
    match plan_edit(base, draft) {
        Ok(plan) => panic!("accepted: {:?}", plan.patch),
        Err(refusal) => refusal,
    }
}

#[test]
fn the_tab_text_reads_back_as_the_object_shown() {
    let (text, base) = tab(&deployment());
    // The text and the base agree: the unchanged text is no change.
    assert_eq!(refusal(&base, &text).code, Code::EditNoChange);
    for hidden in ["managedFields", "last-applied-configuration"] {
        assert!(!text.contains(hidden), "{text}");
    }
    assert_eq!(base.uid(), Some("0b7c1d4e-0000-4000-8000-000000000002"));
    assert_eq!(base.resource_version(), Some("4711"));
    assert_eq!(
        base.group_version(),
        Some(("apps".to_string(), "v1".to_string()))
    );
    assert_eq!(format!("{base:?}"), "EditBase(Resource)");
}

#[test]
fn a_change_gives_a_merge_patch_with_the_uid_and_the_resource_version() {
    let (text, base) = tab(&deployment());
    let draft = text
        .replace("replicas: 3\n  template", "replicas: 5\n  template")
        .replace("    app: api\n", "    app: api\n    tier: web\n");
    let plan = plan_edit(&base, &draft).expect("a valid edit");
    assert_eq!(
        plan.patch,
        json!({
            "metadata": {
                "labels": {"tier": "web"},
                "resourceVersion": "4711",
                "uid": "0b7c1d4e-0000-4000-8000-000000000002"
            },
            "spec": {"replicas": 5}
        })
    );
    assert_eq!(
        plan.changes,
        vec![
            EditChange {
                path: "metadata.labels.tier".to_string(),
                kind: EditChangeKind::Added,
                before: None,
                after: Some("web".to_string()),
                masked: false,
            },
            EditChange {
                path: "spec.replicas".to_string(),
                kind: EditChangeKind::Changed,
                before: Some("3".to_string()),
                after: Some("5".to_string()),
                masked: false,
            },
        ]
    );
    assert_eq!(plan.more, 0);
    assert_eq!(format!("{plan:?}"), "EditPlan(2 changes, 0 more)");
}

#[test]
fn a_removed_key_is_null_and_a_list_is_written_whole() {
    let (text, base) = tab(&deployment());
    let draft = text
        .replace("    app.kubernetes.io/name: api\n", "")
        .replace("image: api:1", "image: api:2");
    let plan = plan_edit(&base, &draft).expect("a valid edit");
    assert_eq!(
        plan.patch.pointer("/metadata/labels"),
        Some(&json!({"app.kubernetes.io/name": null}))
    );
    assert_eq!(
        plan.patch.pointer("/spec/template/spec/containers"),
        Some(&json!([{"name": "app", "image": "api:2"}]))
    );
    assert_eq!(
        plan.changes[0].path,
        r#"metadata.labels["app.kubernetes.io/name"]"#
    );
    assert_eq!(plan.changes[0].kind, EditChangeKind::Removed);
    // The popup goes down into the list: what changes, and not the whole list twice.
    assert_eq!(
        plan.changes[1..],
        [EditChange {
            path: "spec.template.spec.containers[app].image".to_string(),
            kind: EditChangeKind::Changed,
            before: Some("api:1".to_string()),
            after: Some("api:2".to_string()),
            masked: false,
        }]
    );
}

/// A text that becomes a number reads the same: the popup writes both as they are in the YAML.
#[test]
fn a_value_that_changes_its_type_alone_is_told_apart() {
    let object = json!({
        "apiVersion": "example.com/v1",
        "kind": "Tool",
        "metadata": {"name": "tool", "uid": "u-tool", "resourceVersion": "7"},
        "spec": {"port": "8080", "level": "8"}
    });
    let kind = Kind::Resource(ResourceId::of("example.com", "tools"));
    let (text, base) = yaml_tab_with_base(kind, &object.to_string()).expect("valid JSON");
    let draft = (text.as_str())
        .replace("\"8080\"", "8080")
        .replace("\"8\"", "9");
    let plan = plan_edit(&base, &draft).expect("a valid edit");
    let shown: Vec<_> = (plan.changes.iter())
        .map(|change| (change.before.as_deref(), change.after.as_deref()))
        .collect();
    assert_eq!(
        shown,
        [(Some("8"), Some("9")), (Some("\"8080\""), Some("8080")),]
    );
}

/// Two long values that begin the same are shown around what differs.
#[test]
fn a_change_far_in_a_long_text_is_shown() {
    let long = "a".repeat(300);
    let (args, file) = (format!("--{long}=old"), format!("{long}\nlevel: old\n"));
    let object = json!({
        "apiVersion": "example.com/v1",
        "kind": "Tool",
        "metadata": {"name": "tool", "uid": "u-tool", "resourceVersion": "7"},
        "spec": {"args": [args], "file": file}
    });
    let kind = Kind::Resource(ResourceId::of("example.com", "tools"));
    let (text, base) = yaml_tab_with_base(kind, &object.to_string()).expect("valid JSON");
    let draft = text
        .as_str()
        .replace("=old", "=new")
        .replace("level: old", "level: new");
    let plan = plan_edit(&base, &draft).expect("a valid edit");
    let paths: Vec<&str> = (plan.changes.iter())
        .map(|change| change.path.as_str())
        .collect();
    assert_eq!(paths, ["spec.args", "spec.file"]);
    for change in &plan.changes {
        let before = change.before.as_deref().expect("a value before");
        let after = change.after.as_deref().expect("a value after");
        assert!(
            before.contains("old") && after.contains("new"),
            "{change:?}"
        );
        assert!(before.starts_with('…') && after.starts_with('…'));
        assert!(before.chars().count() <= MAX_CHANGE_VALUE_CHARS + 2);
    }
}

#[test]
fn removing_the_annotations_never_removes_the_hidden_ones() {
    let (text, base) = tab(&deployment());
    let draft = text.replace(
        "  annotations:\n    kubernetes.io/description: payments api\n",
        "",
    );
    assert_ne!(draft, text, "{text}");
    let plan = plan_edit(&base, &draft).expect("a valid edit");
    assert_eq!(
        plan.patch.pointer("/metadata/annotations"),
        Some(&json!({"kubernetes.io/description": null}))
    );
}

#[test]
fn the_identity_and_the_lock_stay() {
    let (text, base) = tab(&deployment());
    for (from, to, path) in [
        (
            "name: api\n  namespace",
            "name: web\n  namespace",
            "metadata.name",
        ),
        (
            "namespace: payments",
            "namespace: other",
            "metadata.namespace",
        ),
        ("kind: Deployment", "kind: StatefulSet", "kind"),
        ("apiVersion: apps/v1", "apiVersion: apps/v2", "apiVersion"),
        (
            "resourceVersion: \"4711\"",
            "resourceVersion: \"1\"",
            "metadata.resourceVersion",
        ),
        ("uid: \"0b7c1d4e", "uid: \"1b7c1d4e", "metadata.uid"),
    ] {
        let draft = text.replace(from, to);
        assert_ne!(draft, text, "{from}");
        let refused = refusal(&base, &draft);
        assert_eq!(refused.code, Code::EditIdentityChanged, "{from}");
        assert_eq!(
            refused.params.get(param::JSON_PATH).map(String::as_str),
            Some(path)
        );
    }
    // Removing the lock is refused too: the draft must come from the read it shows.
    let draft = text
        .replace("  resourceVersion: \"4711\"\n", "")
        .replace("replicas: 3\n  template", "replicas: 4\n  template");
    let refused = refusal(&base, &draft);
    assert_eq!(refused.code, Code::EditIdentityChanged);
    assert_eq!(
        refused.params.get(param::JSON_PATH).map(String::as_str),
        Some("metadata.resourceVersion")
    );
}

#[test]
fn a_draft_that_is_not_one_yaml_mapping_gives_a_line_never_its_text() {
    let (_, base) = tab(&deployment());
    let refused = refusal(&base, "spec:\n  replicas: [kd-witness\n");
    assert_eq!(refused.code, Code::EditInvalidYaml);
    assert!(refused.params.contains_key(param::LINE), "{refused:?}");
    assert!(!format!("{refused:?}").contains("kd-witness"));
    assert_eq!(refusal(&base, "- a\n- b\n").code, Code::EditInvalidYaml);
    let duplicate = "spec:\n  replicas: 1\n  replicas: 2\n";
    assert_eq!(refusal(&base, duplicate).code, Code::EditInvalidYaml);
    let huge = "a".repeat(MAX_DRAFT_BYTES + 1);
    assert_eq!(refusal(&base, &huge).code, Code::DetailTooLarge);
}

#[test]
fn a_list_or_a_key_the_tab_showed_cleaned_is_never_written() {
    let mut object = deployment();
    object["spec"]["template"]["spec"]["containers"][0]["args"] = json!(["--name=a\u{202e}b"]);
    object["metadata"]["labels"]["bad\u{7}key"] = json!("x");
    let (text, base) = tab(&object);
    assert!(!text.contains('\u{202e}'), "{text}");
    // The container list holds a cleaned string: changing the list is refused.
    let draft = text.replace("image: api:1", "image: api:2");
    let refused = refusal(&base, &draft);
    assert_eq!(refused.code, Code::EditLossyList);
    assert_eq!(
        refused.params.get(param::JSON_PATH).map(String::as_str),
        Some("spec.template.spec.containers")
    );
    // The key shown is not the key read: removing it is refused too.
    let draft = text.replace("    badkey: x\n", "");
    assert_ne!(draft, text, "{text}");
    assert_eq!(refusal(&base, &draft).code, Code::EditLossyList);
    // Another field still goes.
    let draft = text.replace("replicas: 3\n  template", "replicas: 2\n  template");
    assert!(plan_edit(&base, &draft).is_ok());
}

#[test]
fn a_string_the_tab_showed_cleaned_is_never_written() {
    let config_map = json!({
        "apiVersion": "v1", "kind": "ConfigMap",
        "metadata": {"name": "app", "namespace": "payments", "uid": "cm-1", "resourceVersion": "3"},
        "data": {
            "script": "echo one\r\necho two\r\n",
            "banner": "\u{1b}[31mred\u{1b}[0m \u{202e}text",
            "plain": "value"
        }
    });
    let kind = Kind::Resource(ResourceId::of("", "configmaps"));
    let (text, base) = yaml_tab_with_base(kind, &config_map.to_string()).expect("valid JSON");
    let text = text.as_str();
    assert!(!text.contains('\r') && !text.contains('\u{1b}'), "{text}");
    assert!(
        text.contains("script: \"echo one\\necho two\\n\""),
        "{text}"
    );
    // One word changed in a string shown without its CRs: refused, nothing to send.
    let draft = text.replace("echo one", "echo uno");
    assert_ne!(draft, text);
    let refused = refusal(&base, &draft);
    assert_eq!(refused.code, Code::EditLossyList);
    assert_eq!(
        refused.params.get(param::JSON_PATH).map(String::as_str),
        Some("data.script")
    );
    // The same for a string shown without its escapes and bidi marks.
    let draft = text.replace("red", "blue");
    assert_ne!(draft, text);
    let refused = refusal(&base, &draft);
    assert_eq!(refused.code, Code::EditLossyList);
    assert_eq!(
        refused.params.get(param::JSON_PATH).map(String::as_str),
        Some("data.banner")
    );
    // A string shown as read still goes, alone in the patch.
    let draft = text.replace("plain: value", "plain: other");
    let plan = plan_edit(&base, &draft).expect("a valid edit");
    assert_eq!(
        plan.patch,
        json!({
            "data": {"plain": "other"},
            "metadata": {"resourceVersion": "3", "uid": "cm-1"}
        })
    );
}

#[test]
fn a_secret_edit_masks_its_values() {
    let secret = json!({
        "apiVersion": "v1", "kind": "Secret",
        "metadata": {"name": "db", "namespace": "payments", "uid": "u-1", "resourceVersion": "9"},
        "data": {"password": "a2Qtd2l0bmVzcw=="},
        "type": "Opaque"
    });
    let (text, base) = yaml_tab_with_base(Kind::Secret, &secret.to_string()).expect("valid JSON");
    let text = text.as_str();
    let draft = text.replace("a2Qtd2l0bmVzcw==", "bmV3");
    let plan = plan_edit(&base, &draft).expect("a valid edit");
    assert_eq!(
        plan.changes,
        vec![EditChange {
            path: "data.password".to_string(),
            kind: EditChangeKind::Changed,
            before: None,
            after: None,
            masked: true,
        }]
    );
    assert_eq!(plan.patch.pointer("/data/password"), Some(&json!("bmV3")));
    assert!(!format!("{plan:?}{base:?}").contains("a2Qtd2l0bmVzcw"));
    let added = format!("{text}stringData:\n  token: kd-witness\n");
    let plan = plan_edit(&base, &added).expect("a valid edit");
    assert!(plan.changes.iter().all(|change| change.masked));
    assert!(
        !serde_json::to_string(&plan.changes)
            .unwrap_or_default()
            .contains("kd-witness")
    );
}

#[test]
fn a_request_is_one_merge_patch_on_the_object_path() {
    let request = EditRequest {
        group: "apps".to_string(),
        version: "v1".to_string(),
        plural: "deployments".to_string(),
        namespace: Some("payments".to_string()),
        name: "api".to_string(),
        kind_name: "Deployment".to_string(),
        secret: false,
        dry_run: true,
        patch: json!({"spec": {"replicas": 5}}),
    };
    let built = request.build().expect("a valid request");
    assert_eq!(built.method(), http::Method::PATCH);
    assert_eq!(
        built.uri().to_string(),
        "/apis/apps/v1/namespaces/payments/deployments/api?dryRun=All&fieldValidation=Strict"
    );
    assert_eq!(
        built
            .headers()
            .get(http::header::CONTENT_TYPE)
            .map(|value| value.as_bytes()),
        Some(&b"application/merge-patch+json"[..])
    );
    assert_eq!(
        built
            .headers()
            .get(http::header::ACCEPT)
            .map(|value| value.as_bytes()),
        Some(&b"application/json"[..])
    );
    assert_eq!(built.body().as_slice(), br#"{"spec":{"replicas":5}}"#);
    assert!(!format!("{request:?}").contains("replicas"));
    let real = EditRequest {
        dry_run: false,
        ..request.clone()
    };
    assert_eq!(
        real.build().map(|built| built.uri().to_string()),
        Some(
            "/apis/apps/v1/namespaces/payments/deployments/api?fieldValidation=Strict".to_string()
        )
    );
    for bad in ["../x", "a/b", "a?b"] {
        let bad = EditRequest {
            name: bad.to_string(),
            ..request.clone()
        };
        assert!(bad.build().is_none());
    }
}

#[test]
fn an_error_answer_keeps_its_causes_and_a_secret_answer_its_fields_only() {
    let body = json!({
        "kind": "Status",
        "message": "Deployment.apps \"api\" is invalid: spec.replicas: Invalid value: -1",
        "details": {"causes": [
            {"reason": "FieldValueInvalid", "message": "Invalid value: -1\u{202e}", "field": "spec.replicas"}
        ]}
    });
    let answer = request::status_answer(body.to_string().as_bytes(), false).expect("a Status");
    assert!(answer.message.is_some());
    assert_eq!(answer.causes.len(), 1);
    assert_eq!(answer.causes[0].field.as_deref(), Some("spec.replicas"));
    assert_eq!(
        answer.causes[0].message.as_deref(),
        Some("Invalid value: -1")
    );
    let secret = request::status_answer(body.to_string().as_bytes(), true).expect("a Status");
    assert_eq!(secret.message, None);
    assert_eq!(secret.causes[0].message, None);
    assert_eq!(
        secret.causes[0].reason.as_deref(),
        Some("FieldValueInvalid")
    );
}

/// A webhook quotes the address it could not read, and the API server the value it refuses.
#[test]
fn a_refusal_shows_no_account_of_an_address() {
    let body = json!({
        "kind": "Status",
        "message": "admission webhook \"check.test\" denied the request: \
                    Get \"https://bot:kd-witness@repo.test/x?key=kd-witness\": 403",
        "details": {"causes": [{
            "reason": "FieldValueInvalid",
            "message": "Invalid value: \"https://bot:kd-witness@repo.test/x\"",
            "field": "spec.url"
        }]}
    });
    let answer = request::status_answer(body.to_string().as_bytes(), false).expect("a Status");
    assert_eq!(
        answer.message.as_deref(),
        Some(
            "admission webhook \"check.test\" denied the request: Get \"https://repo.test/x?…\": 403"
        )
    );
    assert_eq!(
        answer.causes[0].message.as_deref(),
        Some("Invalid value: \"https://repo.test/x\"")
    );
}

/// Seen on a real cluster (Gatekeeper 3.24.0), beside what the API server says of a missing
/// right, of a quota and of the security of the Pods.
#[test]
fn only_a_right_that_is_missing_is_a_missing_right() {
    use http::StatusCode;

    let read_as = |status: u16, kind: &str, message: &str| {
        let body = json!({"kind": kind, "message": message, "code": status}).to_string();
        let status = StatusCode::from_u16(status).expect("a status");
        refusal_status(status, body.as_bytes()).as_u16()
    };
    let rule = "admission webhook \"validation.gatekeeper.sh\" denied the request: [kd-it-deny] \
                the object must have the labels {\"team\"}";
    assert_eq!(read_as(403, "Status", rule), 400);
    let silent = "admission webhook \"x.example.com\" denied the request without explanation";
    assert_eq!(read_as(403, "Status", silent), 400);
    for message in [
        "pods \"api\" is forbidden: exceeded quota: small, requested: pods=1, used: pods=2, \
         limited: pods=2",
        "pods \"api\" is forbidden: violates PodSecurity \"restricted:latest\": \
         allowPrivilegeEscalation != false",
        "roles.rbac.authorization.k8s.io \"r\" is forbidden: user \"jane\" (groups=[]) is \
         attempting to grant RBAC permissions not currently held",
        "admission webhook \"x\" denied the request: forbidden: User \"jane\" cannot do that",
        "admission webhook \"x\" is forbidden",
    ] {
        assert_eq!(read_as(403, "Status", message), 400, "{message}");
    }
    for (status, message) in [
        (400, rule),
        (500, rule),
        (
            403,
            "deployments.apps \"api\" is forbidden: User \"jane\" cannot patch resource \
             \"deployments\" in API group \"apps\" in the namespace \"payments\"",
        ),
        // A name is free text for the server: only its own words count.
        (
            403,
            "pods is forbidden: User \"admission webhook \"x\" denied the request\" cannot list",
        ),
        (
            403,
            "forbidden: User \"jane\" cannot get path \"/logs\": RBAC: no rule",
        ),
        (403, ""),
    ] {
        assert_eq!(read_as(status, "Status", message), status, "{message}");
    }
    assert_eq!(read_as(403, "Pod", rule), 403);
    assert_eq!(
        refusal_status(StatusCode::FORBIDDEN, b"<html>").as_u16(),
        403
    );
}
