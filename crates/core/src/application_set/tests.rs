//! Why an ApplicationSet makes nothing, or not what was expected, and the Applications it made.

use kd_api::key::ObjectKey;
use serde_json::{Value, json};

use super::*;

const AT: &str = "2026-12-25T09:30:00Z";
const START: i64 = 1_798_191_000_000;

fn read(set: &Value) -> ApplicationSetDepth {
    read_holding(set, false)
}

/// `made`: the app holds an Application that belongs to `set`.
fn read_holding(set: &Value, made: bool) -> ApplicationSetDepth {
    depth(set, made, &|group, kind, namespace, name| {
        assert_eq!((group, kind), (GROUP, "Application"));
        Some(ObjectKey::namespaced(
            Kind::Resource(ResourceId::of(GROUP, "applications")),
            namespace.expect("a namespace"),
            name,
        ))
    })
}

fn set(status: Value) -> Value {
    json!({
        "metadata": {"name": "shop", "namespace": "argocd"},
        "spec": {
            "generators": [{"git": {
                "repoURL": "https://bot:s3cret@git.example.com/envs.git", "revision": "main",
                "directories": [{"path": "envs/*"}, {"path": "envs/old", "exclude": true}],
                "values": {"password": "s3cret"},
            }}],
            "template": {"spec": {"project": "shop"}},
            "syncPolicy": {"applicationsSync": "create-update"},
        },
        "status": status,
    })
}

fn failing(reason: &str, message: &str) -> Value {
    json!([
        {"type": "ErrorOccurred", "status": "True", "reason": reason, "message": message,
            "lastTransitionTime": AT},
        {"type": "ParametersGenerated", "status": "False", "reason": "ErrorOccurred",
            "message": message, "lastTransitionTime": AT},
    ])
}

fn fine() -> Value {
    json!([
        {"type": "ErrorOccurred", "status": "False", "reason": "ApplicationSetUpToDate",
            "message": "All applications have been generated successfully",
            "lastTransitionTime": AT},
        {"type": "ResourcesUpToDate", "status": "True", "reason": "ApplicationSetUpToDate",
            "lastTransitionTime": AT},
    ])
}

fn made(name: &str, sync: &str, health: &str) -> Value {
    json!({"group": "argoproj.io", "version": "v1alpha1", "kind": "Application", "name": name,
        "namespace": "argocd", "status": sync, "health": {"status": health}})
}

#[test]
fn a_failure_says_which_part_failed_and_what_argo_cd_wrote() {
    for (reason, why) in [
        ("ApplicationGenerationFromParamsError", SetWhy::Generator),
        ("RenderTemplateParamsError", SetWhy::Template),
        ("ApplicationValidationError", SetWhy::Invalid),
        ("CreateApplicationError", SetWhy::Write),
        ("UpdateApplicationError", SetWhy::Write),
        ("SyncApplicationError", SetWhy::Write),
        ("SomethingNew", SetWhy::Error),
    ] {
        let read = read(&set(json!({"conditions": failing(
            reason, "Get \"https://bot:s3cret@git.example.com/envs.git\": 401"
        )})));
        assert_eq!(read.why, Some(why), "{reason}");
        assert!(why.fails());
        assert_eq!(read.reason.as_deref(), Some(reason));
        assert_eq!(
            read.message.as_deref(),
            Some("Get \"https://git.example.com/envs.git\": 401")
        );
        assert_eq!(read.since, Some(START));
    }
}

/// What it made before stays, and is still shown.
#[test]
fn a_failure_keeps_the_applications_made_before() {
    let read = read(&set(json!({
        "conditions": failing("ApplicationGenerationFromParamsError", "no"),
        "resources": [made("shop-prod", "Synced", "Healthy")],
    })));
    assert_eq!(read.why, Some(SetWhy::Generator));
    assert_eq!(read.applications.len(), 1);
}

#[test]
fn no_error_and_no_application_is_said() {
    let empty = read(&set(json!({"conditions": fine()})));
    assert_eq!((empty.why, empty.since), (Some(SetWhy::Empty), Some(START)));
    assert_eq!(empty.count(), 0);
    let unseen = read(&set(json!({})));
    assert_eq!(unseen.why, Some(SetWhy::NotSeen));
}

/// Argo CD writes no list at all when a set made nothing: only an Application of the set tells
/// that this Argo CD writes none.
#[test]
fn a_set_without_a_list_made_nothing_unless_the_app_holds_one_of_its_applications() {
    let failed = failing("ApplicationGenerationFromParamsError", "no");
    for conditions in [fine(), failed] {
        let set = set(json!({"conditions": conditions}));
        assert!(read(&set).listed, "{conditions}");
        assert!(!read_holding(&set, true).listed, "{conditions}");
    }
    let old = read_holding(&set(json!({"conditions": fine()})), true);
    assert_eq!(old.why, None, "it made one: it is not empty");
}

#[test]
fn the_message_of_an_application_loses_the_secrets_of_its_addresses() {
    let mut shop = made("shop-prod", "Unknown", "Unknown");
    shop["health"]["message"] =
        json!("git https://bot:witness@git.example.com/x.git?a=1: Bearer kd-witness-token");
    let read = read(&set(json!({"conditions": fine(), "resources": [shop]})));
    assert_eq!(
        read.applications[0].message.as_deref(),
        Some("git https://git.example.com/x.git?… Bearer [redacted]")
    );
}

#[test]
fn its_applications_come_the_worst_first_with_a_key() {
    let read = read(&set(json!({
        "conditions": fine(),
        "resourcesCount": 5,
        "resources": [
            made("shop-a", "Synced", "Healthy"),
            made("shop-b", "Synced", "Degraded"),
            made("shop-c", "OutOfSync", "Healthy"),
        ],
    })));
    assert_eq!(read.why, None);
    let names: Vec<&str> = read
        .applications
        .iter()
        .map(|application| application.name.as_str())
        .collect();
    assert_eq!(names, ["shop-b", "shop-c", "shop-a"]);
    assert!(
        read.applications
            .iter()
            .all(|application| application.key.is_some())
    );
    // Argo CD wrote three of the five.
    assert_eq!((read.more, read.count(), read.listed), (2, 5, true));
    assert_eq!(read.project.as_deref(), Some("shop"));
    assert_eq!(read.policy.as_deref(), Some("create-update"));
}

/// Argo CD writes `Unknown` when it cannot read the repository of an Application.
#[test]
fn an_application_nobody_can_judge_comes_before_the_healthy_ones() {
    let read = read(&set(json!({
        "conditions": fine(),
        "resources": [
            made("shop-a", "Synced", "Healthy"),
            made("shop-b", "Unknown", "Healthy"),
            made("shop-c", "Synced", "Unknown"),
            made("shop-d", "Synced", "Progressing"),
        ],
    })));
    let names: Vec<&str> = read
        .applications
        .iter()
        .map(|application| application.name.as_str())
        .collect();
    assert_eq!(names, ["shop-d", "shop-b", "shop-c", "shop-a"]);
}

fn rolling(status: Value) -> Value {
    let mut set = set(status);
    set["spec"]["strategy"] = json!({"type": "RollingSync", "rollingSync": {"steps": [
        {"matchExpressions": [{"key": "env", "operator": "In", "values": ["dev"]}]},
        {"matchExpressions": [{"key": "env", "operator": "In", "values": ["prod", "dr"]}],
            "maxUpdate": "25%"},
    ]}});
    set
}

#[test]
fn a_progressive_sync_says_which_step_waits() {
    let read = read(&rolling(json!({
        "conditions": fine(),
        "resources": [
            made("dev", "Synced", "Progressing"),
            made("prod", "OutOfSync", "Healthy"),
            made("lab", "OutOfSync", "Healthy"),
        ],
        "applicationStatus": [
            {"application": "dev", "status": "Progressing", "step": "1"},
            {"application": "prod", "status": "Waiting", "step": "2",
                "message": "Application is out of date"},
            // Argo CD 3: no step takes it.
            {"application": "lab", "status": "Waiting", "step": "-1"},
        ],
    })));
    assert_eq!(read.why, Some(SetWhy::Waiting));
    assert_eq!(read.steps[1].labels, ["env in (prod, dr)"]);
    assert_eq!(read.steps[1].at_a_time.as_deref(), Some("25%"));
    let of = |name: &str| {
        let held = read.applications.iter().find(|held| held.name == name);
        held.map(|held| (held.step, held.state))
    };
    assert_eq!(of("dev"), Some((Some(1), Some(StepState::Progressing))));
    assert_eq!(of("prod"), Some((Some(2), Some(StepState::Waiting))));
    assert_eq!(of("lab"), Some((None, Some(StepState::Waiting))));
    assert_eq!(read.current_step(), Some(1));
    assert!(!read.steps_off);
}

/// The steps are written but the controller runs without them: it syncs all at once.
#[test]
fn steps_the_controller_does_not_follow_are_said() {
    let status = json!({
        "conditions": fine(), "resources": [made("dev", "Synced", "Healthy")],
    });
    assert!(read(&rolling(status.clone())).steps_off);
    assert!(!read(&set(status)).steps_off);
}

#[test]
fn a_generator_shows_what_it_reads_and_no_value() {
    let mut nested = set(json!({}));
    let git = nested["spec"]["generators"][0].clone();
    nested["spec"]["generators"] = json!([
        {"matrix": {"generators": [
            git,
            {"list": {"elements": [{"token": "s3cret"}, {"token": "s3cret"}]}},
        ]}, "selector": {"matchLabels": {"env": "prod"}}},
        {"clusters": {"selector": {"matchLabels": {"env": "prod"}}}},
        {"pullRequest": {"github": {"owner": "acme", "repo": "shop",
            "tokenRef": {"secretName": "gh", "key": "token"}}}},
    ]);
    let read = read(&nested);
    let shown: Vec<(&str, Option<&str>, bool)> = read
        .generators
        .iter()
        .map(|held| (held.kind.as_str(), held.source.as_deref(), held.nested))
        .collect();
    assert_eq!(
        shown,
        [
            ("matrix", None, false),
            ("git", Some("https://git.example.com/envs.git"), true),
            ("list", None, true),
            ("clusters", None, false),
            ("pullRequest", Some("github · acme/shop"), false),
        ]
    );
    assert_eq!(read.generators[1].paths, ["envs/*"]);
    assert_eq!(read.generators[2].elements, Some(2));
    assert!(read.generators[0].selected && read.generators[3].selected);
    let all = serde_json::to_string(&read).expect("JSON");
    assert!(!all.contains("s3cret"), "{all}");
}

#[test]
fn the_assistant_reads_no_parameter_of_a_generator() {
    let mut object = set(json!({}));
    object["spec"]["generators"][0]["git"]["repoURL"] = json!("https://git.example.com/envs.git");
    object["spec"]["generators"]
        .as_array_mut()
        .expect("generators")
        .extend([
            json!({"merge": {"generators": [
                {"list": {"elements": [{"token": "s3cret"}]}},
                {"plugin": {"input": {"parameters": {"token": "s3cret"}}, "values": {}}},
            ]}}),
            json!({"list": {"elementsYaml": "- token: s3cret"}}),
        ]);
    object["spec"]["templatePatch"] = json!("password: s3cret");
    assert_eq!(hide_set_values(&mut object), 5);
    assert!(!object.to_string().contains("s3cret"), "{object}");
    // Any other object is left alone, a list of `values` too.
    let mut other = json!({"spec": {"values": ["a"], "elements": ["b"]}});
    assert_eq!(hide_set_values(&mut other), 0);
}

#[test]
fn the_cells_of_the_list() {
    let cells = |status: Value| {
        let set = set(status);
        (status_cell(&set), count_cell(&set))
    };
    assert_eq!(
        cells(json!({"conditions": failing("CreateApplicationError", "no")})),
        (json!("Error"), json!(0))
    );
    assert_eq!(
        cells(json!({"conditions": fine()})),
        (json!("Empty"), json!(0))
    );
    assert_eq!(cells(json!({})), (Value::Null, json!(0)));
    assert_eq!(
        cells(json!({"conditions": fine(), "resources": [made("a", "Synced", "Healthy")]})),
        (json!("Up to date"), json!(1))
    );
}
