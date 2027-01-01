//! What is asked for, and the page made of it.

use kd_api::compliance::Debtor;
use kd_api::scans::RuleOutcome;
use kd_api::upgrade::GapWhy;

use super::super::{ComplianceBoard, Definitions, Listed, PolicyKinds, gap, read_definitions};
use super::*;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use crate::scans::{Board, Lists, ReportKinds, Wholes, read_lists, read_rules};

/// A server with nothing in any list, but for `answers`.
fn server(answers: Vec<(String, FakeResponse)>) -> FakeApiServer {
    let server = FakeApiServer::new();
    for path in [
        format!("{OLD}/v1/clusterpolicies"),
        format!("{OLD}/v1/policies"),
        format!("{OLD}/v2/policyexceptions"),
        format!("{NEW}/validatingpolicies"),
        format!("{NEW}/namespacedvalidatingpolicies"),
        format!("{NEW}/mutatingpolicies"),
        format!("{NEW}/policyexceptions"),
        format!("{CONSTRAINTS}/k8srequiredlabels"),
        "/apis/templates.gatekeeper.sh/v1/constrainttemplates".to_string(),
        DEPLOYMENTS.to_string(),
    ] {
        server.always(RouteMatch::get(&path), list_of(&[]));
    }
    for (path, answer) in answers {
        server.always(RouteMatch::get(&path), answer);
    }
    server
}

fn paths(server: &FakeApiServer) -> Vec<String> {
    server
        .requests()
        .iter()
        .map(|request| request.path.clone())
        .collect()
}

/// A report about `about` in `shop`, with these results: engine, policy, outcome, message.
fn report(about: (&str, &str), results: &[(&str, &str, &str, &str)]) -> FakeResponse {
    let results: Vec<Value> = results
        .iter()
        .map(|(source, policy, result, message)| {
            json!({"source": source, "policy": policy, "result": result, "message": message,
                "rule": "autogen-team"})
        })
        .collect();
    let group = if about.0 == "Pod" { "v1" } else { "apps/v1" };
    let body = json!({
        "kind": "PolicyReport", "metadata": {"name": "r", "namespace": "shop"},
        "scope": {"apiVersion": group, "kind": about.0, "name": about.1, "namespace": "shop"},
        "results": results,
    });
    FakeResponse::json(200, &body.to_string())
}

/// The columns of reports, after the one the API server puts first: name, object, and how many
/// rules it breaks.
fn heads(rows: &[(&str, (&str, &str), u32)]) -> FakeResponse {
    let columns: Vec<Value> = ["Name", "Kind", "Name", "Pass", "Fail", "Warn", "Error"]
        .iter()
        .map(|name| json!({"name": name, "type": "string"}))
        .collect();
    let rows: Vec<Value> = rows
        .iter()
        .map(|(name, about, fail)| {
            json!({"cells": [name, about.0, about.1, 3, fail, 0, 0], "object": {"metadata":
                {"name": name, "namespace": "shop",
                    "creationTimestamp": "2026-12-26T11:00:00Z"}}})
        })
        .collect();
    let body = json!({"kind": "Table", "metadata": {}, "columnDefinitions": columns,
        "rows": rows});
    FakeResponse::json(200, &body.to_string())
}

/// The reports of Kyverno a server gives: those listed, and the whole ones.
struct Reports {
    board: Board,
    wholes: Wholes,
}

/// Reads the reports of `server`, `most` whole ones of each sort.
async fn reports(server: &FakeApiServer, kinds: &KindList, most: usize) -> Reports {
    let state = shop();
    let lists = read_lists(server, &ReportKinds::of(kinds), &[]).await;
    assert_eq!(lists.missing, []);
    let board = Board::new(&lists, &state, kinds, &[]);
    let mut wholes = Wholes::default();
    let first = [
        board.rules_to_read(&wholes, most),
        board.clean_to_read(&wholes, most),
    ];
    for at in first.concat() {
        let read = read_rules(server, &at).await;
        wholes.rules.insert(at, read);
    }
    Reports { board, wholes }
}

fn page(definitions: &Definitions, reports: &Reports, kinds: &KindList) -> ComplianceReport {
    ComplianceBoard {
        definitions,
        reports: &reports.board,
        wholes: &reports.wholes,
        listed: Listed::Yes,
        kinds,
        namespaces: &[],
        reading_whole: false,
        now: now(),
    }
    .answer()
}

/// A page without a report.
fn plain(definitions: &Definitions, listed: Listed, namespaces: &[String]) -> ComplianceReport {
    let kinds = served(true, true);
    ComplianceBoard {
        definitions,
        reports: &Board::new(&Lists::default(), &shop(), &kinds, namespaces),
        wholes: &Wholes::default(),
        listed,
        kinds: &kinds,
        namespaces,
        reading_whole: false,
        now: now(),
    }
    .answer()
}

fn finding(report: &ComplianceReport, name: &str) -> PolicyFinding {
    report
        .rules
        .iter()
        .find(|rule| rule.key.name == name)
        .unwrap_or_else(|| panic!("no rule {name}"))
        .finding
}

// ---------------------------------------------------------------- what is asked for

#[tokio::test(start_paused = true)]
async fn nothing_is_asked_of_a_cluster_without_the_tools() {
    let server = FakeApiServer::new();
    let kinds = served(false, false);
    assert!(!ComplianceTools::of(&kinds).any());
    let found = read_definitions(&server, &PolicyKinds::of(&kinds), &[]).await;
    assert_eq!(found, Definitions::default());
    assert_eq!(paths(&server), Vec::<String>::new());
}

#[tokio::test(start_paused = true)]
async fn each_tool_alone_is_asked_for_its_own_kinds_only() {
    let both = server(vec![]);
    let only = PolicyKinds::of(&served(false, true));
    read_definitions(&both, &only, &[]).await;
    assert_eq!(
        paths(&both),
        [
            "/apis/templates.gatekeeper.sh/v1/constrainttemplates".to_string(),
            format!("{CONSTRAINTS}/k8srequiredlabels"),
            DEPLOYMENTS.to_string(),
        ]
    );
    let asked = both.requests();
    let labels = asked[2].query_value("labelSelector");
    assert_eq!(labels.as_deref(), Some("gatekeeper.sh/system=yes"));

    let kyverno = server(vec![]);
    read_definitions(&kyverno, &PolicyKinds::of(&served(true, false)), &[]).await;
    let asked = paths(&kyverno);
    assert!(!asked.iter().any(|path| path.contains("gatekeeper")));
    assert!(!asked.iter().any(|path| path.contains("cleanup")));
    assert_eq!(asked.len(), 8, "{asked:?}");
}

#[tokio::test(start_paused = true)]
async fn a_picked_namespace_has_its_own_rules_and_the_ones_of_the_cluster() {
    let server = server(vec![
        (format!("{OLD}/v1/namespaces/shop/policies"), list_of(&[])),
        (
            format!("{NEW}/namespaces/shop/namespacedvalidatingpolicies"),
            list_of(&[]),
        ),
    ]);
    let kinds = PolicyKinds::of(&served(true, false));
    let found = read_definitions(&server, &kinds, &["shop".to_string()]).await;
    assert_eq!(found.missing, []);
    let asked = paths(&server);
    assert!(asked.contains(&format!("{OLD}/v1/clusterpolicies")));
    assert!(asked.contains(&format!("{OLD}/v1/namespaces/shop/policies")));
    assert!(!asked.contains(&format!("{OLD}/v1/policies")));
    // An exception can be in another namespace than what it covers.
    assert!(asked.contains(&format!("{NEW}/policyexceptions")));
}

#[tokio::test(start_paused = true)]
async fn a_right_that_is_missing_is_named_and_the_rest_goes_on() {
    let refused = || FakeResponse::kube_status(403, "Forbidden", "no");
    let server = server(vec![
        (format!("{OLD}/v2/policyexceptions"), refused()),
        (DEPLOYMENTS.to_string(), refused()),
        (
            format!("{OLD}/v1/clusterpolicies"),
            list_of(&[cluster_policy("labels", "Audit")]),
        ),
    ]);
    let kinds = PolicyKinds::of(&served(true, false));
    let found = read_definitions(&server, &kinds, &[]).await;
    assert_eq!(found.len(), 1);
    let gaps: Vec<ComplianceGap> = found
        .missing
        .iter()
        .map(|missing| gap(missing, "prod", Some("alice")))
        .collect();
    let said: Vec<_> = gaps
        .iter()
        .map(|gap| {
            (
                gap.read,
                gap.resource.as_str(),
                gap.why,
                gap.user.as_deref(),
            )
        })
        .collect();
    let why = GapWhy::Forbidden;
    assert_eq!(
        said,
        [
            (
                ComplianceRead::Exceptions,
                "policyexceptions.kyverno.io",
                why,
                Some("alice")
            ),
            (
                ComplianceRead::Engines,
                "deployments.apps",
                why,
                Some("alice")
            ),
        ]
    );
    let command = gaps[0].command.as_deref().expect("a command");
    assert!(
        command.contains("auth can-i list policyexceptions.kyverno.io"),
        "{command}"
    );

    // Whether an exception does something is then not known.
    let report = plain(&found, Listed::Yes, &[]);
    assert_eq!(report.engines[0].exceptions_old, ExceptionPlace::Unknown);
    assert_eq!(report.engines[0].guards, None);
}

/// An empty list was read, one that fails was not.
#[tokio::test(start_paused = true)]
async fn the_rules_say_whether_a_part_of_them_was_read() {
    let parts = [
        format!("{OLD}/v1/clusterpolicies"),
        format!("{OLD}/v1/policies"),
        format!("{OLD}/v2/policyexceptions"),
        format!("{NEW}/validatingpolicies"),
        format!("{NEW}/namespacedvalidatingpolicies"),
        format!("{NEW}/mutatingpolicies"),
        format!("{NEW}/policyexceptions"),
        DEPLOYMENTS.to_string(),
    ];
    let kinds = PolicyKinds::of(&served(true, false));
    for (missing, answered) in [(parts.len(), false), (parts.len() - 1, true), (0, true)] {
        let broken = || FakeResponse::kube_status(500, "InternalError", "etcd is gone");
        let lost = parts[..missing].iter().map(|path| (path.clone(), broken()));
        let server = server(lost.collect());
        let found = read_definitions(&server, &kinds, &[]).await;
        assert_eq!(found.answered, answered, "{missing}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_is_not_a_list_is_not_an_empty_one() {
    let table = json!({"kind": "Table", "metadata": {}, "rows": []}).to_string();
    let path = format!("{OLD}/v1/clusterpolicies");
    let server = server(vec![(path, FakeResponse::json(200, &table))]);
    let found = read_definitions(&server, &PolicyKinds::of(&served(true, false)), &[]).await;
    let missing: Vec<_> = found
        .missing
        .iter()
        .map(|missing| (missing.plural.as_str(), missing.why))
        .collect();
    assert_eq!(missing, [("clusterpolicies", GapWhy::Failed)]);
}

#[tokio::test(start_paused = true)]
async fn the_rules_of_other_namespaces_are_not_those_of_the_one_picked() {
    let mut own = cluster_policy("own", "Audit");
    own["kind"] = json!("Policy");
    own["metadata"]["namespace"] = json!("web");
    let everywhere = cluster_policy("labels", "Audit");
    let server = server(vec![
        (format!("{OLD}/v1/policies"), list_of(&[own])),
        (format!("{OLD}/v1/clusterpolicies"), list_of(&[everywhere])),
    ]);
    let kinds = PolicyKinds::of(&served(true, false));
    let found = read_definitions(&server, &kinds, &[]).await;
    let names = |namespaces: &[String]| {
        let report = plain(&found, Listed::Yes, namespaces);
        let mut names: Vec<String> = report.rules.into_iter().map(|rule| rule.key.name).collect();
        names.sort();
        names
    };
    assert_eq!(names(&[]), ["labels", "own"]);
    assert_eq!(names(&["shop".to_string()]), ["labels"]);

    // The key of each finds its uid, and no other key does.
    let report = plain(&found, Listed::Yes, &[]);
    for rule in &report.rules {
        assert_eq!(found.uid_of(&kinds, &rule.key).as_deref(), Some(UID));
        let mut other = rule.key.clone();
        other.name.push('2');
        assert_eq!(found.uid_of(&kinds, &other), None);
    }
}

// ---------------------------------------------------------------- Kyverno

/// Kyverno with four rules, one of each family broken.
fn kyverno() -> Vec<(String, FakeResponse)> {
    vec![
        (
            format!("{OLD}/v1/clusterpolicies"),
            list_of(&[
                cluster_policy("labels", "Audit"),
                cluster_policy("requests", "Enforce"),
                with(
                    cluster_policy("creation-only", "Audit"),
                    json!({"spec": {"background": false}}),
                ),
            ]),
        ),
        (
            format!("{NEW}/validatingpolicies"),
            list_of(&[
                validating_policy("host", json!(["Deny"])),
                validating_policy("unseen", json!(["Audit"])),
                validating_policy("wrong", json!(["Deny"])),
            ]),
        ),
        (
            format!("{REPORTS}/policyreports"),
            heads(&[
                ("a", ("Deployment", "api"), 2),
                ("b", ("Pod", "api-5d8f7c9b6-xk2lp"), 1),
                ("c", ("Pod", "db-0"), 1),
                ("gone", ("Pod", "old-1"), 4),
                ("fine", ("StatefulSet", "db"), 0),
            ]),
        ),
        (format!("{REPORTS}/clusterpolicyreports"), heads(&[])),
        (
            format!("{REPORTS}/namespaces/shop/policyreports/a"),
            report(
                ("Deployment", "api"),
                &[
                    ("kyverno", "labels", "fail", "the label team is missing"),
                    ("KyvernoValidatingPolicy", "host", "fail", "no host network"),
                    (
                        "KyvernoValidatingPolicy",
                        "wrong",
                        "error",
                        "no such key: team",
                    ),
                    ("falco", "shell", "fail", "a shell"),
                ],
            ),
        ),
        (
            format!("{REPORTS}/namespaces/shop/policyreports/b"),
            report(
                ("Pod", "api-5d8f7c9b6-xk2lp"),
                &[("kyverno", "labels", "fail", "the label team is missing")],
            ),
        ),
        (
            format!("{REPORTS}/namespaces/shop/policyreports/c"),
            report(
                ("Pod", "db-0"),
                &[(
                    "kyverno",
                    "labels",
                    "fail",
                    "token eyJhbGciOiJIUzI1NiJ9.witness.x",
                )],
            ),
        ),
        (
            format!("{REPORTS}/namespaces/shop/policyreports/fine"),
            report(
                ("StatefulSet", "db"),
                &[
                    ("kyverno", "requests", "pass", ""),
                    ("kyverno", "creation-only", "pass", ""),
                    ("KyvernoValidatingPolicy", "unseen", "skip", ""),
                ],
            ),
        ),
    ]
}

#[tokio::test(start_paused = true)]
async fn each_rule_of_kyverno_has_who_breaks_it_or_why_nobody_knows() {
    let kinds = served(true, false);
    let server = server(kyverno());
    let found = read_definitions(&server, &PolicyKinds::of(&kinds), &[]).await;
    let read = reports(&server, &kinds, 100).await;
    let report = page(&found, &read, &kinds);

    let objects = |total: u32| PolicyFinding::Objects { total, whole: true };
    let unknown = PolicyFinding::Unknown;
    // The Deployment and its Pod are one.
    assert_eq!(finding(&report, "labels"), objects(2));
    assert_eq!(finding(&report, "host"), objects(1));
    assert_eq!(
        finding(&report, "requests"),
        PolicyFinding::Respected { at: None }
    );
    assert_eq!(
        finding(&report, "creation-only"),
        unknown(PolicyUnknown::NoBackground)
    );
    // What the engine could not check breaks nothing, and nobody owes anything for it.
    assert_eq!(
        finding(&report, "wrong"),
        unknown(PolicyUnknown::NotChecked)
    );
    let wrong = report.rules.iter().find(|rule| rule.key.name == "wrong");
    let wrong = wrong.expect("the rule");
    assert_eq!(wrong.objects, []);
    let [api] = wrong.unchecked.as_slice() else {
        panic!("{:?}", wrong.unchecked);
    };
    assert_eq!(
        (api.name.as_str(), &*api.message),
        ("api", "no such key: team")
    );
    let owed = |debtor: &Debtor| debtor.debts.iter().any(|debt| debt.rule == wrong.key);
    assert!(!report.debtors.iter().any(owed));
    // Skipped is not checked.
    assert_eq!(finding(&report, "unseen"), unknown(PolicyUnknown::Skipped));
    let names: Vec<&str> = report
        .rules
        .iter()
        .map(|rule| rule.key.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "host",
            "labels",
            "wrong",
            "creation-only",
            "unseen",
            "requests"
        ]
    );
    assert_eq!((report.rules_total, report.idle), (6, 1));

    // The same by workload: what blocks goes first, and no value goes through.
    let debts: Vec<(&str, Vec<&str>)> = report
        .debtors
        .iter()
        .map(|own| {
            let rules = own.debts.iter().map(|debt| debt.rule.name.as_str());
            (own.name.as_str(), rules.collect())
        })
        .collect();
    assert_eq!(
        debts,
        [("api", vec!["host", "labels"]), ("db", vec!["labels"])]
    );
    assert!(report.debtors.iter().all(|own| own.key.is_some()));
    assert!(!report.debtors_cut);
    assert!(!format!("{report:?}").contains("witness"));

    // What another engine found is there, apart.
    let others: Vec<_> = report
        .others
        .iter()
        .map(|own| own.policy.as_str())
        .collect();
    assert_eq!(others, ["shell"]);
}

#[tokio::test(start_paused = true)]
async fn a_report_can_name_a_rule_without_its_namespace() {
    let own = |name: &str| {
        let mut rule = cluster_policy(name, "Audit");
        rule["kind"] = json!("Policy");
        rule["metadata"]["namespace"] = json!("shop");
        rule
    };
    let kinds = served(true, false);
    let server = server(vec![
        (
            format!("{OLD}/v1/policies"),
            list_of(&[own("labels"), own("requests")]),
        ),
        (
            format!("{REPORTS}/policyreports"),
            heads(&[("a", ("Deployment", "api"), 1)]),
        ),
        (format!("{REPORTS}/clusterpolicyreports"), heads(&[])),
        (
            format!("{REPORTS}/namespaces/shop/policyreports/a"),
            report(
                ("Deployment", "api"),
                &[
                    ("kyverno", "labels", "fail", "the label team is missing"),
                    ("kyverno", "requests", "pass", ""),
                ],
            ),
        ),
    ]);
    let found = read_definitions(&server, &PolicyKinds::of(&kinds), &[]).await;
    let read = reports(&server, &kinds, 100).await;
    let report = page(&found, &read, &kinds);
    let broken = PolicyFinding::Objects {
        total: 1,
        whole: true,
    };
    assert_eq!(finding(&report, "labels"), broken);
    let respected = PolicyFinding::Respected { at: None };
    assert_eq!(finding(&report, "requests"), respected);
}

#[tokio::test(start_paused = true)]
async fn a_rule_is_not_called_respected_before_every_report_is_read() {
    let kinds = served(true, false);
    let server = server(kyverno());
    let found = read_definitions(&server, &PolicyKinds::of(&kinds), &[]).await;
    let read = reports(&server, &kinds, 1).await;
    let report = page(&found, &read, &kinds);
    assert_eq!(report.reports_read.left(), 2);
    let some = PolicyFinding::Objects {
        total: 1,
        whole: false,
    };
    assert_eq!(finding(&report, "labels"), some);
    let left = PolicyFinding::Unknown(PolicyUnknown::NotAllRead);
    assert_eq!(finding(&report, "requests"), left);
    assert!(!report.debtors_cut, "no audit cut its list");

    for (listed, why) in [
        (Listed::NotServed, PolicyUnknown::NoReports),
        (Listed::Reading, PolicyUnknown::Reading),
        (
            Listed::Unread(GapWhy::Forbidden),
            PolicyUnknown::Unread(GapWhy::Forbidden),
        ),
        (Listed::Yes, PolicyUnknown::NoReport),
    ] {
        let report = plain(&found, listed, &[]);
        assert_eq!(finding(&report, "requests"), PolicyFinding::Unknown(why));
    }
}

#[tokio::test(start_paused = true)]
async fn what_a_rule_wrote_before_it_stopped_is_the_past() {
    let kinds = served(true, false);
    let mut answers = kyverno();
    let stopped = with(
        cluster_policy("labels", "Enforce"),
        json!({"status": {"conditions": [
            {"type": "Ready", "status": "False", "reason": "Unsupported"}]}}),
    );
    answers.push((format!("{OLD}/v1/clusterpolicies"), list_of(&[stopped])));
    let server = server(answers);
    let found = read_definitions(&server, &PolicyKinds::of(&kinds), &[]).await;
    let read = reports(&server, &kinds, 100).await;
    let report = page(&found, &read, &kinds);
    let past = PolicyFinding::Unknown(PolicyUnknown::NotApplied);
    assert_eq!(finding(&report, "labels"), past);
    let labels = report.rules.iter().find(|rule| rule.key.name == "labels");
    assert_eq!(labels.expect("the rule").objects, []);
    assert!(report.debtors.iter().all(|own| own.name != "db"));
    assert!(report.others.iter().all(|own| own.policy != "labels"));
}

/// Its reports outlive it for some minutes.
#[tokio::test(start_paused = true)]
async fn a_rule_of_kyverno_that_was_deleted_is_not_one_of_another_tool() {
    let kinds = served(true, false);
    let others = async |answer: FakeResponse| {
        let mut answers = kyverno();
        answers.push((format!("{OLD}/v1/clusterpolicies"), answer));
        let server = server(answers);
        let found = read_definitions(&server, &PolicyKinds::of(&kinds), &[]).await;
        let read = reports(&server, &kinds, 100).await;
        let mut others: Vec<String> = page(&found, &read, &kinds)
            .others
            .into_iter()
            .map(|own| own.policy)
            .collect();
        others.sort();
        others
    };
    let deleted = list_of(&[cluster_policy("requests", "Enforce")]);
    assert_eq!(others(deleted).await, ["shell"]);
    // It may be there: the app could not read the rules.
    let refused = FakeResponse::kube_status(403, "Forbidden", "no");
    assert_eq!(others(refused).await, ["labels", "shell"]);
}

/// The reports left them out: they are not checked, and the page says why when it can.
#[tokio::test(start_paused = true)]
async fn what_an_engine_left_out_is_counted_with_the_exception_it_names() {
    const HOST: &str = "KyvernoValidatingPolicy";
    let skip = "rule is skipped due to policy exception:";
    let exception = |name: &str, spec: Value| {
        json!({"kind": "PolicyException", "metadata": {"name": name, "namespace": "shop",
            "uid": UID}, "spec": spec})
    };
    let mut db = json!({
        "kind": "PolicyReport", "metadata": {"name": "r", "namespace": "shop"},
        "scope": {"apiVersion": "apps/v1", "kind": "StatefulSet", "name": "db",
            "namespace": "shop"},
        "results": [
            {"source": HOST, "policy": "host", "result": "pass"},
            {"source": "kyverno", "policy": "labels", "rule": "team", "result": "skip",
                "properties": {"exceptions": "known"}},
            {"source": "kyverno", "policy": "requests", "rule": "cpu", "result": "skip",
                "message": "preconditions not met"},
            // One part of it was checked.
            {"source": "kyverno", "policy": "parts", "rule": "a", "result": "skip"},
            {"source": "kyverno", "policy": "parts", "rule": "b", "result": "pass"},
        ],
    });
    db["results"][0]["properties"] = Value::Null;
    let of = |about, results: &[(&str, &str, &str, &str)]| report(about, results);
    let ended = format!("{skip} shop/ended");
    // The property has the name alone, the message the namespace too.
    let api = json!({
        "kind": "PolicyReport", "metadata": {"name": "r", "namespace": "shop"},
        "scope": {"apiVersion": "apps/v1", "kind": "Deployment", "name": "api",
            "namespace": "shop"},
        "results": [{"source": HOST, "policy": "host", "result": "skip", "message": ended,
            "properties": {"exceptions": "ended"}}],
    });
    let kinds = served(true, false);
    let policies = ["labels", "requests", "parts"].map(|name| cluster_policy(name, "Audit"));
    let at = |name: &str| format!("{REPORTS}/namespaces/shop/policyreports/{name}");
    let server = server(vec![
        (format!("{OLD}/v1/clusterpolicies"), list_of(&policies)),
        (
            format!("{NEW}/validatingpolicies"),
            list_of(&[validating_policy("host", json!(["Deny"]))]),
        ),
        (
            format!("{NEW}/policyexceptions"),
            list_of(&[
                exception(
                    "ended",
                    json!({"policyRefs": [{"kind": "ValidatingPolicy", "name": "host"}],
                        "expiresAt": "2026-12-01T00:00:00Z"}),
                ),
                // Another one of the same name.
                json!({"kind": "PolicyException", "metadata": {"name": "ended",
                    "namespace": "security", "uid": UID},
                    "spec": {"policyRefs": [{"kind": "ValidatingPolicy", "name": "host"}]}}),
            ]),
        ),
        (
            format!("{OLD}/v2/policyexceptions"),
            list_of(&[exception(
                "known",
                json!({"exceptions": [{"policyName": "labels", "ruleNames": ["*"]}],
                    "match": {"any": []}}),
            )]),
        ),
        (
            format!("{REPORTS}/policyreports"),
            heads(&[
                ("api", ("Deployment", "api"), 0),
                ("pod", ("Pod", "api-5d8f7c9b6-xk2lp"), 0),
                ("gateway", ("Deployment", "api-gateway"), 1),
                ("db", ("StatefulSet", "db"), 0),
                ("gone", ("Pod", "old-1"), 0),
            ]),
        ),
        (format!("{REPORTS}/clusterpolicyreports"), heads(&[])),
        (at("api"), FakeResponse::json(200, &api.to_string())),
        (
            at("pod"),
            of(
                ("Pod", "api-5d8f7c9b6-xk2lp"),
                &[(HOST, "host", "skip", &ended)],
            ),
        ),
        (
            at("gateway"),
            of(
                ("Deployment", "api-gateway"),
                &[
                    (HOST, "host", "skip", &format!("{skip} shop/of-witness")),
                    ("kyverno", "labels", "fail", "the label team is missing"),
                    ("kyverno", "labels", "skip", ""),
                ],
            ),
        ),
        (at("db"), FakeResponse::json(200, &db.to_string())),
        (
            at("gone"),
            of(("Pod", "old-1"), &[(HOST, "host", "skip", &ended)]),
        ),
    ]);
    let found = read_definitions(&server, &PolicyKinds::of(&kinds), &[]).await;
    assert_eq!(found.missing, []);
    let read = reports(&server, &kinds, 100).await;
    let report = page(&found, &read, &kinds);
    let skipped = |name: &str| {
        let rule = report.rules.iter().find(|rule| rule.key.name == name);
        let own = rule.expect("the rule").skipped.iter();
        own.map(|own| (own.objects, own.exception.as_deref(), own.ended))
            .collect::<Vec<_>>()
    };
    // The Deployment and its Pod are one. An exception the app does not know is not named.
    assert_eq!(
        skipped("host"),
        [(1, Some("shop/ended"), true), (1, None, false)]
    );
    assert_eq!(
        finding(&report, "host"),
        PolicyFinding::Respected { at: None }
    );
    assert!(!format!("{report:?}").contains("witness"));
    // What breaks another part of the rule is counted there.
    assert_eq!(skipped("labels"), [(1, Some("shop/known"), false)]);
    assert_eq!(skipped("requests"), [(1, None, false)]);
    assert_eq!(
        finding(&report, "requests"),
        PolicyFinding::Unknown(PolicyUnknown::Skipped)
    );
    assert_eq!(skipped("parts"), []);
}

#[test]
fn an_exception_does_something_only_where_kyverno_takes_it_from() {
    let exception = |group: &str, namespace: &str, spec: Value| {
        let family = PolicyFamily::of_group(group).expect("a family");
        let object = json!({"metadata": {"name": "e", "namespace": namespace,
            "annotations": {"kubernetes.io/description": "until March"}}, "spec": spec});
        super::super::kyverno::read_exception(&object, family).expect("an exception")
    };
    let old = json!({"exceptions": [{"policyName": "labels", "ruleNames": ["*"]},
        {"policyName": "requests", "ruleNames": ["*"]}], "match": {"any": []}});
    let new = json!({"policyRefs": [{"kind": "ValidatingPolicy", "name": "host"}]});
    let ended = with(new.clone(), json!({"expiresAt": "2026-12-01T00:00:00Z"}));
    let of = |args: &[&str]| {
        let deployment = kyverno_deployment("admission-controller", "v1.19.2", args);
        let found = Definitions {
            rules: vec![
                read(&cluster_policy("labels", "Audit")),
                read(&validating_policy("host", json!(["Deny"]))),
            ],
            exceptions: vec![
                exception(KYVERNO_OLD_GROUP, "shop", old.clone()),
                exception(KYVERNO_GROUP, "shop", new.clone()),
                exception(KYVERNO_GROUP, "shop", ended.clone()),
            ],
            engines: vec![super::super::engine::read_engine(
                PolicyTool::Kyverno,
                &[deployment],
            )],
            missing: Vec::new(),
            answered: true,
        };
        let report = plain(&found, Listed::Yes, &[]);
        let of = |name: &str| {
            let rule = report.rules.iter().find(|rule| rule.key.name == name);
            rule.expect("the rule").exceptions.clone()
        };
        (of("labels"), of("host"))
    };
    let (labels, host) = of(&["--enablePolicyException=true"]);
    assert_eq!(
        labels[0].works,
        ExceptionWorks::Off,
        "no namespace is named"
    );
    assert_eq!(labels[0].reason, "until March");
    assert_eq!(labels[0].also_for, ["requests"]);
    assert!(labels[0].key.is_some());
    let works: Vec<_> = host.iter().map(|own| own.works).collect();
    assert_eq!(works, [ExceptionWorks::Yes, ExceptionWorks::Ended]);
    let (labels, host) = of(&["--enablePolicyException", "--exceptionNamespace=security"]);
    assert_eq!(labels[0].works, ExceptionWorks::Elsewhere);
    assert_eq!(host[0].works, ExceptionWorks::Elsewhere);
    let (_, host) = of(&["--enablePolicyException=false"]);
    assert_eq!(host[0].works, ExceptionWorks::Off);
}

// ---------------------------------------------------------------- Gatekeeper

fn violation(kind: &str, namespace: &str, name: &str) -> Value {
    json!({"group": if kind == "Pod" { "" } else { "apps" }, "version": "v1", "kind": kind,
        "namespace": namespace, "name": name, "enforcementAction": "deny",
        "message": "you must provide labels: {\"team\"}"})
}

fn audited(name: &str, total: u32, violations: Value) -> Value {
    with(
        constraint(name, "deny"),
        json!({"status": {"totalViolations": total, "violations": violations}}),
    )
}

/// A restart gives a workload other Pods, which the audit has not seen: those it names are
/// still of that workload.
#[tokio::test(start_paused = true)]
async fn a_pod_that_is_gone_since_the_audit_is_said_by_its_workload() {
    let team = audited(
        "team",
        6,
        json!([
            violation("Deployment", "shop", "api"),
            violation("Pod", "shop", "api-7dd6f5f79b-bktgb"),
            violation("ReplicaSet", "shop", "api-7dd6f5f79b"),
            violation("Pod", "shop", "api-gateway-7dd6f5f79b-bktgb"),
            violation("Pod", "billing", "api-7dd6f5f79b-bktgb"),
            violation("Pod", "shop", "gone-1"),
        ]),
    );
    let server = server(vec![
        (
            "/apis/templates.gatekeeper.sh/v1/constrainttemplates".to_string(),
            list_of(&[template()]),
        ),
        (format!("{CONSTRAINTS}/k8srequiredlabels"), list_of(&[team])),
        (
            DEPLOYMENTS.to_string(),
            list_of(&[gatekeeper_deployment("audit-controller", 1)]),
        ),
    ]);
    let kinds = PolicyKinds::of(&served(false, true));
    let found = read_definitions(&server, &kinds, &[]).await;
    let report = plain(&found, Listed::NotServed, &[]);
    let mut objects: Vec<_> = (report.rules[0].objects.iter())
        .map(|own| {
            let namespace = own.namespace.as_deref().unwrap_or_default();
            (namespace, own.kind.as_str(), own.name.as_str())
        })
        .collect();
    objects.sort_unstable();
    assert_eq!(
        objects,
        [
            ("billing", "Pod", "api-7dd6f5f79b-bktgb"),
            ("shop", "Deployment", "api"),
            ("shop", "Deployment", "api-gateway"),
            ("shop", "Pod", "gone-1"),
        ]
    );
    let debtors = report.debtors.iter().filter(|own| own.name == "api");
    assert_eq!(debtors.count(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_audit_counts_more_violations_than_it_lists() {
    let mut never = constraint("never", "dryrun");
    never["status"] = json!({"byPod": [{"id": "a", "enforced": true}]});
    let team = audited(
        "team",
        134,
        json!([
            violation("Deployment", "shop", "api"),
            violation("Deployment", "shop", "api"),
            violation("Pod", "shop", "db-0"),
            violation("Pod", "shop", "gone-1"),
            violation("Deployment", "billing", "web"),
        ]),
    );
    let server = server(vec![
        (
            "/apis/templates.gatekeeper.sh/v1/constrainttemplates".to_string(),
            list_of(&[template()]),
        ),
        (
            format!("{CONSTRAINTS}/k8srequiredlabels"),
            list_of(&[constraint("fine", "warn"), never, team]),
        ),
        (
            DEPLOYMENTS.to_string(),
            list_of(&[gatekeeper_deployment("audit-controller", 1)]),
        ),
    ]);
    let kinds = PolicyKinds::of(&served(false, true));
    let found = read_definitions(&server, &kinds, &[]).await;
    let report = plain(&found, Listed::NotServed, &[]);
    let audit = Some(at("2026-12-26T11:59:00Z"));
    let violations = PolicyFinding::Violations {
        total: 134,
        listed: 5,
        objects: 4,
        cut: true,
        at: audit,
    };
    assert_eq!(finding(&report, "team"), violations);
    assert_eq!(
        finding(&report, "fine"),
        PolicyFinding::Respected { at: audit }
    );
    let never = PolicyFinding::Unknown(PolicyUnknown::NeverAudited);
    assert_eq!(finding(&report, "never"), never);
    assert!(report.debtors_cut, "the list by workload is not whole");
    assert_eq!(report.engines[0].looks, Some(true));

    let team = &report.rules[0];
    assert_eq!(
        (team.key.name.as_str(), team.title.as_str()),
        ("team", "Required labels")
    );
    let objects: Vec<_> = team
        .objects
        .iter()
        .map(|own| (own.kind.as_str(), own.name.as_str(), own.outcome))
        .collect();
    assert_eq!(
        objects,
        [
            ("Deployment", "web", RuleOutcome::Fail),
            ("Deployment", "api", RuleOutcome::Fail),
            ("Pod", "gone-1", RuleOutcome::Fail),
            ("StatefulSet", "db", RuleOutcome::Fail),
        ]
    );
    let own = &team.exceptions[0];
    assert_eq!((own.key.as_ref(), own.works), (None, ExceptionWorks::Yes));

    // In one namespace only what is listed can be counted.
    let here = plain(&found, Listed::NotServed, &["billing".to_string()]);
    let one = PolicyFinding::Violations {
        total: 1,
        listed: 1,
        objects: 1,
        cut: true,
        at: audit,
    };
    assert_eq!(finding(&here, "team"), one);
    let none = plain(&found, Listed::NotServed, &["other".to_string()]);
    assert_eq!(none.namespaces, ["other"]);
    let cut = PolicyFinding::Unknown(PolicyUnknown::ListCut);
    assert_eq!(finding(&none, "team"), cut, "not listed is not respected");
}

/// The limit of the audit can be raised far over the rows of the page.
#[test]
fn the_objects_of_an_audit_are_all_counted() {
    let violations: Vec<Value> = (0..130)
        .map(|at| violation("Deployment", "shop", &format!("api-{at}")))
        .collect();
    let found = Definitions {
        rules: vec![read(&audited("team", 130, json!(violations)))],
        ..Definitions::default()
    };
    let report = plain(&found, Listed::NotServed, &[]);
    assert_eq!(report.rules[0].objects.len(), 100);
    assert_eq!(
        report.rules[0].finding,
        PolicyFinding::Violations {
            total: 130,
            listed: 130,
            objects: 130,
            cut: false,
            at: Some(at("2026-12-26T11:59:00Z")),
        }
    );
}

#[test]
fn a_workload_is_said_with_everything_the_audit_has_against_it() {
    let says = |kind: &str, name: &str, message: &str| {
        with(violation(kind, "shop", name), json!({"message": message}))
    };
    let rule = audited(
        "requests",
        6,
        json!([
            says("Deployment", "api", "main has no cpu request"),
            says("Deployment", "api", "main has no memory request"),
            says("Deployment", "api", "main has no cpu request"),
            says("Pod", "db-0", "main has no cpu request"),
            says("Pod", "api-5d8f7c9b6-xk2lp", "main has no cpu request"),
            says("Pod", "api-5d8f7c9b6-9zq4m", "main has no cpu request"),
        ]),
    );
    let found = Definitions {
        rules: vec![read(&rule)],
        ..Definitions::default()
    };
    let report = plain(&found, Listed::NotServed, &[]);
    let said: Vec<(&str, &str)> = report.rules[0]
        .objects
        .iter()
        .map(|own| (own.name.as_str(), own.message.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            (
                "api",
                "main has no cpu request · main has no memory request"
            ),
            ("db", "main has no cpu request"),
        ]
    );
    assert_eq!(report.rules[0].finding.count(), 6, "its own number");
}

#[test]
fn a_rule_in_the_namespace_of_its_engine_is_told() {
    let mut own = cluster_policy("own", "Audit");
    own["kind"] = json!("Policy");
    own["metadata"]["namespace"] = json!("kyverno");
    let mut other = own.clone();
    other["metadata"]["namespace"] = json!("shop");
    let engine = kyverno_deployment("admission-controller", "v1.19.2", &[]);
    let found = Definitions {
        rules: vec![read(&own), read(&other)],
        exceptions: Vec::new(),
        engines: vec![super::super::engine::read_engine(
            PolicyTool::Kyverno,
            &[engine],
        )],
        missing: Vec::new(),
        answered: true,
    };
    let report = plain(&found, Listed::Yes, &[]);
    let told: Vec<_> = report
        .rules
        .iter()
        .map(|rule| (rule.key.namespace.as_deref(), rule.in_engine))
        .collect();
    assert_eq!(told, [(Some("kyverno"), true), (Some("shop"), false)]);
}
