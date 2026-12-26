//! The rules of Kyverno and of Gatekeeper over the in-process fake cluster: the page is read
//! when it opens, and each change of a rule leaves in one request after the button of its popup,
//! for the version of the rule the popup showed.

use http::Method;
use kd_api::codes::param;
use kd_api::compliance::{
    ComplianceReport, ExceptionFor, ExceptionPlace, PolicyFacts, PolicyFinding, PolicyMode,
    PolicyOrder, PolicyRule, PolicyStance,
};
use kd_api::protected::ProtectedAction;
use kd_api::resources::{KindListCell, ResourceId};
use kd_api::{Code, Command, Event, EventMessage, Kind, ObjectKey};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{
    CONTEXT, ask, is_protected_answer, next_matching, press, send, writes,
};
use super::tests::{Fixture, pods_cluster, start_live, wait_live};
use crate::live::LiveHost;

const NEW: &str = "/apis/policies.kyverno.io/v1";
const CONSTRAINTS: &str = "/apis/constraints.gatekeeper.sh/v1beta1";
const TEMPLATES: &str = "/apis/templates.gatekeeper.sh/v1/constrainttemplates";
const REPORTS: &str = "/apis/wgpolicyk8s.io/v1alpha2/policyreports";
const DEPLOYMENTS: &str = "/apis/apps/v1/deployments";
const HOST: &str = "/apis/policies.kyverno.io/v1/validatingpolicies/host";
const TEAM: &str = "/apis/constraints.gatekeeper.sh/v1beta1/k8srequiredlabels/team";
const UID: &str = "0b7c1d4e-0000-4000-8000-0000000000c1";
const EXCEPTION_UID: &str = "0b7c1d4e-0000-4000-8000-0000000000c2";

fn metadata(name: &str) -> Value {
    json!({"name": name, "uid": UID, "resourceVersion": "4711", "generation": 3})
}

/// A rule of the second family of Kyverno, that observes.
fn host_rule() -> Value {
    json!({
        "apiVersion": "policies.kyverno.io/v1", "kind": "ValidatingPolicy",
        "metadata": metadata("host"),
        "spec": {
            "validationActions": ["Audit"],
            "matchConstraints": {"resourceRules": [{"apiGroups": [""], "apiVersions": ["v1"],
                "operations": ["CREATE", "UPDATE"], "resources": ["pods"]}]},
            "validations": [{"expression": "object.spec.hostNetwork != true",
                "message": "the network of the Node is not for Pods"}]},
        "status": {"conditionStatus": {"ready": true, "message": ""}},
    })
}

/// A constraint that leaves `web` out, with why, and that a Deployment breaks.
fn team_rule() -> Value {
    let mut metadata = metadata("team");
    metadata["annotations"] = json!({"exception.kubetaro/web": "it moves"});
    json!({
        "apiVersion": "constraints.gatekeeper.sh/v1beta1", "kind": "K8sRequiredLabels",
        "metadata": metadata,
        "spec": {"enforcementAction": "deny", "match": {"excludedNamespaces": ["web"],
            "kinds": [{"apiGroups": ["apps"], "kinds": ["Deployment"]}]}},
        "status": {"auditTimestamp": "2026-12-26T11:59:00Z", "totalViolations": 1,
            "byPod": [{"id": "audit-0", "enforced": true, "observedGeneration": 3}],
            "violations": [{"group": "apps", "version": "v1", "kind": "Deployment",
                "namespace": "shop", "name": "api", "message": "you must provide labels: team",
                "enforcementAction": "deny"}]},
    })
}

fn serve_kinds(server: &FakeApiServer) {
    let resource = |plural: &str, kind: &str, scope: &str| {
        json!({"resource": plural, "responseKind": {"kind": kind}, "scope": scope,
               "verbs": ["get", "list", "watch", "patch", "delete", "create"]})
    };
    let group = |name: &str, version: &str, resources: Vec<Value>| {
        json!({"metadata": {"name": name},
               "versions": [{"version": version, "resources": resources}]})
    };
    let apis = json!({"kind": "APIGroupDiscoveryList", "items": [
        group("apps", "v1", vec![resource("deployments", "Deployment", "Namespaced")]),
        group("policies.kyverno.io", "v1", vec![
            resource("validatingpolicies", "ValidatingPolicy", "Cluster"),
            resource("policyexceptions", "PolicyException", "Namespaced"),
        ]),
        group("templates.gatekeeper.sh", "v1", vec![
            resource("constrainttemplates", "ConstraintTemplate", "Cluster"),
        ]),
        group("constraints.gatekeeper.sh", "v1beta1", vec![
            resource("k8srequiredlabels", "K8sRequiredLabels", "Cluster"),
        ]),
        group("wgpolicyk8s.io", "v1alpha2", vec![
            resource("policyreports", "PolicyReport", "Namespaced"),
        ]),
    ]});
    server.always(
        RouteMatch::get("/apis"),
        FakeResponse::json(200, &apis.to_string()),
    );
}

/// The two rules, an exception of the first one, and Kyverno that takes them from `shop`.
fn cluster() -> FakeApiServer {
    let server = pods_cluster("jane", &[]);
    serve_kinds(&server);
    let list = |items: &[Value]| {
        FakeResponse::json(
            200,
            &json!({"kind": "List", "metadata": {}, "items": items}).to_string(),
        )
    };
    let kyverno = json!({
        "metadata": {"name": "kyverno-admission-controller", "namespace": "kyverno",
            "labels": {"app.kubernetes.io/component": "admission-controller",
                "app.kubernetes.io/version": "v1.20.0"}},
        "spec": {"template": {"spec": {"containers": [{"name": "kyverno",
            "image": "reg.kyverno.io/kyverno/kyverno:v1.20.0",
            "args": ["--enablePolicyException=true", "--exceptionNamespace=shop"]}]}}},
        "status": {"replicas": 1, "readyReplicas": 1},
    });
    let exception = json!({
        "apiVersion": "policies.kyverno.io/v1", "kind": "PolicyException",
        "metadata": {"name": "host-of-db", "namespace": "shop", "uid": EXCEPTION_UID,
            "resourceVersion": "12",
            "annotations": {"kubernetes.io/description": "an old driver"}},
        "spec": {"policyRefs": [{"name": "host", "kind": "ValidatingPolicy"}]},
    });
    for (path, items) in [
        (format!("{NEW}/validatingpolicies"), vec![host_rule()]),
        (format!("{NEW}/policyexceptions"), vec![exception]),
        (
            format!("{CONSTRAINTS}/k8srequiredlabels"),
            vec![team_rule()],
        ),
        (TEMPLATES.to_string(), Vec::new()),
    ] {
        server.always(RouteMatch::get(&path), list(&items));
    }
    // The same request as the one of the overview, which this cluster answers already.
    server.always(
        RouteMatch::get(DEPLOYMENTS).query("limit", "500"),
        list(&[kyverno]),
    );
    let reports = json!({"kind": "Table", "metadata": {}, "columnDefinitions": [], "rows": []});
    server.always(
        RouteMatch::get(REPORTS),
        FakeResponse::json(200, &reports.to_string()),
    );
    for (path, rule) in [(HOST, host_rule()), (TEAM, team_rule())] {
        let whole = FakeResponse::json(200, &rule.to_string());
        server.always(RouteMatch::get(path), whole);
        server.always(
            RouteMatch::new(Method::PATCH, path),
            FakeResponse::json(200, "{}"),
        );
    }
    server
}

/// Waits for the kinds of the cluster.
fn served(cell: &KindListCell) {
    let deadline = std::time::Instant::now() + super::tests::STEP;
    while cell.load().discovered_at.is_none() {
        assert!(std::time::Instant::now() < deadline, "discovery never ends");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn page(host: &LiveHost, seen: &mut Vec<EventMessage>) -> ComplianceReport {
    let done = |report: &ComplianceReport| !report.reading && !report.reading_whole;
    let event = next_matching(
        host,
        seen,
        |event| matches!(event, Event::ComplianceUpdated { report } if done(report)),
    );
    match event {
        Event::ComplianceUpdated { report } => *report,
        other => panic!("{other:?}"),
    }
}

/// A host with the page open and read.
fn opened(fixture: &Fixture, server: &FakeApiServer) -> (LiveHost, ComplianceReport) {
    let host = start_live(fixture.config(Some(CONTEXT)), server);
    wait_live(&host, |status| status.connection.identity.is_confirmed());
    served(&host.kinds());
    let namespaces = Vec::new();
    send(&host, Command::AskCompliance { namespaces });
    let report = page(&host, &mut Vec::new());
    (host, report)
}

fn rule<'a>(report: &'a ComplianceReport, name: &str) -> &'a PolicyRule {
    let found = report.rules.iter().find(|rule| rule.key.name == name);
    found.unwrap_or_else(|| panic!("no rule {name}: {report:?}"))
}

fn host_key() -> ObjectKey {
    ObjectKey {
        kind: Kind::Resource(ResourceId::of("policies.kyverno.io", "validatingpolicies")),
        namespace: None,
        name: "host".to_string(),
    }
}

fn team_key() -> ObjectKey {
    ObjectKey {
        kind: Kind::Resource(ResourceId::of(
            "constraints.gatekeeper.sh",
            "k8srequiredlabels",
        )),
        namespace: None,
        name: "team".to_string(),
    }
}

fn change(object: ObjectKey, order: PolicyOrder) -> ProtectedAction {
    ProtectedAction::OrderPolicy { object, order }
}

fn except(namespace: &str, workload: Option<(&str, &str)>) -> PolicyOrder {
    PolicyOrder::Except {
        target: ExceptionFor {
            namespace: namespace.to_string(),
            workload: workload.map(|(kind, name)| (kind.to_string(), name.to_string())),
        },
        reason: "until March".to_string(),
    }
}

/// The popup of `action` once the rule is read: its number and what it says.
fn popup(
    host: &LiveHost,
    seen: &mut Vec<EventMessage>,
    action: &ProtectedAction,
) -> (u64, PolicyFacts) {
    let first = ask(host, seen, action);
    assert!(first.write.is_some_and(|facts| facts.policy.is_none()));
    let Event::ConfirmationRequired { request } = next_matching(host, seen, is_protected_answer)
    else {
        panic!("no second popup: {:?}", seen.last());
    };
    let said = request
        .write
        .as_ref()
        .and_then(|facts| facts.policy.clone());
    (request.request, *said.expect("what the change does"))
}

/// The one change the cluster got since the last call.
fn sent(server: &FakeApiServer, before: &mut usize) -> (Method, String, Value) {
    let all = writes(server);
    let [one] = &all[*before..] else {
        panic!("one change: {:?}", &all[*before..]);
    };
    *before = all.len();
    let body = serde_json::from_slice(&one.body).unwrap_or_default();
    (one.method.clone(), one.path.clone(), body)
}

#[test]
fn the_rules_are_read_when_the_page_opens() {
    let server = cluster();
    let fixture = Fixture::new();
    let (host, report) = opened(&fixture, &server);
    assert!(report.tools.kyverno && report.tools.gatekeeper && report.tools.reports);
    assert!(report.gaps.is_empty(), "{:?}", report.gaps);
    let engine = &report.engines[0];
    assert_eq!(engine.version.as_deref(), Some("1.20.0"));
    assert_eq!(engine.exceptions, ExceptionPlace::In("shop".to_string()));
    assert_eq!(rule(&report, "host").exceptions[0].reason, "an old driver");
    let team = rule(&report, "team");
    assert_eq!(team.stance, PolicyStance::One(PolicyMode::Block));
    assert!(matches!(
        team.finding,
        PolicyFinding::Violations { total: 1, .. }
    ));
    assert_eq!(report.debtors.len(), 1);
    assert!(writes(&server).is_empty());
    let asked = server.requests_to(REPORTS).len();
    assert_eq!(asked, 1, "once");
    host.shutdown().expect("host stops");
}

#[test]
fn a_mode_and_the_exceptions_of_a_constraint_are_one_change_each_after_the_button() {
    let server = cluster();
    let fixture = Fixture::new();
    let (host, _) = opened(&fixture, &server);
    let mut seen = Vec::new();
    let mut before = 0;
    let guard = json!({"uid": UID, "resourceVersion": "4711"});

    let block = PolicyOrder::SetMode {
        mode: PolicyMode::Block,
    };
    let (request, facts) = popup(&host, &mut seen, &change(host_key(), block));
    assert_eq!(facts.stance, PolicyStance::One(PolicyMode::Observe));
    assert!(writes(&server).is_empty(), "nothing before the button");
    let reads = server
        .requests_to(&format!("{NEW}/validatingpolicies"))
        .len();
    let applied = press(&host, &mut seen, request);
    assert!(matches!(applied, Event::WriteApplied { .. }), "{applied:?}");
    let wanted = json!({"metadata": guard, "spec": {"validationActions": ["Deny"]}});
    let own = (Method::PATCH, HOST.to_string(), wanted);
    assert_eq!(sent(&server, &mut before), own);
    page(&host, &mut seen);
    let again = server
        .requests_to(&format!("{NEW}/validatingpolicies"))
        .len();
    assert!(again > reads, "the page reads the rules again");

    let (request, _) = popup(&host, &mut seen, &change(team_key(), except("shop", None)));
    press(&host, &mut seen, request);
    let (method, path, body) = sent(&server, &mut before);
    assert_eq!((method, path.as_str()), (Method::PATCH, TEAM));
    assert_eq!(
        body["spec"]["match"]["excludedNamespaces"],
        json!(["web", "shop"])
    );
    assert_eq!(body["metadata"]["resourceVersion"], "4711");

    let back = PolicyOrder::Unexcept {
        namespace: "web".to_string(),
    };
    let (request, _) = popup(&host, &mut seen, &change(team_key(), back));
    press(&host, &mut seen, request);
    let (_, _, body) = sent(&server, &mut before);
    assert_eq!(body["spec"]["match"]["excludedNamespaces"], json!([]));
    let reasons = json!({"exception.kubetaro/web": null});
    assert_eq!(body["metadata"]["annotations"], reasons);
    host.shutdown().expect("host stops");
}

#[test]
fn an_exception_of_kyverno_is_made_and_taken_away_as_an_object() {
    let server = cluster();
    let exceptions = format!("{NEW}/namespaces/shop/policyexceptions");
    let made = || RouteMatch::post(&exceptions);
    server.on(made(), FakeResponse::json(201, "{}"));
    server.on(made(), FakeResponse::kube_status(403, "Forbidden", "no"));
    let denied =
        "admission webhook \"validation.gatekeeper.sh\" denied the request: [kd-it-deny] no";
    server.on(made(), FakeResponse::kube_status(403, "Forbidden", denied));
    let gone = format!("{exceptions}/host-of-db");
    server.always(
        RouteMatch::new(Method::DELETE, &gone),
        FakeResponse::json(200, "{}"),
    );
    let fixture = Fixture::new();
    let (host, report) = opened(&fixture, &server);
    let mut seen = Vec::new();
    let mut before = 0;

    let api = except("shop", Some(("Deployment", "api")));
    let action = change(host_key(), api);
    let (request, facts) = popup(&host, &mut seen, &action);
    assert_eq!(facts.place, ExceptionPlace::In("shop".to_string()));
    let new = facts.creates.expect("the object it creates");
    let applied = press(&host, &mut seen, request);
    assert!(matches!(applied, Event::WriteApplied { .. }), "{applied:?}");
    let (method, path, body) = sent(&server, &mut before);
    assert_eq!((method, path.as_str()), (Method::POST, exceptions.as_str()));
    assert_eq!(body["metadata"]["name"], json!(new.name));
    assert_eq!(
        body["metadata"]["annotations"]["kubernetes.io/description"],
        "until March"
    );

    // Refused: the right that lacks is the one to create, not the one to change the rule.
    let (request, _) = popup(&host, &mut seen, &action);
    let refused = press(&host, &mut seen, request);
    let Event::WriteFailed { code, params, .. } = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!(*code, Code::WriteForbidden);
    assert_eq!(
        params.get(param::COMMAND).map(String::as_str),
        Some(
            format!(
                "kubectl auth can-i create policyexceptions.policies.kyverno.io \
                 --namespace=shop --context={CONTEXT}"
            )
            .as_str()
        )
    );

    // Refused by a rule of Gatekeeper, with a 403 too: its words, and no right to check.
    let (request, _) = popup(&host, &mut seen, &action);
    let refused = press(&host, &mut seen, request);
    let Event::WriteFailed { code, params, .. } = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!(*code, Code::WriteInvalid);
    assert_eq!(params.get(param::MESSAGE).map(String::as_str), Some(denied));
    assert_eq!(params.get(param::COMMAND), None);
    before = writes(&server).len();

    // The page read the exception: no table and no detail holds it.
    let object = rule(&report, "host").exceptions[0]
        .key
        .clone()
        .expect("an object of its own");
    let request = ask(&host, &mut seen, &ProtectedAction::Delete { object });
    assert_eq!(
        request.delete.as_ref().map(|facts| facts.uid.as_str()),
        Some(EXCEPTION_UID)
    );
    press(&host, &mut seen, request.request);
    let (method, path, body) = sent(&server, &mut before);
    assert_eq!((method, path), (Method::DELETE, gone));
    assert_eq!(body["preconditions"]["uid"], EXCEPTION_UID);
    host.shutdown().expect("host stops");
}

#[test]
fn a_rule_changed_since_its_popup_is_left_alone_and_what_is_no_rule_too() {
    let server = cluster();
    let mut newer = host_rule();
    newer["metadata"]["generation"] = json!(4);
    newer["spec"]["validationActions"] = json!(["Warn"]);
    // The popup reads the first, the button the second.
    server.on(
        RouteMatch::get(HOST),
        FakeResponse::json(200, &host_rule().to_string()),
    );
    server.on(
        RouteMatch::get(HOST),
        FakeResponse::json(200, &newer.to_string()),
    );
    let fixture = Fixture::new();
    let (host, _) = opened(&fixture, &server);
    let mut seen = Vec::new();
    let block = || PolicyOrder::SetMode {
        mode: PolicyMode::Block,
    };
    let (request, _) = popup(&host, &mut seen, &change(host_key(), block()));
    let refused = press(&host, &mut seen, request);
    assert!(
        matches!(
            &refused,
            Event::WriteFailed {
                code: Code::WriteConflict,
                ..
            }
        ),
        "{refused:?}"
    );

    let mut other = host_key();
    other.kind = Kind::Resource(ResourceId::of("apps", "deployments"));
    other.namespace = Some("shop".to_string());
    let action = change(other, block());
    send(&host, Command::RequestProtectedAction { action });
    let answer = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(
            &answer,
            Event::ActionUnavailable {
                code: Code::ProtectedInvalidTarget,
                ..
            }
        ),
        "{answer:?}"
    );
    host.shutdown().expect("host stops");
    assert!(writes(&server).is_empty());
}
