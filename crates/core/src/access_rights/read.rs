//! The reading of the roles and the bindings (Q8): four lists at the same time, in pages,
//! and who the API server says the user is.
//!
//! - **Bounded**: [`MAX_PAGES`] pages of [`PAGE_OBJECTS`] objects and [`MAX_PAGE_BYTES`] for a
//!   list, within [`LIST_DEADLINE`]. Past that the list is not whole, and it says so.
//! - **A refusal is not an empty list.** Every list that was not read to its end is an
//!   [`AccessGap`]; what was read of it still counts, as RBAC only adds rights.
//! - **By namespace when the whole cluster is refused**: the Roles and the RoleBindings of
//!   [`MAX_NAMESPACES`] namespaces the caller names, one after the other.
//! - **No retry**: the user reads again.

use std::time::Duration;

use bytes::Bytes;
use http::{HeaderValue, StatusCode, header};
use kd_api::access::{AccessGap, AccessYou, Account, RbacList};
use kd_api::codes::param;
use kd_api::{Code, Params};

use super::model::Rbac;
use crate::identity::rbac_user;
use crate::live::{ApiTransport, HasCode, TransportError, params_of};
use crate::overview::probe::percent_encode;

/// The objects of one page.
pub const PAGE_OBJECTS: usize = 500;

/// The most pages read of a list: 10 000 objects.
pub const MAX_PAGES: usize = 20;

/// The most bytes of one page.
const MAX_PAGE_BYTES: usize = 32 * 1024 * 1024;

/// The longest wait for a whole list.
pub const LIST_DEADLINE: Duration = Duration::from_secs(60);

/// The most namespaces read one by one.
pub const MAX_NAMESPACES: usize = 10;

/// What came of a reading.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reading {
    /// The roles and the bindings.
    pub rbac: Rbac,
    /// The lists that are not whole.
    pub gaps: Vec<AccessGap>,
    /// Who the user is, when the server says it.
    pub you: Option<AccessYou>,
}

/// Reads the RBAC of the cluster. `namespaces` are the ones read by themselves when the
/// whole cluster is refused.
pub async fn read(transport: &dyn ApiTransport, namespaces: &[String]) -> Reading {
    let [cluster_roles, roles, cluster_role_bindings, role_bindings] =
        RbacList::ALL.map(|list| read_list(transport, list, namespaces));
    let (cluster_roles, roles, cluster_role_bindings, role_bindings, you) = tokio::join!(
        cluster_roles,
        roles,
        cluster_role_bindings,
        role_bindings,
        rbac_user(transport),
    );
    let mut reading = Reading {
        you: you.ok().flatten().map(|(name, groups)| AccessYou {
            account: Account::user(super::model::clean(name)),
            groups: groups.into_iter().map(super::model::clean).collect(),
        }),
        ..Reading::default()
    };
    for (rbac, gap) in [cluster_roles, roles, cluster_role_bindings, role_bindings] {
        reading.rbac.absorb(rbac);
        reading.gaps.extend(gap);
    }
    reading
}

async fn read_list(
    transport: &dyn ApiTransport,
    list: RbacList,
    namespaces: &[String],
) -> (Rbac, Option<AccessGap>) {
    let mut rbac = Rbac::default();
    let Err((code, params)) = read_pages(transport, list, None, &mut rbac).await else {
        rbac.read_whole(list, None);
        return (rbac, None);
    };
    let mut read_in = Vec::new();
    if code == Code::AccessForbidden && list.is_namespaced() {
        for namespace in namespaces.iter().take(MAX_NAMESPACES) {
            match read_pages(transport, list, Some(namespace), &mut rbac).await {
                Ok(()) => {
                    rbac.read_whole(list, Some(namespace));
                    read_in.push(namespace.clone());
                }
                Err((Code::AccessForbidden, _)) => {}
                // The cluster does not answer: the next ones would only wait.
                Err(_) => break,
            }
        }
    }
    let gap = AccessGap {
        list,
        code,
        params,
        read_in,
    };
    (rbac, Some(gap))
}

/// Reads `list` to its end, in `namespace` or in the whole cluster.
async fn read_pages(
    transport: &dyn ApiTransport,
    list: RbacList,
    namespace: Option<&str>,
    rbac: &mut Rbac,
) -> Result<(), (Code, Params)> {
    let failed = |code: Code| {
        let kind = params_of([(param::KIND, Some(list.title().to_string()))]);
        (code, kind)
    };
    let pages = async {
        let place = match namespace {
            // The name of a namespace is one of the cluster, or one the user typed.
            Some(namespace) => format!("namespaces/{}/", percent_encode(namespace)),
            None => String::new(),
        };
        let mut next = String::new();
        for _ in 0..MAX_PAGES {
            let path = format!(
                "/apis/rbac.authorization.k8s.io/v1/{place}{}?limit={PAGE_OBJECTS}{next}",
                list.plural(),
            );
            let body = get(transport, &path, failed).await?;
            let page = rbac
                .add(list, &body)
                .map_err(|_| failed(Code::AccessFailed))?;
            match page.next {
                Some(token) => next = format!("&continue={}", percent_encode(&token)),
                None => return Ok(()),
            }
        }
        Err(failed(Code::AccessTooMany))
    };
    match tokio::time::timeout(LIST_DEADLINE, pages).await {
        Ok(outcome) => outcome,
        Err(_) => Err(failed(Code::AccessTimeout)),
    }
}

/// The body of one page.
async fn get(
    transport: &dyn ApiTransport,
    path: &str,
    failed: impl Fn(Code) -> (Code, Params),
) -> Result<Bytes, (Code, Params)> {
    let below = |error: TransportError| match error {
        TransportError::Timeout { .. } => failed(Code::AccessTimeout),
        TransportError::BodyInterrupted
        | TransportError::BodyTooLarge { .. }
        | TransportError::Cancelled => failed(Code::AccessFailed),
        // About the connection, not about this list.
        error => (error.code(), error.params()),
    };
    let request = http::Request::get(path)
        .header(header::ACCEPT, HeaderValue::from_static("application/json"))
        .body(Vec::new())
        .map_err(|_| failed(Code::AccessFailed))?;
    let response = transport.send(request).await.map_err(below)?;
    match response.status() {
        status if status.is_success() => {}
        StatusCode::FORBIDDEN => return Err(failed(Code::AccessForbidden)),
        StatusCode::UNAUTHORIZED => return Err((Code::AuthUnauthorized, Params::new())),
        StatusCode::TOO_MANY_REQUESTS => return Err((Code::WatchThrottled, Params::new())),
        _ => return Err(failed(Code::AccessFailed)),
    }
    response
        .into_body()
        .collect_limited(MAX_PAGE_BYTES)
        .await
        .map_err(below)
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use kd_api::access::{AccessQuestion, RbacName};

    use super::*;
    use crate::access_rights::{Found, who};
    use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

    const ROOT: &str = "/apis/rbac.authorization.k8s.io/v1";
    const REVIEW: &str = "/apis/authentication.k8s.io/v1/selfsubjectreviews";

    fn path(list: RbacList) -> String {
        format!("{ROOT}/{}", list.plural())
    }

    fn list(items: &str, next: &str) -> FakeResponse {
        FakeResponse::json(
            200,
            &format!(r#"{{"metadata":{{"continue":"{next}"}},"items":[{items}]}}"#),
        )
    }

    fn role(namespace: &str, name: &str) -> String {
        format!(
            r#"{{"metadata":{{"namespace":"{namespace}","name":"{name}"}},
                "rules":[{{"apiGroups":[""],"resources":["secrets"],"verbs":["get"]}}]}}"#
        )
    }

    fn binding(namespace: &str, name: &str, role: &str, user: &str) -> String {
        let kind = if namespace.is_empty() {
            "ClusterRole"
        } else {
            "Role"
        };
        format!(
            r#"{{"metadata":{{"namespace":"{namespace}","name":"{name}"}},
                "roleRef":{{"kind":"{kind}","name":"{role}"}},
                "subjects":[{{"kind":"User","name":"{user}"}}]}}"#
        )
    }

    /// A server with one ClusterRole `r` given to `alice` everywhere, one Role `r` of `a`
    /// given to `bob`.
    fn server() -> FakeApiServer {
        let server = FakeApiServer::new();
        for (kind, items) in [
            (RbacList::ClusterRoles, role("", "r")),
            (RbacList::Roles, role("a", "r")),
            (
                RbacList::ClusterRoleBindings,
                binding("", "b", "r", "alice"),
            ),
            (RbacList::RoleBindings, binding("a", "b", "r", "bob")),
        ] {
            server.always(RouteMatch::get(&path(kind)), list(&items, ""));
        }
        server
    }

    /// The same, where `refused` answers 403.
    fn server_without(refused: &[RbacList]) -> FakeApiServer {
        let server = FakeApiServer::new();
        for kind in refused {
            server.always(
                RouteMatch::get(&path(*kind)),
                FakeResponse::kube_status(403, "Forbidden", "no"),
            );
        }
        for (kind, items) in [
            (RbacList::ClusterRoles, role("", "r")),
            (RbacList::Roles, role("a", "r")),
            (
                RbacList::ClusterRoleBindings,
                binding("", "b", "r", "alice"),
            ),
            (RbacList::RoleBindings, binding("a", "b", "r", "bob")),
        ] {
            if !refused.contains(&kind) {
                server.always(RouteMatch::get(&path(kind)), list(&items, ""));
            }
        }
        server
    }

    fn readers(reading: &Reading) -> Vec<String> {
        who(&reading.rbac, &AccessQuestion::ReadSecrets, &[])
            .people
            .rows
            .into_iter()
            .map(|holder| holder.account.name)
            .collect()
    }

    fn names(namespaces: &[&str]) -> Vec<String> {
        namespaces.iter().map(ToString::to_string).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn four_lists_and_no_secret() {
        let server = server();
        server.always(
            RouteMatch::post(REVIEW),
            FakeResponse::json(
                201,
                r#"{"kind":"SelfSubjectReview","status":{"userInfo":{
                    "username":"arn:aws:sts::1:assumed-role/admin/jane",
                    "groups":["sre","system:authenticated"]}}}"#,
            ),
        );
        let reading = read(&server, &names(&["a"])).await;
        assert_eq!(readers(&reading), ["alice", "bob"]);
        assert!(reading.gaps.is_empty());
        let you = reading.you.expect("the server said it");
        // The name RBAC compares, not the one of the identity.
        assert_eq!(
            you.account,
            Account::user("arn:aws:sts::1:assumed-role/admin/jane"),
        );
        assert_eq!(you.groups, ["sre", "system:authenticated"]);
        assert_eq!(server.requests().len(), 5);
        assert!(server.unmatched().is_empty());
        for request in server.requests() {
            assert!(!request.path.contains("secrets"), "{}", request.path);
            if request.method == http::Method::GET {
                assert_eq!(request.query_value("limit").as_deref(), Some("500"));
                assert_eq!(request.query_value("watch"), None);
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_list_is_read_page_after_page() {
        let server = FakeApiServer::new();
        let bindings = path(RbacList::ClusterRoleBindings);
        server.always(
            RouteMatch::get(&bindings).query("continue", "a/b=="),
            list(&binding("", "2", "r", "bob"), ""),
        );
        server.on(
            RouteMatch::get(&bindings),
            list(&binding("", "1", "r", "alice"), "a/b=="),
        );
        server.always(
            RouteMatch::get(&path(RbacList::ClusterRoles)),
            list(&role("", "r"), ""),
        );
        for kind in [RbacList::Roles, RbacList::RoleBindings] {
            server.always(RouteMatch::get(&path(kind)), list("", ""));
        }
        let reading = read(&server, &[]).await;
        assert!(reading.gaps.is_empty(), "{:?}", reading.gaps);
        assert_eq!(readers(&reading), ["alice", "bob"]);
        assert_eq!(server.requests_to(&bindings).len(), 2);
        // The server does not say who the user is: only that is missing.
        assert_eq!(reading.you, None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_list_without_an_end_stops_and_says_it() {
        let server = FakeApiServer::new();
        let mut items = String::new();
        for index in 0..PAGE_OBJECTS {
            let comma = if index == 0 { "" } else { "," };
            write!(
                items,
                "{comma}{}",
                binding("", &index.to_string(), "r", "alice")
            )
            .expect("a string");
        }
        let bindings = path(RbacList::ClusterRoleBindings);
        server.always(RouteMatch::get(&bindings), list(&items, "more"));
        for kind in [
            RbacList::ClusterRoles,
            RbacList::Roles,
            RbacList::RoleBindings,
        ] {
            server.always(RouteMatch::get(&path(kind)), list("", ""));
        }
        let reading = read(&server, &[]).await;
        assert_eq!(server.requests_to(&bindings).len(), MAX_PAGES);
        assert_eq!(reading.rbac.bindings().len(), MAX_PAGES * PAGE_OBJECTS);
        assert_eq!(reading.gaps.len(), 1);
        assert_eq!(reading.gaps[0].list, RbacList::ClusterRoleBindings);
        assert_eq!(reading.gaps[0].code, Code::AccessTooMany);
    }

    #[tokio::test(start_paused = true)]
    async fn a_refusal_is_said_and_the_rest_still_counts() {
        let server = server_without(&[RbacList::ClusterRoleBindings]);
        let reading = read(&server, &names(&["a"])).await;
        assert_eq!(readers(&reading), ["bob"]);
        assert_eq!(
            reading.gaps,
            [AccessGap {
                list: RbacList::ClusterRoleBindings,
                code: Code::AccessForbidden,
                params: params_of([(param::KIND, Some("ClusterRoleBindings".to_string()))]),
                read_in: Vec::new(),
            }],
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_whole_cluster_refused_the_namespaces_are_read() {
        let server = server_without(&[RbacList::Roles, RbacList::RoleBindings]);
        for (namespace, allowed) in [("a", true), ("b", false), ("c", true)] {
            for (kind, item) in [
                ("roles", role(namespace, "r")),
                ("rolebindings", binding(namespace, "b", "r", namespace)),
            ] {
                let answer = if allowed {
                    list(&item, "")
                } else {
                    FakeResponse::kube_status(403, "Forbidden", "no")
                };
                server.always(
                    RouteMatch::get(&format!("{ROOT}/namespaces/{namespace}/{kind}")),
                    answer,
                );
            }
        }
        let reading = read(&server, &names(&["a", "b", "c"])).await;
        assert_eq!(readers(&reading), ["alice", "a", "c"]);
        let gaps: Vec<_> = reading
            .gaps
            .iter()
            .map(|gap| (gap.list, gap.code, gap.read_in.join(" ")))
            .collect();
        assert_eq!(
            gaps,
            [
                (RbacList::Roles, Code::AccessForbidden, "a c".to_string()),
                (
                    RbacList::RoleBindings,
                    Code::AccessForbidden,
                    "a c".to_string()
                ),
            ],
        );
        let role = |namespace: &str| RbacName {
            namespace: Some(namespace.to_string()),
            name: "gone".to_string(),
        };
        assert_eq!(reading.rbac.role(&role("a")), Found::Missing);
        assert_eq!(reading.rbac.role(&role("b")), Found::Unread);

        // Ten of them at most.
        let many: Vec<String> = (0..30).map(|index| format!("n{index}")).collect();
        let server = server_without(&[RbacList::Roles]);
        for namespace in &many {
            server.always(
                RouteMatch::get(&format!("{ROOT}/namespaces/{namespace}/roles")),
                FakeResponse::kube_status(403, "Forbidden", "no"),
            );
        }
        read(&server, &many).await;
        let asked = server
            .requests()
            .iter()
            .filter(|request| request.path.contains("/namespaces/"))
            .count();
        assert_eq!(asked, MAX_NAMESPACES);
    }

    #[tokio::test(start_paused = true)]
    async fn a_list_that_fails_is_never_an_empty_one() {
        for (answer, code) in [
            (FakeResponse::hang(), Code::AccessTimeout),
            (FakeResponse::json(200, "<html>"), Code::AccessFailed),
            (FakeResponse::json(200, "{}"), Code::AccessFailed),
            (
                FakeResponse::kube_status(500, "InternalError", "no"),
                Code::AccessFailed,
            ),
            (
                FakeResponse::kube_status(410, "Expired", "no"),
                Code::AccessFailed,
            ),
            (
                FakeResponse::kube_status(401, "Unauthorized", "no"),
                Code::AuthUnauthorized,
            ),
            (
                FakeResponse::kube_status(429, "TooManyRequests", "no"),
                Code::WatchThrottled,
            ),
        ] {
            let server = FakeApiServer::new();
            server.always(RouteMatch::get(&path(RbacList::RoleBindings)), answer);
            for kind in [
                RbacList::ClusterRoles,
                RbacList::Roles,
                RbacList::ClusterRoleBindings,
            ] {
                server.always(RouteMatch::get(&path(kind)), list("", ""));
            }
            let reading = read(&server, &names(&["a"])).await;
            let gaps: Vec<_> = reading
                .gaps
                .iter()
                .map(|gap| (gap.list, gap.code))
                .collect();
            assert_eq!(gaps, [(RbacList::RoleBindings, code)]);
            assert_eq!(server.requests_to(&path(RbacList::RoleBindings)).len(), 1);
        }
    }
}
