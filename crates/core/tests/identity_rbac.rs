//! Permissions: rules review as a hint, incomplete reviews confirmed by a real list, the
//! per-namespace fallback after a cluster-wide 403, the cap of 50 namespaces out of 83,
//! and refusal messages with their `kubectl auth can-i` command.

use http::Method;
use kd_api::codes::param;
use kd_api::{Code, Kind};
use kd_core::identity::{
    Allowance, ConfirmedIdentity, DEFAULT_NAMESPACE_CAP, IdentityError, NamespaceTracking,
    ObservedAccess, Refusal, TypeAccess, list_watch_hint, plan_namespaces,
    self_subject_rules_review, targeted_get_hint,
};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::live::{ApiTransport, HasCode, ResourceSpec};

const RULES_PATH: &str = "/apis/authorization.k8s.io/v1/selfsubjectrulesreviews";

fn read_fixture(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/identity")
        .join(name);
    std::fs::read_to_string(path).expect("fixture")
}

/// A real list request, as the watch module would send it (only its status matters
/// here).
async fn list_status(transport: &dyn ApiTransport, path: &str) -> u16 {
    let request = http::Request::get(format!("{path}?limit=500"))
        .header(http::header::ACCEPT, "application/json")
        .body(Vec::new())
        .expect("request");
    transport
        .send(request)
        .await
        .expect("response")
        .status()
        .as_u16()
}

fn observed(status: u16) -> ObservedAccess {
    match status {
        403 => ObservedAccess::Forbidden,
        _ => ObservedAccess::Listed,
    }
}

#[tokio::test]
async fn a_complete_review_answers_by_itself() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::post(RULES_PATH),
        FakeResponse::json(201, &read_fixture("rules-complete.json")),
    );
    let review = self_subject_rules_review(&server, "payments")
        .await
        .expect("review");
    let request = &server.requests_to(RULES_PATH)[0];
    assert_eq!(request.method, Method::POST);
    assert_eq!(request.accept(), Some("application/json"));
    let body: serde_json::Value = serde_json::from_slice(&request.body).expect("body");
    assert_eq!(body["kind"], "SelfSubjectRulesReview");
    assert_eq!(body["spec"]["namespace"], "payments");

    assert_eq!(review.namespace, "payments");
    assert!(!review.incomplete);
    assert_eq!(review.incomplete_notice(), None);
    assert_eq!(
        review.allows_all(&["list", "watch"], "", "pods"),
        Allowance::Allowed
    );
    assert_eq!(review.allows("get", "", "pods/log"), Allowance::Allowed);
    // A rule for one Secret name does not allow listing Secrets.
    assert_eq!(review.allows("list", "", "secrets"), Allowance::Denied);
    assert_eq!(review.allows("get", "", "secrets"), Allowance::Denied);
    assert_eq!(
        review.allows_all(&["list", "watch"], "external-secrets.io", "externalsecrets"),
        Allowance::Allowed
    );
    assert_eq!(
        TypeAccess::from_evidence(Some(review.allows("list", "", "secrets")), None),
        TypeAccess::Unreadable
    );
}

#[tokio::test]
async fn a_rule_for_one_name_allows_the_targeted_get_of_that_name() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::post(RULES_PATH),
        FakeResponse::json(201, &read_fixture("rules-complete.json")),
    );
    let review = self_subject_rules_review(&server, "payments")
        .await
        .expect("review");
    let secrets = ResourceSpec::secrets_metadata();
    // `get secrets [payments-db]`: the GET of that one Secret is readable...
    assert_eq!(
        review.allows_name("get", "", "secrets", "payments-db"),
        Allowance::Allowed
    );
    let hint = targeted_get_hint(&review, &secrets, "payments-db");
    assert_eq!(hint, Allowance::Allowed);
    assert_eq!(
        TypeAccess::from_evidence(Some(hint), None),
        TypeAccess::Readable
    );
    // ...another Secret is not, and neither is the list of Secrets.
    assert_eq!(
        targeted_get_hint(&review, &secrets, "other-secret"),
        Allowance::Denied
    );
    assert_eq!(list_watch_hint(&review, &secrets), Allowance::Denied);
    // A rule without names allows the GET of any name.
    assert_eq!(
        targeted_get_hint(&review, &ResourceSpec::config_maps_metadata(), "app-config"),
        Allowance::Allowed
    );
    assert_eq!(
        list_watch_hint(&review, &ResourceSpec::external_secrets("v1")),
        Allowance::Allowed
    );
}

#[tokio::test]
async fn an_incomplete_review_is_confirmed_by_a_real_list() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::post(RULES_PATH),
        FakeResponse::json(201, &read_fixture("rules-incomplete.json")),
    );
    // The webhook authorizer allows Secrets but refuses ConfigMaps.
    server.on(
        RouteMatch::get("/api/v1/namespaces/payments/secrets"),
        FakeResponse::json(200, r#"{"kind":"PartialObjectMetadataList","items":[]}"#),
    );
    server.on(
        RouteMatch::get("/api/v1/namespaces/payments/configmaps"),
        FakeResponse::kube_status(403, "Forbidden", "configmaps is forbidden"),
    );
    let review = self_subject_rules_review(&server, "payments")
        .await
        .expect("review");
    assert!(review.incomplete);
    let notice = review.incomplete_notice().expect("notice");
    assert_eq!(notice.code(), Code::RbacRulesIncomplete);
    assert_eq!(
        notice.params().get(param::NAMESPACE).map(String::as_str),
        Some("payments")
    );

    let secrets_hint = review.allows_all(&["list", "watch"], "", "secrets");
    assert_eq!(secrets_hint, Allowance::Unknown);
    // Not greyed out on the hint alone.
    assert_eq!(
        TypeAccess::from_evidence(Some(secrets_hint), None),
        TypeAccess::Confirming
    );
    let secrets = list_status(&server, "/api/v1/namespaces/payments/secrets").await;
    assert_eq!(
        TypeAccess::from_evidence(Some(secrets_hint), Some(observed(secrets))),
        TypeAccess::Readable
    );
    let config_maps = list_status(&server, "/api/v1/namespaces/payments/configmaps").await;
    assert_eq!(
        TypeAccess::from_evidence(
            Some(review.allows_all(&["list", "watch"], "", "configmaps")),
            Some(observed(config_maps))
        ),
        TypeAccess::Unreadable
    );
    assert!(server.unmatched().is_empty());
}

#[tokio::test]
async fn a_refused_rules_review_is_coded() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::post(RULES_PATH),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    let error = self_subject_rules_review(&server, "payments")
        .await
        .expect_err("403");
    assert_eq!(error.code(), Code::RbacForbidden);
    let missing = self_subject_rules_review(&FakeApiServer::new(), "payments")
        .await
        .expect_err("404");
    assert_eq!(
        missing,
        IdentityError::Status {
            code: Code::WatchError,
            http_status: 404
        }
    );
}

#[tokio::test]
async fn a_cluster_wide_refusal_falls_back_to_namespaces() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get("/api/v1/secrets"),
        FakeResponse::kube_status(
            403,
            "Forbidden",
            "secrets is forbidden at the cluster scope",
        ),
    );
    server.on(
        RouteMatch::get("/api/v1/namespaces/payments/secrets"),
        FakeResponse::json(200, r#"{"kind":"PartialObjectMetadataList","items":[]}"#),
    );
    server.on(
        RouteMatch::get("/api/v1/namespaces/billing/secrets"),
        FakeResponse::kube_status(403, "Forbidden", "secrets is forbidden in billing"),
    );
    let spec = ResourceSpec::secrets_metadata();
    let user = ConfirmedIdentity::new("alice@example.test", ["system:authenticated".to_string()]);

    // 1. The cluster-wide list is refused: the type is not readable cluster-wide.
    let cluster = list_status(&server, &spec.collection_path(None).expect("path")).await;
    assert_eq!(observed(cluster), ObservedAccess::Forbidden);
    let refusal = Refusal::list_watch(&spec, None, Some(&user));
    assert_eq!(refusal.code(), Code::RbacForbidden);
    assert_eq!(refusal.params().get(param::NAMESPACE), None);
    assert_eq!(
        refusal.can_i().command_line(Some("prod")).as_deref(),
        Some("kubectl auth can-i list secrets --all-namespaces --context=prod")
    );

    // 2. One watch per namespace: the context namespace, then the settings list.
    let plan = plan_namespaces(
        Some("payments"),
        &["billing".to_string()],
        &[],
        DEFAULT_NAMESPACE_CAP,
    );
    assert_eq!(plan.tracked(), ["payments", "billing"]);
    assert_eq!(plan.cap_notice(), None);

    // 3. Each namespace answers for itself.
    let mut readable = Vec::new();
    let mut refusals = Vec::new();
    for namespace in plan.tracked() {
        let path = spec.collection_path(Some(namespace)).expect("path");
        match observed(list_status(&server, &path).await) {
            ObservedAccess::Listed => readable.push(namespace.clone()),
            ObservedAccess::Forbidden => {
                refusals.push(Refusal::list_watch(&spec, Some(namespace), Some(&user)));
            }
        }
    }
    assert_eq!(readable, ["payments"]);
    assert_eq!(refusals.len(), 1);
    let billing = &refusals[0];
    let params = billing.params();
    assert_eq!(params.get(param::KIND).map(String::as_str), Some("Secret"));
    assert_eq!(
        params.get(param::VERB).map(String::as_str),
        Some("list, watch")
    );
    assert_eq!(
        params.get(param::RESOURCE).map(String::as_str),
        Some("secrets")
    );
    assert_eq!(
        params.get(param::NAMESPACE).map(String::as_str),
        Some("billing")
    );
    assert_eq!(
        params.get(param::USER).map(String::as_str),
        Some("alice@example.test")
    );
    let check = billing.can_i();
    assert_eq!(check.code(), Code::FixCheckCanI);
    let check_params = check.params();
    assert_eq!(
        check_params.get(param::VERB).map(String::as_str),
        Some("list")
    );
    assert_eq!(
        check_params.get(param::NAMESPACE).map(String::as_str),
        Some("billing")
    );
    assert_eq!(
        check
            .command_line(Some("arn:aws:eks:eu-west-1:111122223333:cluster/prod"))
            .as_deref(),
        Some(
            "kubectl auth can-i list secrets --namespace=billing \
             --context=arn:aws:eks:eu-west-1:111122223333:cluster/prod"
        )
    );
    assert!(server.unmatched().is_empty());
}

#[test]
fn eighty_three_namespaces_are_capped_at_fifty() {
    let discovered: Vec<String> = (1..=83).map(|index| format!("team-{index:02}")).collect();
    let configured = vec!["team-83".to_string(), "team-70".to_string()];
    let plan = plan_namespaces(
        Some("payments"),
        &configured,
        &discovered,
        DEFAULT_NAMESPACE_CAP,
    );
    assert_eq!(plan.total(), 84, "83 discovered plus the context namespace");
    assert_eq!(plan.tracked().len(), 50);
    assert_eq!(plan.untracked().len(), 34);
    // Priority: context namespace, then the settings list, then by name.
    assert_eq!(
        &plan.tracked()[..4],
        ["payments", "team-83", "team-70", "team-01"]
    );
    assert_eq!(plan.tracking("team-83"), NamespaceTracking::Tracked);
    assert_eq!(plan.tracking("team-48"), NamespaceTracking::Untracked);
    assert_eq!(plan.untracked()[0], "team-48");

    let notice = plan.cap_notice().expect("cap reached");
    assert_eq!(notice.code(), Code::RbacNamespaceCap);
    assert_ne!(
        notice.code(),
        Code::RbacForbidden,
        "a cap, never a lack of rights"
    );
    let params = notice.params();
    assert_eq!(params.get(param::COUNT).map(String::as_str), Some("50"));
    assert_eq!(params.get(param::TOTAL).map(String::as_str), Some("84"));

    // Exactly 83 candidates: "50 namespaces of 83".
    let plan = plan_namespaces(None, &[], &discovered, DEFAULT_NAMESPACE_CAP);
    let params = plan.cap_notice().expect("cap").params();
    assert_eq!(params.get(param::COUNT).map(String::as_str), Some("50"));
    assert_eq!(params.get(param::TOTAL).map(String::as_str), Some("83"));

    // The cap is configurable.
    let raised = plan_namespaces(None, &[], &discovered, 100);
    assert_eq!(raised.tracked().len(), 83);
    assert_eq!(raised.cap_notice(), None);
}

#[test]
fn eso_refusals_name_the_group() {
    let spec = ResourceSpec::external_secrets("v1");
    let refusal = Refusal::get(&spec, Some("payments"), None);
    assert_eq!(refusal.kind, Kind::ExternalSecret);
    let params = refusal.params();
    assert_eq!(
        params.get(param::RESOURCE).map(String::as_str),
        Some("externalsecrets.external-secrets.io")
    );
    assert_eq!(params.get(param::USER), None, "identity not confirmed");
    assert_eq!(
        refusal.can_i().command_line(None).as_deref(),
        Some("kubectl auth can-i get externalsecrets.external-secrets.io --namespace=payments")
    );
    // A context name with a newline never makes a command to copy.
    assert_eq!(refusal.can_i().command_line(Some("prod\nrm -rf")), None);
    assert_eq!(
        refusal.can_i().command_line(Some("my context")).as_deref(),
        Some(
            "kubectl auth can-i get externalsecrets.external-secrets.io \
             --namespace=payments --context='my context'"
        )
    );
}
