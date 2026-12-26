//! The reports of a real Kyverno, on the page of the scans and in the tab of a workload: a rule
//! that is broken, one about Pods that Kyverno copies to what makes them, one the engine
//! cannot compute, an object that breaks nothing; and what the app says when a policy refuses
//! a change.
//!
//! Kyverno has two families of policies: `policies.kyverno.io`, and `kyverno.io`
//! (`ClusterPolicy`), which 1.19 is the last version to apply.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=kyverno` after `tests/kind/it.sh up` and
//! `KD_IT_PULL=1 tests/kind/tools.sh kyverno-1.20` (see `kind_support`); with
//! `KD_IT_TOOLS=kyverno,kyverno-old` after `kyverno-1.19`, the old family too.

mod kind_support;

use std::time::{Duration, Instant};

use kd_api::codes::param;
use kd_api::scans::{
    BrokenRule, FlawSeverity, RuleOutcome, RuleScan, RuleSource, ScansReport, WorkloadScans,
};
use kd_api::{Command, Event, ObjectKey, ProtectedAction};
use kind_support::drive::{
    LONG, Session, accepts, apply, assert_applied, deployment, field, namespace, until, wants,
};
use kind_support::{kubectl, pod};
use serde_json::{Value, json};

const CATEGORY: &str = "Labels of the tests";
const NO_TEAM: &str = "The label team is missing.";
const NO_MEMORY: &str = "A container has no limit of memory.";

/// Between two readings of the reports: Kyverno writes them a few seconds after the objects.
const AGAIN: Duration = Duration::from_secs(5);

/// One family of policies, and two rules written in it: each Deployment has a label `team`,
/// each container of a Pod a limit of memory.
struct Family {
    /// The end of the names.
    name: &'static str,
    policies: fn(&str) -> [Value; 2],
}

const NEW: Family = Family {
    name: "new",
    policies: new_policies,
};

const OLD: Family = Family {
    name: "old",
    policies: old_policies,
};

impl Family {
    /// Those the Kyverno of the cluster applies.
    fn applied() -> Vec<Family> {
        let tools = std::env::var("KD_IT_TOOLS").unwrap_or_default();
        if tools.split(',').any(|name| name == "kyverno-old") {
            vec![NEW, OLD]
        } else {
            vec![NEW]
        }
    }

    fn policy(&self, what: &str) -> String {
        format!("kd-it-{what}-{}", self.name)
    }
}

/// A `ValidatingPolicy` about the objects `plural` of the namespace `ns`.
fn validating(name: &str, ns: &str, about: (&str, &str), rule: (&str, &str)) -> Value {
    let (group, plural) = about;
    let (expression, message) = rule;
    json!({
        "apiVersion": "policies.kyverno.io/v1",
        "kind": "ValidatingPolicy",
        "metadata": {
            "name": name,
            "annotations": {
                "policies.kyverno.io/category": CATEGORY,
                "policies.kyverno.io/severity": "medium",
            },
        },
        "spec": {
            "validationActions": ["Audit"],
            "matchConstraints": {
                "namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": ns}},
                "resourceRules": [{
                    "apiGroups": [group],
                    "apiVersions": ["v1"],
                    "operations": ["CREATE", "UPDATE"],
                    "resources": [plural],
                }],
            },
            "validations": [{"expression": expression, "message": message}],
        },
    })
}

fn new_policies(ns: &str) -> [Value; 2] {
    let memory = "object.spec.containers.all(c, has(c.resources) && has(c.resources.limits) && \
                  'memory' in c.resources.limits)";
    [
        validating(
            "kd-it-team-new",
            ns,
            ("apps", "deployments"),
            ("object.metadata.?labels.?team.orValue('') != ''", NO_TEAM),
        ),
        validating("kd-it-memory-new", ns, ("", "pods"), (memory, NO_MEMORY)),
    ]
}

fn old_policies(ns: &str) -> [Value; 2] {
    let policy = |name: &str, kind: &str, message: &str, pattern: Value| {
        json!({
            "apiVersion": "kyverno.io/v1",
            "kind": "ClusterPolicy",
            "metadata": {
                "name": name,
                "annotations": {
                    "policies.kyverno.io/category": CATEGORY,
                    "policies.kyverno.io/severity": "medium",
                },
            },
            "spec": {
                "background": true,
                "rules": [{
                    "name": "the-rule",
                    "match": {"any": [{"resources": {"kinds": [kind], "namespaces": [ns]}}]},
                    "validate": {
                        "failureAction": "Audit",
                        "message": message,
                        "pattern": pattern,
                    },
                }],
            },
        })
    };
    [
        policy(
            "kd-it-team-old",
            "Deployment",
            NO_TEAM,
            json!({"metadata": {"labels": {"team": "?*"}}}),
        ),
        policy(
            "kd-it-memory-old",
            "Pod",
            NO_MEMORY,
            json!({"spec": {"containers": [{"resources": {"limits": {"memory": "?*"}}}]}}),
        ),
    ]
}

/// A Deployment of one Pod; `good`: it respects the rules.
fn sleeper(ns: &str, name: &str, good: bool) -> String {
    let labels = if good {
        json!({"team": "tests"})
    } else {
        json!({})
    };
    let resources = if good {
        json!({"limits": {"memory": "32Mi"}})
    } else {
        json!({})
    };
    json!({
        "apiVersion": "apps/v1",
        "kind": "Deployment",
        "metadata": {"name": name, "namespace": ns, "labels": labels},
        "spec": {
            "selector": {"matchLabels": {"app": name}},
            "template": {
                "metadata": {"labels": {"app": name}},
                "spec": {
                    "terminationGracePeriodSeconds": 0,
                    "containers": [{
                        "name": "main",
                        "image": "__IMAGE__",
                        "command": ["sleep", "86400"],
                        "resources": resources,
                    }],
                },
            },
        },
    })
    .to_string()
}

/// The name of the only Pod of the Deployment `name`.
fn pod_of(ns: &str, name: &str) -> String {
    let label = format!("app={name}");
    let path = "jsonpath={.items[*].metadata.name}";
    let found = kubectl(&["-n", ns, "get", "pods", "-l", &label, "-o", path]);
    assert!(!found.is_empty() && !found.contains(' '), "{found}");
    found
}

/// The results `kubectl` finds about an object, as `policy result`, once Kyverno wrote one.
fn reported(ns: &str, kind: &str, name: &str) -> String {
    let path = format!(
        "jsonpath={{range .items[?(@.scope.name==\"{name}\")]}}{{.scope.kind}}{{range \
         .results[*]}} {{.policy}} {{.result}}{{end}}{{\"\\n\"}}{{end}}"
    );
    let reports = kubectl(&["-n", ns, "get", "policyreports.wgpolicyk8s.io", "-o", &path]);
    let found: Vec<&str> = reports
        .lines()
        .filter_map(|line| line.strip_prefix(kind))
        .collect();
    found.concat()
}

/// The page about `ns`, read again until it is as `wanted`.
fn page(session: &mut Session, ns: &str, wanted: impl Fn(&ScansReport) -> bool) -> ScansReport {
    let mut first = true;
    let mut last = None;
    let deadline = Instant::now() + LONG;
    while Instant::now() < deadline {
        session.send(if first {
            Command::AskScans {
                namespaces: vec![ns.to_string()],
            }
        } else {
            Command::RefreshScans
        });
        first = false;
        let read = session.next("the page of the scans", LONG, |event| {
            matches!(event, Event::ScansUpdated { report }
                if !report.reading && !report.reading_whole && report.read_at.is_some())
        });
        let Event::ScansUpdated { report } = read else {
            unreachable!("asked for above");
        };
        if wanted(&report) {
            session.send(Command::LeaveScans);
            return *report;
        }
        last = Some(report);
        std::thread::sleep(AGAIN);
    }
    panic!("the page never was as it should: {last:#?}");
}

/// The tab about `key`, read again until it is as `wanted`.
fn tab(
    session: &mut Session,
    key: &ObjectKey,
    wanted: impl Fn(&WorkloadScans) -> bool,
) -> WorkloadScans {
    let mut first = true;
    let mut last = None;
    let deadline = Instant::now() + LONG;
    while Instant::now() < deadline {
        session.send(if first {
            Command::AskWorkloadScans {
                key: Some(key.clone()),
            }
        } else {
            Command::RefreshWorkloadScans
        });
        first = false;
        let read = session.next("the tab of the scans", LONG, |event| {
            matches!(event, Event::WorkloadScansUpdated { scans }
                if scans.key == *key && !scans.reading && scans.read_at.is_some())
        });
        let Event::WorkloadScansUpdated { scans } = read else {
            unreachable!("asked for above");
        };
        if wanted(&scans) {
            session.send(Command::AskWorkloadScans { key: None });
            return *scans;
        }
        last = Some(scans);
        std::thread::sleep(AGAIN);
    }
    panic!("the tab of {key:?} never was as it should: {last:#?}");
}

fn rule_of<'a>(report: &'a ScansReport, policy: &str) -> Option<&'a RuleScan> {
    report.rules.iter().find(|rule| rule.policy == policy)
}

fn assert_kyverno(source: &RuleSource) {
    let RuleSource::Policy(engine) = source else {
        panic!("{source:?}");
    };
    assert!(engine.to_ascii_lowercase().contains("kyverno"), "{engine}");
}

/// The rule of the page is broken by the Deployment `bare` alone, and says why.
fn assert_page_rule(rule: &RuleScan, bare: &ObjectKey, message: &str) {
    assert_kyverno(&rule.source);
    assert_eq!(rule.title, CATEGORY);
    assert_eq!(rule.severity, FlawSeverity::Medium);
    assert_eq!(rule.outcome, RuleOutcome::Fail);
    assert_eq!(rule.total, 1, "{rule:#?}");
    let [object] = rule.objects.as_slice() else {
        panic!("{rule:#?}");
    };
    assert_eq!(object.kind, "Deployment");
    assert_eq!(object.key.as_ref(), Some(bare));
    assert!(object.message.contains(message), "{}", object.message);
}

fn assert_tab_rule(rules: &[BrokenRule], policy: &str, message: &str) {
    // Once, although the ReplicaSet and the Pod of a Deployment break it too.
    let found: Vec<&BrokenRule> = rules.iter().filter(|rule| rule.policy == policy).collect();
    let [rule] = found.as_slice() else {
        panic!("{policy}: {rules:#?}");
    };
    assert_kyverno(&rule.source);
    assert_eq!(rule.outcome, RuleOutcome::Fail);
    assert_eq!(rule.severity, FlawSeverity::Medium);
    assert!(rule.message.contains(message), "{}", rule.message);
    assert!(!rule.rule.starts_with("autogen"), "{}", rule.rule);
}

#[test]
fn the_page_and_the_tab_say_which_policies_are_broken() {
    let test = "the_page_and_the_tab_say_which_policies_are_broken";
    if !wants(test, "kyverno") {
        return;
    }
    let mut session = Session::start();
    for family in Family::applied() {
        let ns = format!("kd-it-rules-{}", family.name);
        namespace(&ns);
        for policy in (family.policies)(&ns) {
            apply(&policy.to_string());
        }
        apply(&sleeper(&ns, "bare", false));
        apply(&sleeper(&ns, "good", true));
        for name in ["bare", "good"] {
            let what = format!("deployment/{name}");
            kubectl(&["-n", &ns, "rollout", "status", &what, "--timeout=300s"]);
        }
        let (team, memory) = (family.policy("team"), family.policy("memory"));
        let its_pod = pod_of(&ns, "bare");
        for (kind, name, policy, result) in [
            ("Deployment", "bare", &team, "fail"),
            ("Deployment", "good", &team, "pass"),
            ("Pod", its_pod.as_str(), &memory, "fail"),
        ] {
            let wanted = format!("{policy} {result}");
            until(&format!("{kind} {name}: {wanted}"), LONG, || {
                reported(&ns, kind, name).contains(&wanted).then_some(())
            });
        }

        // The Pods of `bare` break a rule: on the page, that is about `bare`.
        let bare = deployment(&ns, "bare");
        let report = page(&mut session, &ns, |report| {
            rule_of(report, &team).is_some() && rule_of(report, &memory).is_some()
        });
        assert!(report.tools.policies && !report.tools_unknown && !report.blind);
        assert!(report.gaps.is_empty() && report.rules_lost.is_none());
        assert_eq!(report.idle, 0, "a report about what runs was left out");
        let rule = |policy: &str| rule_of(&report, policy).expect("the rule");
        assert_page_rule(rule(&team), &bare, NO_TEAM);
        assert_page_rule(rule(&memory), &bare, NO_MEMORY);
        assert_eq!(report.rules.len(), 2, "{:#?}", report.rules);

        // The tab of the Deployment has both rules, the one of its Pod the rule about Pods.
        let scans = tab(&mut session, &bare, |scans| scans.rules.len() == 2);
        assert!(scans.found.policies && scans.ruled_at.is_some());
        assert_tab_rule(&scans.rules, &team, NO_TEAM);
        assert_tab_rule(&scans.rules, &memory, NO_MEMORY);
        let scans = tab(&mut session, &pod(&ns, &its_pod), |scans| {
            !scans.rules.is_empty()
        });
        assert_eq!(scans.rules.len(), 1, "{:#?}", scans.rules);
        assert_tab_rule(&scans.rules, &memory, NO_MEMORY);

        // Nothing is broken, and that is known: a report says so.
        let good = deployment(&ns, "good");
        let scans = tab(&mut session, &good, |scans| scans.found.policies);
        assert!(scans.rules.is_empty(), "{:#?}", scans.rules);
    }
    session.end(&[]);
}

#[test]
fn a_rule_that_cannot_be_computed_is_not_a_broken_one() {
    let test = "a_rule_that_cannot_be_computed_is_not_a_broken_one";
    if !wants(test, "kyverno") {
        return;
    }
    let ns = "kd-it-rules-error";
    namespace(ns);
    let expression = "object.metadata.annotations['kd-it-nobody-wrote-it'] == 'yes'";
    let policy = validating(
        "kd-it-error",
        ns,
        ("apps", "deployments"),
        (expression, "It never says this."),
    );
    apply(&policy.to_string());
    apply(&sleeper(ns, "bare", false));
    until("the result of the policy", LONG, || {
        let found = reported(ns, "Deployment", "bare");
        found.contains("kd-it-error error").then_some(())
    });
    let mut session = Session::start();
    let report = page(&mut session, ns, |report| {
        rule_of(report, "kd-it-error").is_some()
    });
    let rule = rule_of(&report, "kd-it-error").expect("the rule");
    assert_eq!(rule.outcome, RuleOutcome::Error);
    let bare = deployment(ns, "bare");
    let scans = tab(&mut session, &bare, |scans| !scans.rules.is_empty());
    assert_eq!(scans.rules[0].outcome, RuleOutcome::Error);
    session.end(&[]);
}

#[test]
fn a_change_a_policy_refuses_says_which_one() {
    let test = "a_change_a_policy_refuses_says_which_one";
    if !wants(test, "kyverno") {
        return;
    }
    let ns = "kd-it-rules-deny";
    namespace(ns);
    apply(&sleeper(ns, "api", true));
    let refused = "Nobody restarts in this namespace.";
    let expression = "!object.spec.template.metadata.?annotations\
                      [?'kubectl.kubernetes.io/restartedAt'].hasValue()";
    let mut policy = validating(
        "kd-it-deny",
        ns,
        ("apps", "deployments"),
        (expression, refused),
    );
    policy["spec"]["validationActions"] = json!(["Deny"]);
    apply(&policy.to_string());
    // Kyverno tells the API server about it a moment later.
    let restart = [
        "-n",
        ns,
        "patch",
        "deployment/api",
        "--dry-run=server",
        "-p",
        "{\"spec\":{\"template\":{\"metadata\":{\"annotations\":\
         {\"kubectl.kubernetes.io/restartedAt\":\"now\"}}}}}",
    ];
    until("the policy refuses", LONG, || {
        (!accepts(&restart)).then_some(())
    });

    let mut session = Session::start();
    let api = deployment(ns, "api");
    let popup = session.popup(
        ProtectedAction::Restart {
            object: api.clone(),
        },
        |_| true,
    );
    let answer = session.press(popup.request);
    let Event::WriteFailed { params, .. } = &answer else {
        panic!("{answer:?}");
    };
    let message = params.get(param::MESSAGE).expect("what the server says");
    assert!(message.contains("kd-it-deny"), "{message}");
    assert!(message.contains(refused), "{message}");
    let path = "{.spec.template.metadata.annotations}";
    assert_eq!(field(ns, "deployment/api", path), "");

    // Without the policy, the same button works.
    kubectl(&[
        "delete",
        "validatingpolicies.policies.kyverno.io/kd-it-deny",
    ]);
    until("the policy is gone", LONG, || {
        accepts(&restart).then_some(())
    });
    let popup = session.popup(ProtectedAction::Restart { object: api }, |_| true);
    assert_applied(&session.press(popup.request));
    session.end(&[]);
}
