//! What the app shows of a real Gatekeeper: its templates and its constraints in the browser of
//! the resources, with the numbers of its audit; the same on the page "Compliance", with a
//! namespace that is left out and comes back; and what the app says when a constraint refuses a
//! change.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=gatekeeper` after `tests/kind/it.sh up` and
//! `KD_IT_PULL=1 tests/kind/tools.sh gatekeeper` (see `kind_support`).

mod kind_support;

use kd_api::codes::param;
use kd_api::compliance::{ExceptionFor, PolicyMode, PolicyOrder, PolicyStance};
use kd_api::{Code, Event, ObjectKey, ProtectedAction, ResourceId};
use kind_support::drive::{
    LONG, Session, accepts, apply, assert_applied, deployment, field, kind_of, namespace, resource,
    until, wants, with_facts,
};
use kind_support::kubectl;
use serde_json::json;

const CONSTRAINTS: &str = "constraints.gatekeeper.sh";
const TEMPLATES: &str = "templates.gatekeeper.sh";

/// The namespaces a constraint leaves out.
const EXCLUDED: &str = "{.spec.match.excludedNamespaces}";

/// The constraints of this test.
const PLURAL: &str = "kditteam";

/// Every Deployment has a label `team`: the template, then a constraint in the mode `mode`.
fn template() -> String {
    json!({
        "apiVersion": "templates.gatekeeper.sh/v1",
        "kind": "ConstraintTemplate",
        "metadata": {"name": PLURAL},
        "spec": {
            "crd": {"spec": {"names": {"kind": "KdItTeam"}}},
            "targets": [{
                "target": "admission.k8s.gatekeeper.sh",
                "rego": "package kditteam\n\
                         violation[{\"msg\": msg}] {\n\
                         \x20 not input.review.object.metadata.labels.team\n\
                         \x20 msg := \"the label team is missing\"\n\
                         }\n",
            }],
        },
    })
    .to_string()
}

fn constraint(ns: &str, name: &str, mode: &str) -> String {
    json!({
        "apiVersion": "constraints.gatekeeper.sh/v1beta1",
        "kind": "KdItTeam",
        "metadata": {"name": name},
        "spec": {
            "enforcementAction": mode,
            "match": {
                "kinds": [{"apiGroups": ["apps"], "kinds": ["Deployment"]}],
                "namespaces": [ns],
            },
        },
    })
    .to_string()
}

#[test]
fn constraints_are_objects_like_others_and_a_refusal_names_them() {
    let test = "constraints_are_objects_like_others_and_a_refusal_names_them";
    if !wants(test, "gatekeeper") {
        return;
    }
    let ns = "kd-it-gatekeeper";
    namespace(ns);
    let api = json!({
        "apiVersion": "apps/v1",
        "kind": "Deployment",
        "metadata": {"name": "api", "namespace": ns},
        "spec": {
            "selector": {"matchLabels": {"app": "api"}},
            "template": {
                "metadata": {"labels": {"app": "api"}},
                "spec": {
                    "terminationGracePeriodSeconds": 0,
                    "containers": [{
                        "name": "main",
                        "image": "__IMAGE__",
                        "command": ["sleep", "86400"],
                    }],
                },
            },
        },
    });
    apply(&api.to_string());
    apply(&template());
    until("the kind of the constraints", LONG, || {
        let found = field("", "constrainttemplates/kditteam", "{.status.created}");
        (found == "true").then_some(())
    });
    kubectl(&[
        "wait",
        "--for=condition=Established",
        "crd/kditteam.constraints.gatekeeper.sh",
        "--timeout=60s",
    ]);
    apply(&constraint(ns, "looks", "dryrun"));

    // The numbers of the audit, in the list and in the object.
    let mut session = Session::start();
    let looks = ObjectKey::cluster(kind_of(CONSTRAINTS, PLURAL), "looks");
    session.open_kind(ResourceId::of(CONSTRAINTS, PLURAL));
    session.wait_cell(&looks, "enforcement-action", "dryrun");
    session.wait_cell(&looks, "total-violations", "1");
    let template = ObjectKey::cluster(kind_of(TEMPLATES, "constrainttemplates"), PLURAL);
    session.open_kind(ResourceId::of(TEMPLATES, "constrainttemplates"));
    for key in [&template, &looks] {
        session.detail(key, "the object", |view| resource(view).map(|_| ()));
    }

    // The page of the rules: who breaks it, by the audit.
    let page = session.rules_page(ns, |report| {
        let own = report.rules.iter().find(|rule| rule.key == looks);
        own.is_some_and(|rule| rule.finding.is_broken())
    });
    assert!(page.tools.gatekeeper && page.gaps.is_empty(), "{page:#?}");
    let rule = page.rules.iter().find(|rule| rule.key == looks);
    let rule = rule.expect("the rule");
    assert_eq!(rule.stance, PolicyStance::One(PolicyMode::Observe));
    assert_eq!(rule.objects[0].key, Some(deployment(ns, "api")));

    // An exception is a namespace of the rule, with its reason; taken away, nothing is left.
    let order = |order: PolicyOrder| ProtectedAction::OrderPolicy {
        object: looks.clone(),
        order,
    };
    let except = PolicyOrder::Except {
        target: ExceptionFor {
            namespace: ns.to_string(),
            workload: None,
        },
        reason: "a test".to_string(),
    };
    let excluded = || field("", &format!("{PLURAL}.{CONSTRAINTS}/looks"), EXCLUDED);
    let popup = session.popup(order(except), with_facts);
    assert_applied(&session.press(popup.request));
    assert!(excluded().contains(ns), "{}", excluded());
    let namespace = ns.to_string();
    let back = order(PolicyOrder::Unexcept { namespace });
    let popup = session.popup(back, with_facts);
    assert_applied(&session.press(popup.request));
    assert!(!excluded().contains(ns), "{}", excluded());

    // One that refuses: the button says why, and names it.
    apply(&constraint(ns, "refuses", "deny"));
    let change = [
        "-n",
        ns,
        "annotate",
        "deployment/api",
        "kd-it=changed",
        "--overwrite",
        "--dry-run=server",
    ];
    until("the constraint refuses", LONG, || {
        (!accepts(&change)).then_some(())
    });
    let restart = || ProtectedAction::Restart {
        object: deployment(ns, "api"),
    };
    // The app restarts what it shows: the list of the Deployments.
    session.open_kind(ResourceId::of("apps", "deployments"));
    session.wait_row(&deployment(ns, "api"));
    let popup = session.popup(restart(), |_| true);
    let answer = session.press(popup.request);
    let Event::WriteFailed { code, params, .. } = &answer else {
        panic!("{answer:?}");
    };
    // Its 403 is no missing right.
    assert_eq!(*code, Code::RestartInvalid);
    let message = params.get(param::MESSAGE).expect("what the server says");
    assert!(message.contains("[refuses]"), "{message}");
    assert!(message.contains("the label team is missing"), "{message}");
    let path = "{.spec.template.metadata.annotations}";
    assert_eq!(field(ns, "deployment/api", path), "");

    // Without it, the same button works: the one that only looks refuses nothing.
    kubectl(&["delete", "kditteam.constraints.gatekeeper.sh/refuses"]);
    until("the constraint is gone", LONG, || {
        accepts(&change).then_some(())
    });
    let popup = session.popup(restart(), |_| true);
    assert_applied(&session.press(popup.request));
    session.end(&[]);
}
