//! Who can read the Secrets of `payments`, and what the account of its Pods can do, on
//! 25/12/2026 at 14:06 UTC.

use kd_api::access::{
    AccessAnswer, AccessGap, AccessPlace, AccessQuery, AccessQuestion, AccessReport, AccessSource,
    AccessYou, Account, AccountAnswer, Grant, Held, Holder, HolderList, RbacList, RbacName,
    RightGroup, RightRow, SensitiveRight, WhoAnswer,
};
use kd_api::codes::param;
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::view::NamespaceFilter;
use kd_api::{Code, Kind, UnixMillis};

use crate::access::{AccessTab, AccessUi};
use crate::source::Fixture;
use crate::state::{Region, Screen, UiState};

/// 25/12/2026 14:06 UTC.
pub const ACCESS_NOW: UnixMillis = super::changes::CHANGES_NOW;

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(ToString::to_string).collect()
}

/// `plural.group`, `plural` of the core group or a URL, with its verbs.
pub fn held(resource: &str, verbs: &[&str]) -> Held {
    let (resource, group) = resource.split_once('.').unwrap_or((resource, ""));
    Held {
        resource: resource.to_string(),
        // A URL has none.
        groups: if resource.starts_with('/') {
            Vec::new()
        } else {
            words(&[group])
        },
        verbs: words(verbs),
    }
}

/// "" is every namespace.
pub fn place(namespace: &str) -> AccessPlace {
    if namespace.is_empty() {
        AccessPlace::Everywhere
    } else {
        AccessPlace::Namespaces(words(&[namespace]))
    }
}

fn name(text: &str) -> RbacName {
    match text.split_once('/') {
        Some((namespace, name)) => RbacName {
            namespace: Some(namespace.to_string()),
            name: name.to_string(),
        },
        None => RbacName {
            namespace: None,
            name: text.to_string(),
        },
    }
}

/// The binding and the role, `namespace/name` or `name`.
pub fn source(binding: &str, role: &str) -> AccessSource {
    AccessSource {
        binding: name(binding),
        role: name(role),
        group: None,
    }
}

/// An account with one right by each of `sources`.
pub fn holder(
    account: Account,
    held: &[Held],
    namespace: &str,
    names: &[&str],
    sources: &[AccessSource],
) -> Holder {
    Holder {
        account,
        held: held.to_vec(),
        place: place(namespace),
        names: words(names),
        grants: sources
            .iter()
            .map(|source| Grant {
                held: held.to_vec(),
                place: place(namespace),
                names: words(names),
                source: source.clone(),
            })
            .collect(),
    }
}

fn list(rows: Vec<Holder>) -> HolderList {
    HolderList {
        total: rows.len(),
        rows,
    }
}

/// Who can read the Secrets of `payments`.
pub fn who_answer() -> WhoAnswer {
    let read = [held("secrets", &["get", "list", "watch"])];
    let get = [held("secrets", &["get"])];
    let shell = [held("pods/exec", &["create"])];
    WhoAnswer {
        people: list(vec![
            holder(
                Account::group("sre"),
                &read,
                "",
                &[],
                &[source("sre-admin", "cluster-admin")],
            ),
            holder(
                Account::user("alice@example.com"),
                &read,
                "",
                &[],
                &[source("alice-admin", "cluster-admin")],
            ),
            holder(
                Account::group("payments-devs"),
                &read,
                "payments",
                &[],
                &[
                    source("payments/payments-devs-edit", "edit"),
                    source("payments/payments-devs-debug", "payments/debug"),
                ],
            ),
            holder(
                Account::user("bob@example.com"),
                &get,
                "payments",
                &[],
                &[source("payments/support-bob", "payments/support")],
            ),
        ]),
        service_accounts: list(vec![
            holder(
                Account::service_account("argocd", "argocd-application-controller"),
                &read,
                "",
                &[],
                &[source(
                    "argocd-application-controller",
                    "argocd-application-controller",
                )],
            ),
            holder(
                Account::service_account("external-secrets", "external-secrets"),
                &read,
                "",
                &[],
                &[source(
                    "external-secrets-controller",
                    "external-secrets-controller",
                )],
            ),
            holder(
                Account::service_account("payments", "api"),
                &get,
                "payments",
                &["db", "stripe-keys"],
                &[source("payments/api-secrets", "payments/api-secrets")],
            ),
        ]),
        by_pod: list(
            ["ci", "jobs", "migrations", "reports", "runner"]
                .iter()
                .map(|name| {
                    let binding = format!("payments/{name}-shell");
                    holder(
                        Account::service_account("payments", *name),
                        &shell,
                        "payments",
                        &[],
                        &[source(&binding, "payments/shell")],
                    )
                })
                .collect(),
        ),
        kubernetes: list(
            (1..=12)
                .map(|index| {
                    let name = format!("system:controller:controller-{index}");
                    holder(
                        Account::user(&name),
                        &read,
                        "",
                        &[],
                        &[source(&name, &name)],
                    )
                })
                .collect(),
        ),
    }
}

/// One right of the account of [`account_answer`].
pub fn right(
    group: RightGroup,
    held: &[Held],
    namespace: &str,
    names: &[&str],
    sources: &[AccessSource],
) -> RightRow {
    RightRow {
        group,
        held: held.to_vec(),
        place: place(namespace),
        names: words(names),
        sources: sources.to_vec(),
    }
}

/// What `payments/api` can do.
pub fn account_answer() -> AccountAnswer {
    let jobs = [source("payments/api-jobs", "payments/api-jobs")];
    let view = [source("payments/payments-view", "view")];
    let many: Vec<Held> = [
        "pods",
        "deployments.apps",
        "services",
        "configmaps",
        "statefulsets.apps",
        "daemonsets.apps",
        "replicasets.apps",
        "jobs.batch",
        "cronjobs.batch",
        "ingresses.networking.k8s.io",
        "persistentvolumeclaims",
        "endpoints",
        "serviceaccounts",
    ]
    .iter()
    .map(|resource| held(resource, &["get", "list", "watch"]))
    .collect();
    let rows = vec![
        right(
            RightGroup::Sensitive(SensitiveRight::ReadSecrets),
            &[held("secrets", &["get"])],
            "payments",
            &["db", "stripe-keys"],
            &[source("payments/api-secrets", "payments/api-secrets")],
        ),
        right(
            RightGroup::Sensitive(SensitiveRight::OpenShell),
            &[held("pods/exec", &["create"])],
            "payments",
            &[],
            &jobs,
        ),
        right(
            RightGroup::Sensitive(SensitiveRight::CreatePods),
            &[held("jobs.batch", &["create"])],
            "payments",
            &[],
            &jobs,
        ),
        right(
            RightGroup::Delete,
            &[held("jobs.batch", &["delete"])],
            "payments",
            &[],
            &jobs,
        ),
        right(
            RightGroup::Change,
            &[held("jobs.batch", &["patch"])],
            "payments",
            &[],
            &jobs,
        ),
        right(
            RightGroup::Change,
            &[held("leases.coordination.k8s.io", &["create", "update"])],
            "payments",
            &[],
            &[source("payments/api-leader", "payments/leader-election")],
        ),
        right(RightGroup::Read, &many, "payments", &[], &view),
        right(
            RightGroup::Read,
            &[held("nodes", &["get", "list"])],
            "",
            &[],
            &[
                source("api-nodes", "node-reader"),
                source("monitoring-nodes", "node-reader"),
            ],
        ),
    ];
    let discovery = source("system:discovery", "system:discovery");
    AccountAnswer {
        groups: words(&[
            "system:serviceaccounts",
            "system:serviceaccounts:payments",
            "system:authenticated",
        ]),
        pods: 3,
        unlimited: false,
        total: rows.len(),
        rows,
        as_everybody: vec![
            right(
                RightGroup::Read,
                &[held("/api/*", &["get"]), held("/version", &["get"])],
                "",
                &[],
                &[discovery],
            ),
            right(
                RightGroup::Other,
                &[held(
                    "selfsubjectaccessreviews.authorization.k8s.io",
                    &["create"],
                )],
                "",
                &[],
                &[source("system:basic-user", "system:basic-user")],
            ),
        ],
        without_role: vec![source("payments/api-old", "payments/api-old")],
        unread: Vec::new(),
    }
}

/// The question of the first tab as it opens on `payments`.
pub fn who_query(question: AccessQuestion) -> AccessQuery {
    AccessQuery::Who {
        question,
        namespaces: words(&["payments"]),
    }
}

/// The question about `payments/api`.
pub fn account_query() -> AccessQuery {
    AccessQuery::Account {
        account: Account::service_account("payments", "api"),
        groups: Vec::new(),
    }
}

/// A whole answer read at 14:06.
pub fn report(query: AccessQuery, answer: AccessAnswer) -> AccessReport {
    AccessReport {
        query,
        reading: false,
        read_at: Some(ACCESS_NOW),
        gaps: Vec::new(),
        answer: Some(answer),
        accounts: vec![
            Account::group("payments-devs"),
            Account::group("sre"),
            Account::group("system:authenticated"),
            Account::user("alice@example.com"),
            Account::user("bob@example.com"),
            Account::service_account("argocd", "argocd-application-controller"),
            Account::service_account("external-secrets", "external-secrets"),
            Account::service_account("payments", "api"),
            Account::service_account("payments", "ci"),
        ],
        you: Some(AccessYou {
            account: Account::user("kind-admin"),
            groups: words(&["ops", "system:authenticated"]),
        }),
    }
}

/// The answer the page opens with.
pub fn who_report() -> AccessReport {
    report(
        who_query(AccessQuestion::ReadSecrets),
        AccessAnswer::Who(who_answer()),
    )
}

/// The rights of `payments/api`.
pub fn account_report() -> AccessReport {
    report(account_query(), AccessAnswer::Account(account_answer()))
}

/// The user may not list the ClusterRoleBindings: what is given everywhere is not known.
pub fn incomplete_report() -> AccessReport {
    let mut answer = who_answer();
    for list in [
        &mut answer.people,
        &mut answer.service_accounts,
        &mut answer.kubernetes,
    ] {
        list.rows
            .retain(|holder| holder.place != AccessPlace::Everywhere);
        list.total = list.rows.len();
    }
    AccessReport {
        gaps: vec![refused(RbacList::ClusterRoleBindings, "kind-admin", &[])],
        ..report(
            who_query(AccessQuestion::ReadSecrets),
            AccessAnswer::Who(answer),
        )
    }
}

/// `list` is refused to `user`; it was read in the namespaces `read_in`.
pub fn refused(list: RbacList, user: &str, read_in: &[&str]) -> AccessGap {
    let command = format!(
        "kubectl auth can-i list {}.rbac.authorization.k8s.io --all-namespaces",
        list.plural()
    );
    AccessGap {
        list,
        code: Code::AccessForbidden,
        params: [
            (param::KIND.to_string(), list.title().to_string()),
            (param::USER.to_string(), user.to_string()),
            (param::COMMAND.to_string(), command),
        ]
        .into(),
        read_in: words(read_in),
    }
}

/// The kinds the page names.
pub fn kinds() -> KindList {
    let kind = |group: &str, plural: &str, name: &str, namespaced: bool| ResourceKind {
        id: ResourceId::of(group, plural),
        kind: Kind::Resource(ResourceId::of(group, plural)),
        name: name.to_string(),
        group: group.to_string(),
        version: "v1".to_string(),
        plural: plural.to_string(),
        namespaced,
        can_list: true,
        can_watch: true,
        category: match group {
            "rbac.authorization.k8s.io" => KindCategory::Access,
            "networking.k8s.io" => KindCategory::Network,
            "apps" | "batch" => KindCategory::Workloads,
            _ => match plural {
                "serviceaccounts" => KindCategory::Access,
                "nodes" | "namespaces" => KindCategory::Cluster,
                _ => KindCategory::Config,
            },
        },
        dedicated_page: false,
    };
    // Named by a right, without an entry in the sidebar.
    let hidden = |kind: ResourceKind| ResourceKind {
        can_list: false,
        ..kind
    };
    let rbac = "rbac.authorization.k8s.io";
    KindList {
        kinds: vec![
            ResourceKind {
                kind: Kind::Pod,
                category: KindCategory::Workloads,
                ..kind("", "pods", "Pod", true)
            },
            kind("apps", "deployments", "Deployment", true),
            kind("apps", "statefulsets", "StatefulSet", true),
            kind("apps", "daemonsets", "DaemonSet", true),
            hidden(kind("apps", "replicasets", "ReplicaSet", true)),
            kind("batch", "jobs", "Job", true),
            kind("batch", "cronjobs", "CronJob", true),
            kind("", "services", "Service", true),
            hidden(kind("", "endpoints", "Endpoints", true)),
            hidden(kind(
                "",
                "persistentvolumeclaims",
                "PersistentVolumeClaim",
                true,
            )),
            kind("networking.k8s.io", "ingresses", "Ingress", true),
            kind(
                "networking.k8s.io",
                "networkpolicies",
                "NetworkPolicy",
                true,
            ),
            ResourceKind {
                kind: Kind::ConfigMap,
                ..kind("", "configmaps", "ConfigMap", true)
            },
            ResourceKind {
                kind: Kind::Secret,
                ..kind("", "secrets", "Secret", true)
            },
            kind("coordination.k8s.io", "leases", "Lease", true),
            kind("", "nodes", "Node", false),
            kind("", "namespaces", "Namespace", false),
            kind("", "serviceaccounts", "ServiceAccount", true),
            kind(rbac, "roles", "Role", true),
            kind(rbac, "clusterroles", "ClusterRole", false),
            kind(rbac, "rolebindings", "RoleBinding", true),
            kind(rbac, "clusterrolebindings", "ClusterRoleBinding", false),
        ],
        ..KindList::default()
    }
}

/// The page on `payments`, with the focus.
pub fn access_ui() -> UiState {
    UiState {
        screen: Screen::Access,
        sidebar_cursor: Screen::Access.into(),
        focus: Region::Table,
        namespace: NamespaceFilter::from_names(["payments".to_string()]),
        ..UiState::default()
    }
}

/// The second tab, on `payments/api`.
pub fn account_ui() -> UiState {
    UiState {
        access: AccessUi {
            tab: AccessTab::Account,
            account: Some(Account::service_account("payments", "api")),
            ..AccessUi::default()
        },
        ..access_ui()
    }
}

/// The host with `report`.
pub fn access_fixture(report: AccessReport) -> Fixture {
    let mut fixture = super::issues_view();
    fixture.now = ACCESS_NOW;
    fixture.kinds = std::sync::Arc::new(kinds());
    fixture.data.access = Some(Box::new(report));
    fixture
}
