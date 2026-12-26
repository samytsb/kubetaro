//! Each change that is sent, each refusal that sends nothing, and the change that lost the race.

use http::Method;
use kd_api::Code;

use super::super::{OrderContext, read_order, send_order};
use super::*;
use crate::confirmed::WriteObject;
use crate::live::fake::{FakeApiServer, FakeResponse, RecordedRequest, RouteMatch};

fn object_of(rule: &Value) -> WriteObject {
    let (group, version) = rule["apiVersion"]
        .as_str()
        .and_then(|text| text.split_once('/'))
        .expect("a group");
    let kind = rule["kind"].as_str().expect("a kind");
    let plural = match kind {
        "ClusterPolicy" => "clusterpolicies",
        "ValidatingPolicy" => "validatingpolicies",
        _ => "k8srequiredlabels",
    };
    WriteObject {
        group: group.to_string(),
        version: version.to_string(),
        plural: plural.to_string(),
        namespace: None,
        name: rule["metadata"]["name"]
            .as_str()
            .expect("a name")
            .to_string(),
        uid: UID.to_string(),
        kind_name: kind.to_string(),
    }
}

fn context() -> OrderContext {
    OrderContext {
        exceptions: Some("v1".to_string()),
        engine_namespace: Some("kyverno".to_string()),
    }
}

/// A server that holds `rule`, takes every change, and whose Kyverno has `args`.
fn holding(rule: &Value, args: &[&str]) -> FakeApiServer {
    let server = FakeApiServer::new();
    let path = object_of(rule).path().expect("a path");
    let body = FakeResponse::json(200, &rule.to_string());
    server.always(RouteMatch::get(&path), body);
    let ok = || FakeResponse::json(200, "{}");
    server.always(RouteMatch::new(Method::PATCH, &path), ok());
    for group in [format!("{OLD}/v1"), NEW.to_string()] {
        for namespace in ["shop", "security"] {
            let path = format!("{group}/namespaces/{namespace}/policyexceptions");
            server.always(RouteMatch::post(&path), FakeResponse::json(201, "{}"));
        }
    }
    let deployment = kyverno_deployment("admission-controller", "v1.19.2", args);
    server.always(RouteMatch::get(DEPLOYMENTS), list_of(&[deployment]));
    server
}

fn changes(server: &FakeApiServer) -> Vec<RecordedRequest> {
    server
        .requests()
        .into_iter()
        .filter(|request| request.method != Method::GET)
        .collect()
}

fn body(request: &RecordedRequest) -> Value {
    serde_json::from_slice(&request.body).expect("a body")
}

/// Reads then sends `order` for `rule`: what the popup showed, and the one change.
async fn sent(rule: &Value, order: &PolicyOrder, args: &[&str]) -> (PolicyFacts, RecordedRequest) {
    let server = holding(rule, args);
    let object = object_of(rule);
    let facts = read_order(&server, &object, order, &context())
        .await
        .expect("the facts");
    assert_eq!(changes(&server).len(), 0, "a popup changes nothing");
    send_order(&server, &object, order, &context(), &facts)
        .await
        .expect("a change");
    let mut changes = changes(&server);
    assert_eq!(changes.len(), 1, "one change");
    (facts, changes.remove(0))
}

/// Why `order` sends nothing.
async fn refused(rule: &Value, order: &PolicyOrder, args: &[&str]) -> Code {
    let server = holding(rule, args);
    let answer = read_order(&server, &object_of(rule), order, &context()).await;
    assert_eq!(changes(&server).len(), 0);
    answer.expect_err("a refusal").code
}

fn set(mode: PolicyMode) -> PolicyOrder {
    PolicyOrder::SetMode { mode }
}

fn except(workload: Option<(&str, &str)>) -> PolicyOrder {
    PolicyOrder::Except {
        target: ExceptionFor {
            namespace: "shop".to_string(),
            workload: workload.map(|(kind, name)| (kind.to_string(), name.to_string())),
        },
        reason: "until March".to_string(),
    }
}

// ---------------------------------------------------------------- the mode

#[tokio::test(start_paused = true)]
async fn the_mode_of_a_constraint_and_of_the_second_family_is_one_merge_patch() {
    let guard = json!({"uid": UID, "resourceVersion": "4711"});
    for (mode, action) in [(PolicyMode::Block, "deny"), (PolicyMode::Warn, "warn")] {
        let (facts, change) = sent(&constraint("team", "dryrun"), &set(mode), &[]).await;
        assert_eq!(facts.stance, PolicyStance::One(PolicyMode::Observe));
        assert_eq!(facts.generation, Some(3));
        assert!(!facts.tolerates);
        assert_eq!(change.path, format!("{CONSTRAINTS}/k8srequiredlabels/team"));
        let wanted = json!({"metadata": guard, "spec": {"enforcementAction": action}});
        assert_eq!(body(&change), wanted);
    }
    for (mode, action) in [(PolicyMode::Observe, "Audit"), (PolicyMode::Warn, "Warn")] {
        let rule = validating_policy("host", json!(["Deny"]));
        let (_, change) = sent(&rule, &set(mode), &[]).await;
        assert_eq!(change.path, format!("{NEW}/validatingpolicies/host"));
        let wanted = json!({"metadata": guard, "spec": {"validationActions": [action]}});
        assert_eq!(body(&change), wanted);
    }
}

/// The operations on the spec of a JSON patch, after its two guards.
fn operations(change: &RecordedRequest) -> Vec<(String, String, Value)> {
    let operations = body(change);
    let operations = operations.as_array().expect("a list");
    let text = |value: &Value| value.as_str().expect("a text").to_string();
    let all: Vec<_> = operations
        .iter()
        .map(|own| (text(&own["op"]), text(&own["path"]), own["value"].clone()))
        .collect();
    let replace = "replace".to_string();
    let version = "/metadata/resourceVersion".to_string();
    assert_eq!(all[0], (replace.clone(), version, json!("4711")));
    assert_eq!(all[1], (replace, "/metadata/uid".to_string(), json!(UID)));
    all[2..].to_vec()
}

fn change(op: &str, path: &str, value: Value) -> (String, String, Value) {
    (op.to_string(), path.to_string(), value)
}

#[tokio::test(start_paused = true)]
async fn the_first_family_changes_only_the_actions_that_are_another_one() {
    let whole = "/spec/validationFailureAction";
    let policy = cluster_policy("labels", "Audit");
    let (facts, sent_one) = sent(&policy, &set(PolicyMode::Block), &[]).await;
    assert!(
        facts.tolerates,
        "what breaks it already can still be changed"
    );
    assert_eq!(
        operations(&sent_one),
        [change("add", whole, json!("Enforce"))]
    );

    // One of its rules has its own mode, and some namespaces theirs.
    let mut mixed = cluster_policy("labels", "Audit");
    mixed["spec"]["rules"][1]["validate"]["failureAction"] = json!("Enforce");
    mixed["spec"]["validationFailureActionOverrides"] =
        json!([{"action": "Enforce", "namespaces": ["prod"]}]);
    let own = "/spec/rules/1/validate/failureAction";
    let (facts, observed) = sent(&mixed, &set(PolicyMode::Observe), &[]).await;
    assert_eq!(facts.stance, PolicyStance::Mixed(PolicyMode::Block));
    assert_eq!(facts.overrides.len(), 1, "the popup says that they stay");
    assert_eq!(
        operations(&observed),
        [change("replace", own, json!("Audit"))]
    );
    let (_, blocked) = sent(&mixed, &set(PolicyMode::Block), &[]).await;
    assert_eq!(
        operations(&blocked),
        [change("add", whole, json!("Enforce"))]
    );

    // A warning is an observation that is said.
    let (_, warned) = sent(&policy, &set(PolicyMode::Warn), &[]).await;
    let warns = "/spec/emitWarning";
    assert_eq!(operations(&warned), [change("replace", warns, json!(true))]);
    let warning = with(policy, json!({"spec": {"emitWarning": true}}));
    let (_, observed) = sent(&warning, &set(PolicyMode::Observe), &[]).await;
    assert_eq!(
        operations(&observed),
        [change("replace", warns, json!(false))]
    );

    // An old Kyverno knows lower case only.
    let (_, lower) = sent(
        &cluster_policy("labels", "audit"),
        &set(PolicyMode::Block),
        &[],
    )
    .await;
    assert_eq!(operations(&lower), [change("add", whole, json!("enforce"))]);
}

#[tokio::test(start_paused = true)]
async fn a_mode_that_cannot_be_given_sends_nothing() {
    let block = set(PolicyMode::Block);
    let same = refused(&constraint("team", "deny"), &block, &[]).await;
    assert_eq!(same, Code::WritePolicyModeSame);
    let scoped = refused(&constraint("team", "scoped"), &block, &[]).await;
    assert_eq!(scoped, Code::WritePolicyModeFixed);
    let stopped = with(
        cluster_policy("labels", "Audit"),
        json!({"status": {"conditions": [
            {"type": "Ready", "status": "False", "reason": "Unsupported"}]}}),
    );
    assert_eq!(
        refused(&stopped, &block, &[]).await,
        Code::WritePolicyNotApplied
    );
    assert_eq!(
        refused(&stopped, &except(None), &[]).await,
        Code::WritePolicyNotApplied
    );
    let leaving = with(
        constraint("team", "warn"),
        json!({"metadata": {"deletionTimestamp": "2026-12-26T11:00:00Z"}}),
    );
    assert_eq!(
        refused(&leaving, &block, &[]).await,
        Code::WriteBeingDeleted
    );
    let other = with(
        constraint("team", "warn"),
        json!({"metadata": {"uid": "another"}}),
    );
    assert_eq!(refused(&other, &block, &[]).await, Code::WriteConflict);
}

#[tokio::test(start_paused = true)]
async fn a_rule_that_changed_since_the_popup_is_left_alone() {
    let order = set(PolicyMode::Block);
    let rule = constraint("team", "dryrun");
    let object = object_of(&rule);
    let facts = read_order(&holding(&rule, &[]), &object, &order, &context())
        .await
        .expect("the facts");

    // Another version of the rule: nothing leaves.
    let newer = with(rule.clone(), json!({"metadata": {"generation": 4}}));
    let server = holding(&newer, &[]);
    let lost = send_order(&server, &object, &order, &context(), &facts).await;
    assert_eq!(lost.expect_err("a refusal").code, Code::WriteConflict);
    assert_eq!(changes(&server).len(), 0);

    // The audit wrote its status in between: the same rule.
    let audited = with(
        rule.clone(),
        json!({"metadata": {"resourceVersion": "4712"}}),
    );
    let server = holding(&audited, &[]);
    let status = send_order(&server, &object, &order, &context(), &facts).await;
    assert_eq!(status, Ok(200));
    let sent = body(&changes(&server)[0]);
    assert_eq!(sent["metadata"]["resourceVersion"], "4712");

    // Somebody was faster between the read and the change: the server says so.
    let server = FakeApiServer::new();
    let path = object.path().expect("a path");
    let read = FakeResponse::json(200, &rule.to_string());
    server.always(RouteMatch::get(&path), read);
    let conflict = FakeResponse::kube_status(409, "Conflict", "the object has been modified");
    server.always(RouteMatch::new(Method::PATCH, &path), conflict);
    let lost = send_order(&server, &object, &order, &context(), &facts).await;
    assert_eq!(lost.expect_err("a refusal").code, Code::WriteConflict);
    assert_eq!(changes(&server).len(), 1, "never sent twice");
}

// ---------------------------------------------------------------- the exceptions

#[tokio::test(start_paused = true)]
async fn an_exception_of_kyverno_is_one_object_where_kyverno_takes_it() {
    let on = "--enablePolicyException=true";
    let api = except(Some(("Deployment", "api")));
    let host = validating_policy("host", json!(["Deny"]));
    let (facts, change) = sent(&host, &api, &[on]).await;
    assert_eq!(facts.place, ExceptionPlace::Anywhere);
    let new = facts.creates.expect("an object");
    assert_eq!(
        (new.namespace.as_str(), new.version.as_str()),
        ("shop", "v1")
    );
    assert_eq!(new.name, "validatingpolicy.host.shop.deployment.api");
    assert_eq!(change.method, Method::POST);
    assert_eq!(
        change.path,
        format!("{NEW}/namespaces/shop/policyexceptions")
    );
    let object = body(&change);
    assert_eq!(object["metadata"]["name"], new.name.as_str());
    let reason = &object["metadata"]["annotations"]["kubernetes.io/description"];
    assert_eq!(reason, "until March");
    assert_eq!(
        object["spec"]["policyRefs"],
        json!([{"kind": "ValidatingPolicy", "name": "host"}])
    );

    let named = [on, "--exceptionNamespace=security"];
    let labels = cluster_policy("labels", "Enforce");
    let (facts, change) = sent(&labels, &api, &named).await;
    assert_eq!(facts.place, ExceptionPlace::In("security".to_string()));
    assert_eq!(
        change.path,
        format!("{OLD}/v1/namespaces/security/policyexceptions")
    );
    let object = body(&change);
    let policy = json!([{"policyName": "labels", "ruleNames": ["*"]}]);
    assert_eq!(object["spec"]["exceptions"], policy);
}

#[tokio::test(start_paused = true)]
async fn an_exception_that_would_do_nothing_is_not_made() {
    let off = ["--enablePolicyException=false"];
    let on = ["--enablePolicyException=true"];
    let whole = except(None);
    let host = validating_policy("host", json!(["Deny"]));
    let labels = cluster_policy("labels", "Enforce");
    assert_eq!(refused(&host, &whole, &off).await, Code::WriteExceptionsOff);
    let code = refused(&labels, &whole, &on).await;
    assert_eq!(code, Code::WriteExceptionsNoNamespace);
    let silent = PolicyOrder::Except {
        target: ExceptionFor {
            namespace: "shop".to_string(),
            workload: None,
        },
        reason: " \n ".to_string(),
    };
    let code = refused(&host, &silent, &on).await;
    assert_eq!(code, Code::ProtectedInvalidTarget, "a reason is asked for");

    // Nobody may read the settings of Kyverno: the popup says that it is not known.
    let server = holding(&host, &on);
    let refusal = FakeResponse::kube_status(403, "Forbidden", "no");
    server.always(RouteMatch::get(DEPLOYMENTS), refusal);
    let facts = read_order(&server, &object_of(&host), &whole, &context()).await;
    let facts = facts.expect("the facts");
    assert_eq!(facts.place, ExceptionPlace::Unknown);
    assert!(facts.creates.is_some());

    // The same one was made already.
    let path = format!("{NEW}/namespaces/shop/policyexceptions");
    let exists = FakeResponse::kube_status(409, "AlreadyExists", "it exists");
    server.always(RouteMatch::post(&path), exists);
    let twice = send_order(&server, &object_of(&host), &whole, &context(), &facts).await;
    let refused = twice.expect_err("a refusal");
    assert_eq!(refused.code, Code::WriteExceptionExists);
    let kind = refused.params.get(kd_api::codes::param::KIND);
    assert_eq!(kind.map(String::as_str), Some("PolicyException"));
}

#[tokio::test(start_paused = true)]
async fn an_exception_of_a_constraint_is_a_namespace_it_leaves_out() {
    let team = constraint("team", "deny");
    let guard = json!({"uid": UID, "resourceVersion": "4711"});
    let (facts, change) = sent(&team, &except(None), &[]).await;
    assert_eq!(facts.creates, None);
    let annotations = json!({"exception.kubetaro/shop": "until March"});
    let wanted = json!({
        "metadata": with(guard.clone(), json!({"annotations": annotations})),
        "spec": {"match": {"excludedNamespaces": ["kube-system", "shop"]}},
    });
    assert_eq!(body(&change), wanted);

    let out = with(
        team.clone(),
        json!({"metadata": {"annotations": annotations},
            "spec": {"match": {"excludedNamespaces": ["kube-*", "shop"]}}}),
    );
    let back = |namespace: &str| PolicyOrder::Unexcept {
        namespace: namespace.to_string(),
    };
    let (_, change) = sent(&out, &back("shop"), &[]).await;
    let gone = json!({"annotations": {"exception.kubetaro/shop": null}});
    let wanted = json!({
        "metadata": with(guard.clone(), gone),
        "spec": {"match": {"excludedNamespaces": ["kube-*"]}},
    });
    assert_eq!(body(&change), wanted);
    let (_, change) = sent(&out, &back("kube-*"), &[]).await;
    assert_eq!(body(&change)["metadata"], guard, "it had no reason");

    assert_eq!(
        refused(&out, &except(None), &[]).await,
        Code::WriteExceptionExists
    );
    assert_eq!(
        refused(&out, &back("other"), &[]).await,
        Code::WriteExceptionGone
    );
    let workload = refused(&team, &except(Some(("Deployment", "api"))), &[]).await;
    assert_eq!(workload, Code::ProtectedInvalidTarget, "by namespace only");
    let host = validating_policy("host", json!(["Deny"]));
    let kyverno = refused(&host, &back("shop"), &[]).await;
    assert_eq!(kyverno, Code::ProtectedInvalidTarget);
}
