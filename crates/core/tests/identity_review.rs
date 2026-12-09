//! SelfSubjectReview and `/version` over the fake API server:
//! identities normalized per provider (EKS, GKE, AKS), raw `extra` never kept, 404
//! before Kubernetes 1.28.

use http::Method;
use kd_api::Code;
use kd_core::identity::{
    ConfirmedIdentity, IdentityCheck, IdentityError, InstallKey, REQUEST_TIMEOUT,
    self_subject_review, self_subject_rules_review, server_version,
};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::live::{HasCode, TransportError};

const REVIEW_PATH: &str = "/apis/authentication.k8s.io/v1/selfsubjectreviews";
const RULES_PATH: &str = "/apis/authorization.k8s.io/v1/selfsubjectrulesreviews";

/// The witness planted in every `extra` value that must never be kept.
const WITNESS: &str = "kd-witness";

fn read_fixture(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/identity")
        .join(name);
    std::fs::read_to_string(path).expect("fixture")
}

fn server_answering(fixture: &str) -> FakeApiServer {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::post(REVIEW_PATH),
        FakeResponse::json(201, &read_fixture(fixture)),
    );
    server
}

async fn confirmed(fixture: &str) -> ConfirmedIdentity {
    let server = server_answering(fixture);
    let check = self_subject_review(&server).await.expect("review");
    assert!(server.unmatched().is_empty());
    match check {
        IdentityCheck::Confirmed(identity) => {
            assert!(!format!("{identity:?}").contains(WITNESS), "{identity:?}");
            identity
        }
        IdentityCheck::Unavailable => panic!("the review answered"),
    }
}

#[tokio::test]
async fn the_review_is_a_json_post_of_an_empty_review() {
    let server = server_answering("review-gke.json");
    self_subject_review(&server).await.expect("review");
    let requests = server.requests_to(REVIEW_PATH);
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method, Method::POST);
    assert_eq!(request.accept(), Some("application/json"));
    assert_eq!(
        request
            .headers
            .get(http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    let body: serde_json::Value = serde_json::from_slice(&request.body).expect("JSON body");
    assert_eq!(body["kind"], "SelfSubjectReview");
    assert_eq!(body["apiVersion"], "authentication.k8s.io/v1");
    assert!(
        !request.has_authorization(),
        "the transport adds it, never this module"
    );
}

#[tokio::test]
async fn eks_uses_the_canonical_arn() {
    let identity = confirmed("review-eks.json").await;
    assert_eq!(
        identity.username,
        "arn:aws:iam::111122223333:role/platform-admin"
    );
    assert_eq!(identity.groups, ["platform-admins", "system:authenticated"]);
}

#[tokio::test]
async fn a_new_eks_session_is_the_same_identity() {
    let key = InstallKey::from_bytes([3; 32]);
    let first = confirmed("review-eks.json").await;
    let next = confirmed("review-eks-next-session.json").await;
    assert_eq!(first, next);
    assert_eq!(first.sub_partition(&key), next.sub_partition(&key));
}

#[tokio::test]
async fn gke_keeps_the_email_and_skips_the_user_assertion() {
    let identity = confirmed("review-gke.json").await;
    assert_eq!(
        identity,
        ConfirmedIdentity::new("alice@example.test", ["system:authenticated".to_string()])
    );
}

#[tokio::test]
async fn aks_keeps_the_upn_and_sorted_group_ids() {
    let identity = confirmed("review-aks.json").await;
    assert_eq!(identity.username, "alice@contoso.example");
    assert_eq!(
        identity.groups,
        [
            "0a9b8c7d-0000-0000-0000-00000000cafe",
            "5f1e0c3a-0000-0000-0000-00000000beef",
            "system:authenticated",
        ]
    );
}

#[tokio::test]
async fn providers_give_different_sub_partitions() {
    let key = InstallKey::from_bytes([3; 32]);
    let eks = confirmed("review-eks.json").await.sub_partition(&key);
    let gke = confirmed("review-gke.json").await.sub_partition(&key);
    let aks = confirmed("review-aks.json").await.sub_partition(&key);
    assert_ne!(eks, gke);
    assert_ne!(gke, aks);
    assert_eq!(eks.len(), 64);
}

#[tokio::test]
async fn before_1_28_the_identity_stays_unconfirmed() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::post(REVIEW_PATH),
        FakeResponse::kube_status(
            404,
            "NotFound",
            "the server could not find the requested resource",
        ),
    );
    assert_eq!(
        self_subject_review(&server).await,
        Ok(IdentityCheck::Unavailable)
    );
    // An unscripted server answers 404 too.
    assert_eq!(
        self_subject_review(&FakeApiServer::new()).await,
        Ok(IdentityCheck::Unavailable)
    );
}

#[tokio::test]
async fn refusals_and_transport_failures_are_coded() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::post(REVIEW_PATH),
        FakeResponse::kube_status(403, "Forbidden", "kd-witness message"),
    );
    server.on(RouteMatch::post(REVIEW_PATH), FakeResponse::status(401));
    server.on(
        RouteMatch::post(REVIEW_PATH),
        FakeResponse::fail(TransportError::Tls {
            server: "https://k8s.test:6443".to_string(),
            reason: "unknown issuer".to_string(),
        }),
    );
    server.on(
        RouteMatch::post(REVIEW_PATH),
        FakeResponse::json(
            201,
            r#"{"kind":"SelfSubjectReview","status":{"userInfo":{}}}"#,
        ),
    );

    let forbidden = self_subject_review(&server).await.expect_err("403");
    assert_eq!(
        forbidden,
        IdentityError::Status {
            code: Code::RbacForbidden,
            http_status: 403
        }
    );
    assert!(!format!("{forbidden:?} {forbidden}").contains(WITNESS));
    let unauthorized = self_subject_review(&server).await.expect_err("401");
    assert_eq!(unauthorized.code(), Code::AuthUnauthorized);
    let tls = self_subject_review(&server).await.expect_err("TLS");
    assert_eq!(tls.code(), Code::AuthTlsFailed);
    let empty = self_subject_review(&server).await.expect_err("no username");
    assert_eq!(empty, IdentityError::InvalidResponse);
    assert_eq!(empty.code(), Code::DecodeInvalidJson);
}

#[tokio::test]
async fn the_server_version_is_read() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get("/version"),
        FakeResponse::json(200, &read_fixture("version.json")),
    );
    let version = server_version(&server).await.expect("version");
    assert_eq!(version.git_version, "v1.34.1");
    server.assert_accept("/version", "application/json");
    let error = server_version(&FakeApiServer::new())
        .await
        .expect_err("404");
    assert_eq!(
        error,
        IdentityError::Status {
            code: Code::WatchError,
            http_status: 404
        }
    );
}

#[tokio::test(start_paused = true)]
async fn a_huge_body_is_refused() {
    let server = FakeApiServer::new();
    let huge = format!(
        r#"{{"kind":"SelfSubjectReview","status":{{"userInfo":{{"username":"{}"}}}}}}"#,
        "a".repeat(5 * 1024 * 1024)
    );
    server.on(
        RouteMatch::post(REVIEW_PATH),
        FakeResponse::json(201, &huge),
    );
    let error = self_subject_review(&server).await.expect_err("too large");
    assert!(matches!(
        error,
        IdentityError::Transport(TransportError::BodyTooLarge { .. })
    ));
}

#[tokio::test(start_paused = true)]
async fn a_stalled_body_times_out() {
    let server = FakeApiServer::new();
    // Headers arrive, then the body never ends (a stuck proxy).
    server.on(
        RouteMatch::post(REVIEW_PATH),
        FakeResponse::json(201, r#"{"kind":"SelfSubjectReview""#).then_hang(),
    );
    server.on(
        RouteMatch::post(RULES_PATH),
        FakeResponse::json(201, r#"{"kind":"SelfSubjectRulesReview""#).then_hang(),
    );
    server.on(
        RouteMatch::get("/version"),
        FakeResponse::json(200, r#"{"gitVersion":"#).then_hang(),
    );
    let started = tokio::time::Instant::now();
    let error = self_subject_review(&server).await.expect_err("stalled");
    assert_eq!(
        error,
        IdentityError::Timeout {
            seconds: REQUEST_TIMEOUT.as_secs()
        }
    );
    assert_eq!(error.code(), Code::WatchUnreachable);
    assert_eq!(started.elapsed(), REQUEST_TIMEOUT);
    let rules = self_subject_rules_review(&server, "payments")
        .await
        .expect_err("stalled");
    assert!(matches!(rules, IdentityError::Timeout { .. }));
    let version = server_version(&server).await.expect_err("stalled");
    assert!(matches!(version, IdentityError::Timeout { .. }));
}

#[tokio::test(start_paused = true)]
async fn headers_that_never_come_time_out_too() {
    let server = FakeApiServer::new();
    server.on(RouteMatch::post(REVIEW_PATH), FakeResponse::hang());
    let error = self_subject_review(&server).await.expect_err("no headers");
    assert!(matches!(error, IdentityError::Timeout { .. }));
}
