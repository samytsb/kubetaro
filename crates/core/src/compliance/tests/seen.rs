//! What real clusters gave: Kyverno 1.19.2 and 1.20.0 and Gatekeeper 3.24.0 on a throwaway
//! cluster, 2026-12-26, cut to what is read. Anything here was seen, not read in a source.

use kd_api::compliance::PolicyTool;

use super::super::{ComplianceBoard, Listed, PolicyKinds, read_definitions, refused_by};
use super::*;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use crate::scans::{Board, ReportKinds, Wholes, read_lists, read_rules};

fn mutating_policy() -> Value {
    json!({
        "apiVersion": "policies.kyverno.io/v1", "kind": "MutatingPolicy",
        "metadata": metadata("kd-it-new-mutate"),
        "spec": {
            "evaluation": {"admission": {"enabled": true}},
            "matchConstraints": {"resourceRules": [{"apiGroups": [""], "apiVersions": ["v1"],
                "operations": ["CREATE", "UPDATE"], "resources": ["configmaps"]}]},
            "mutations": [{"patchType": "ApplyConfiguration", "applyConfiguration":
                {"expression": "Object{metadata: Object.metadata{labels: {'seen': 'yes'}}}"}}],
        },
        "status": {"conditionStatus": {"ready": true, "message": "", "conditions": [
            {"type": "WebhookConfigured", "status": "True"}]}},
    })
}

/// The answer of a cluster of Kyverno with these rules of the second family and this report,
/// about the Deployment `api`.
async fn answer(rules: &[(&str, Value)], results: Value) -> ComplianceReport {
    let kinds = served(true, false);
    let server = FakeApiServer::new();
    for path in [
        format!("{OLD}/v1/clusterpolicies"),
        format!("{OLD}/v1/policies"),
        format!("{OLD}/v2/policyexceptions"),
        format!("{NEW}/validatingpolicies"),
        format!("{NEW}/namespacedvalidatingpolicies"),
        format!("{NEW}/mutatingpolicies"),
        format!("{NEW}/policyexceptions"),
        format!("{REPORTS}/clusterpolicyreports"),
        DEPLOYMENTS.to_string(),
    ] {
        server.always(RouteMatch::get(&path), list_of(&[]));
    }
    for (plural, rule) in rules {
        let path = format!("{NEW}/{plural}");
        server.always(RouteMatch::get(&path), list_of(std::slice::from_ref(rule)));
    }
    let columns: Vec<Value> = ["Name", "Kind", "Name", "Pass", "Fail", "Warn", "Error"]
        .iter()
        .map(|name| json!({"name": name, "type": "string"}))
        .collect();
    let table = json!({
        "kind": "Table", "metadata": {},
        "columnDefinitions": columns,
        "rows": [{"cells": ["5f1c", "Deployment", "api", 1, 1, 0, 0], "object": {"metadata":
            {"name": "5f1c", "namespace": "shop", "creationTimestamp": "2026-12-26T11:00:00Z"}}}],
    });
    let reports = format!("{REPORTS}/policyreports");
    server.always(
        RouteMatch::get(&reports),
        FakeResponse::json(200, &table.to_string()),
    );
    let report = json!({
        "kind": "PolicyReport", "metadata": {"name": "5f1c", "namespace": "shop"},
        "scope": {"apiVersion": "apps/v1", "kind": "Deployment", "name": "api",
            "namespace": "shop"},
        "results": results,
    });
    server.always(
        RouteMatch::get(&format!("{REPORTS}/namespaces/shop/policyreports/5f1c")),
        FakeResponse::json(200, &report.to_string()),
    );
    let definitions = read_definitions(&server, &PolicyKinds::of(&kinds), &[]).await;
    let lists = read_lists(&server, &ReportKinds::of(&kinds).about_rules(), &[]).await;
    let board = Board::new(&lists, &shop(), &kinds, &[]);
    let mut wholes = Wholes::default();
    for at in board.rules_to_read(&wholes, 10) {
        let read = read_rules(&server, &at).await;
        wholes.rules.insert(at, read);
    }
    ComplianceBoard {
        definitions: &definitions,
        reports: &board,
        wholes: &wholes,
        listed: Listed::Yes,
        kinds: &kinds,
        namespaces: &[],
        reading_whole: false,
        now: now(),
    }
    .answer()
}

/// 1.20 writes `fail` for an object that a rule has not changed yet, and `rule: validation`
/// where 1.19 wrote no rule.
#[tokio::test(start_paused = true)]
async fn an_object_that_a_rule_has_not_changed_yet_breaks_nothing() {
    let report = answer(
        &[
            ("mutatingpolicies", mutating_policy()),
            (
                "validatingpolicies",
                validating_policy("host", json!(["Audit"])),
            ),
        ],
        json!([
            {"source": "KyvernoMutatingPolicy", "policy": "kd-it-new-mutate", "result": "fail",
                "message": "mutation is not applied"},
            {"source": "KyvernoValidatingPolicy", "policy": "host", "rule": "validation",
                "result": "fail", "message": "the network of the Node is not for Pods"},
        ]),
    )
    .await;
    let rule = |name: &str| {
        let mut rules = report.rules.iter();
        rules.find(|rule| rule.key.name == name).expect("the rule")
    };
    let changes = rule("kd-it-new-mutate");
    assert_eq!(changes.does, PolicyDoes::Changes);
    assert_eq!(
        changes.finding,
        PolicyFinding::Unknown(PolicyUnknown::ChecksNothing)
    );
    assert_eq!(changes.objects, []);
    assert_eq!(rule("host").finding.count(), 1);
    let debts: Vec<&str> = report.debtors[0]
        .debts
        .iter()
        .map(|debt| debt.rule.name.as_str())
        .collect();
    assert_eq!((report.debtors_total, debts), (1, vec!["host"]));
    assert_eq!(report.others, [], "each result has its rule");
    // The second family names what it looks at by its plural.
    assert_eq!(rule("host").targets.kinds, ["Pod"]);
}

/// A rule whose engine cannot read what it is about: its webhook is there all the same.
#[test]
fn a_rule_without_its_rights_is_not_ready_and_says_which() {
    let mut policy = validating_policy("kd-it-new-no-right", json!(["Audit"]));
    let why = "Policy is not ready for reporting, missing permissions: list kd-it.invalid/v1, \
               Resource=widgets: .";
    policy["status"] = json!({"autogen": {}, "generated": false, "conditionStatus": {
        "ready": false, "message": "", "conditions": [
            {"type": "RBACPermissionsGranted", "status": "False", "reason": "Failed",
                "message": why},
            {"type": "WebhookConfigured", "status": "True", "reason": "Succeeded",
                "message": "Webhook configured."}]}});
    assert_eq!(
        read(&policy).health,
        PolicyHealth::NotReady(why.to_string())
    );
}

#[test]
fn the_refusals_of_both_tools_name_their_rules() {
    let named = |message: &str| -> Vec<(PolicyTool, String)> {
        let rules = refused_by(message).into_iter();
        rules.map(|rule| (rule.tool, rule.name)).collect()
    };
    let old = "admission webhook \"validate.kyverno.svc-fail\" denied the request: \n\nresource \
               ConfigMap/kd-it-samples/refused-old was blocked due to the following policies \n\n\
               kd-it-old-mixed:\n  refused-label: The label kd-it-refuse is not allowed.\n";
    let new = "admission webhook \"vpol.validate.kyverno.svc-fail-1f916731\" denied the request: \
               Policy kd-it-new-deny failed: The label kd-it-refuse is not allowed.";
    let gatekeeper = "admission webhook \"validation.gatekeeper.sh\" denied the request: \
                      [kd-it-deny] the object must have the labels {\"team\"}";
    for (message, tool, name) in [
        (old, PolicyTool::Kyverno, "kd-it-old-mixed"),
        (new, PolicyTool::Kyverno, "kd-it-new-deny"),
        (gatekeeper, PolicyTool::Gatekeeper, "kd-it-deny"),
    ] {
        assert_eq!(named(message), [(tool, name.to_string())]);
    }
}
