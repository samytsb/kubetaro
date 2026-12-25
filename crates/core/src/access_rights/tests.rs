//! The evaluator, one case at a time: each is a sentence of the Kubernetes documentation of
//! RBAC, or a line of its authorizer.

use kd_api::access::{
    AccessPlace, AccessQuestion, AccessRight, AccessTarget, Account, AccountAnswer, HolderList,
    RbacList, RbacName, RightGroup, SensitiveRight, WhoAnswer,
};
use serde_json::{Value, json};

use super::*;

/// The RBAC of a cluster, every list read to its end.
#[derive(Default)]
struct Cluster {
    lists: [Vec<Value>; 4],
}

impl Cluster {
    /// A role. `namespace` empty: a ClusterRole.
    fn role(mut self, namespace: &str, name: &str, rules: Value) -> Self {
        let place = usize::from(!namespace.is_empty());
        self.lists[place].push(json!({"metadata": meta(namespace, name), "rules": rules}));
        self
    }

    /// A binding of `role` (`Role/x`, `ClusterRole/x`). `namespace` empty: a
    /// ClusterRoleBinding.
    fn bind(mut self, namespace: &str, name: &str, role: &str, subjects: &[Value]) -> Self {
        let (kind, role) = role.split_once('/').expect("kind/name");
        let place = 2 + usize::from(!namespace.is_empty());
        self.lists[place].push(json!({
            "metadata": meta(namespace, name),
            "roleRef": {"apiGroup": "rbac.authorization.k8s.io", "kind": kind, "name": role},
            "subjects": subjects,
        }));
        self
    }

    fn read(self) -> Rbac {
        let mut rbac = Rbac::default();
        for (list, items) in RbacList::ALL.into_iter().zip(self.lists) {
            let body = json!({"kind": "List", "metadata": {}, "items": items}).to_string();
            rbac.add(list, body.as_bytes()).expect("a list");
            rbac.read_whole(list, None);
        }
        rbac
    }
}

fn meta(namespace: &str, name: &str) -> Value {
    if namespace.is_empty() {
        json!({"name": name})
    } else {
        json!({"namespace": namespace, "name": name})
    }
}

fn user(name: &str) -> Value {
    json!({"kind": "User", "apiGroup": "rbac.authorization.k8s.io", "name": name})
}

fn group(name: &str) -> Value {
    json!({"kind": "Group", "apiGroup": "rbac.authorization.k8s.io", "name": name})
}

fn sa(namespace: &str, name: &str) -> Value {
    json!({"kind": "ServiceAccount", "namespace": namespace, "name": name})
}

fn rule(groups: &[&str], resources: &[&str], verbs: &[&str]) -> Value {
    json!({"apiGroups": groups, "resources": resources, "verbs": verbs})
}

fn named(groups: &[&str], resources: &[&str], verbs: &[&str], names: &[&str]) -> Value {
    json!({"apiGroups": groups, "resources": resources, "verbs": verbs, "resourceNames": names})
}

fn everything() -> Value {
    json!([rule(&["*"], &["*"], &["*"]), {"nonResourceURLs": ["*"], "verbs": ["*"]}])
}

/// The answer to `question` in `namespaces`.
fn ask(rbac: &Rbac, question: AccessQuestion, namespaces: &[&str]) -> WhoAnswer {
    let namespaces: Vec<String> = namespaces.iter().map(ToString::to_string).collect();
    who(rbac, &question, &namespaces)
}

fn right(verb: &str, group: &str, resource: &str, namespaced: bool) -> AccessQuestion {
    AccessQuestion::Other(AccessRight {
        verb: verb.to_string(),
        on: AccessTarget::Resource {
            group: group.to_string(),
            resource: resource.to_string(),
            namespaced,
        },
    })
}

/// One line per account: `account | what it holds | where | only these names`.
fn lines(list: &HolderList) -> Vec<String> {
    assert_eq!(list.total, list.rows.len());
    list.rows
        .iter()
        .map(|holder| {
            [
                label(&holder.account),
                held(&holder.held),
                place(&holder.place),
                holder.names.join(" "),
            ]
            .join(" | ")
        })
        .collect()
}

fn label(account: &Account) -> String {
    if account.namespace.is_empty() {
        account.name.clone()
    } else {
        format!("{}/{}", account.namespace, account.name)
    }
}

fn held(held: &[kd_api::access::Held]) -> String {
    held.iter()
        .map(|held| format!("{}: {}", held.resource, held.verbs.join(" ")))
        .collect::<Vec<_>>()
        .join(", ")
}

fn place(place: &AccessPlace) -> String {
    match place {
        AccessPlace::Everywhere => "everywhere".to_string(),
        AccessPlace::Namespaces(namespaces) => namespaces.join(" "),
    }
}

/// Who has `question` in `payments`, by name.
fn who_in_payments(rbac: &Rbac, question: AccessQuestion) -> Vec<String> {
    lines(&ask(rbac, question, &["payments"]).people)
}

/// What `account` can do, one line per row: `section | what | where | names | role`.
fn rights(rbac: &Rbac, account: &Account) -> (AccountAnswer, Vec<String>) {
    let answer = super::account(rbac, &Served::of(&[]), account, &[]);
    let rows = rows(&answer.rows);
    (answer, rows)
}

fn rows(rows: &[kd_api::access::RightRow]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            let section = match row.group {
                RightGroup::Sensitive(right) => format!("{right:?}"),
                section => format!("{section:?}"),
            };
            [
                section,
                held(&row.held),
                place(&row.place),
                row.names.join(" "),
                row.sources[0].role.name.clone(),
            ]
            .join(" | ")
        })
        .collect()
}

/// One user, `u`, with one role of these rules in the whole cluster.
fn with_rules(rules: Value) -> Rbac {
    Cluster::default()
        .role("", "r", rules)
        .bind("", "b", "ClusterRole/r", &[user("u")])
        .read()
}

/// Whether `u` has the right with these rules.
fn allows(rules: Value, question: AccessQuestion) -> bool {
    !ask(&with_rules(rules), question, &[])
        .people
        .rows
        .is_empty()
}

// ------------------------------------------------------------------ one rule

#[test]
fn a_star_is_every_verb_group_or_resource() {
    let pods = || right("delete", "", "pods", true);
    assert!(allows(json!([rule(&[""], &["pods"], &["*"])]), pods()));
    assert!(allows(
        json!([rule(&["*"], &["pods"], &["delete"])]),
        pods()
    ));
    assert!(allows(json!([rule(&[""], &["*"], &["delete"])]), pods()));
    assert!(!allows(json!([rule(&["apps"], &["*"], &["*"])]), pods()));
    assert!(!allows(json!([rule(&[""], &["pods"], &["get"])]), pods()));
    // A star is a whole word.
    assert!(!allows(json!([rule(&[""], &["po*"], &["delete"])]), pods()));
}

#[test]
fn a_subresource_is_not_its_resource() {
    let exec = || right("create", "", "pods/exec", true);
    assert!(allows(
        json!([rule(&[""], &["pods/exec"], &["create"])]),
        exec()
    ));
    assert!(allows(json!([rule(&[""], &["*"], &["create"])]), exec()));
    assert!(allows(
        json!([rule(&[""], &["*/exec"], &["create"])]),
        exec()
    ));
    assert!(!allows(
        json!([rule(&[""], &["pods"], &["create"])]),
        exec()
    ));
    assert!(!allows(
        json!([rule(&[""], &["pods/*"], &["create"])]),
        exec()
    ));
    let scale = || right("update", "apps", "deployments/scale", true);
    assert!(allows(
        json!([rule(&["*"], &["*/scale"], &["update"])]),
        scale()
    ));
    assert!(!allows(
        json!([rule(&["*"], &["*/scale"], &["update"])]),
        right("update", "apps", "deployments", true),
    ));
}

#[test]
fn a_url_is_covered_whole_or_by_its_start() {
    let metrics = |url: &str| {
        AccessQuestion::Other(AccessRight {
            verb: "get".to_string(),
            on: AccessTarget::Url(url.to_string()),
        })
    };
    let urls = |urls: &[&str]| json!([{"nonResourceURLs": urls, "verbs": ["get"]}]);
    assert!(allows(urls(&["/metrics"]), metrics("/metrics")));
    assert!(allows(urls(&["*"]), metrics("/metrics")));
    assert!(allows(urls(&["/healthz/*"]), metrics("/healthz/etcd")));
    assert!(!allows(urls(&["/healthz/*"]), metrics("/healthz")));
    assert!(!allows(urls(&["/metrics"]), metrics("/metrics/cadvisor")));
    assert!(!allows(
        json!([rule(&["*"], &["*"], &["*"])]),
        metrics("/metrics")
    ));
    // A RoleBinding gives none of them.
    let rbac = Cluster::default()
        .role("", "r", urls(&["*"]))
        .bind("payments", "b", "ClusterRole/r", &[user("u")])
        .read();
    assert!(who_in_payments(&rbac, metrics("/metrics")).is_empty());
}

#[test]
fn names_limit_a_right_to_these_objects() {
    let rules = json!([named(
        &[""],
        &["secrets"],
        &["get", "list", "deletecollection", "create"],
        &["stripe", "db", "db"],
    )]);
    let rbac = with_rules(rules);
    assert_eq!(
        who_in_payments(&rbac, AccessQuestion::ReadSecrets),
        ["u | secrets: get list | everywhere | db stripe"],
    );
    // An apply can create an object by its name; nothing deletes a collection by it.
    assert_eq!(
        who_in_payments(&rbac, right("create", "", "secrets", true)),
        ["u | secrets: create | everywhere | db stripe"],
    );
    assert!(who_in_payments(&rbac, right("deletecollection", "", "secrets", true)).is_empty());
}

#[test]
fn every_object_says_more_than_some_of_them() {
    let rbac = with_rules(json!([
        named(&[""], &["secrets"], &["get", "watch"], &["db"]),
        rule(&[""], &["secrets"], &["get"]),
    ]));
    let answer = ask(&rbac, AccessQuestion::ReadSecrets, &[]);
    assert_eq!(lines(&answer.people), ["u | secrets: get | everywhere | "]);
    let grants = &answer.people.rows[0].grants;
    assert_eq!(grants.len(), 2);
    assert_eq!(held(&grants[1].held), "secrets: watch");
    assert_eq!(grants[1].names, ["db"]);
}

// ------------------------------------------------------------------ bindings

#[test]
fn a_cluster_role_given_by_a_role_binding_counts_in_its_namespace() {
    let rbac = Cluster::default()
        .role(
            "",
            "edit",
            json!([rule(
                &[""],
                &["secrets", "nodes", "persistentvolumes"],
                &["get", "create"]
            )]),
        )
        .bind("payments", "b", "ClusterRole/edit", &[group("dev")])
        .read();
    assert_eq!(
        who_in_payments(&rbac, AccessQuestion::ReadSecrets),
        ["dev | secrets: get | payments | "],
    );
    let elsewhere = ask(&rbac, AccessQuestion::ReadSecrets, &["billing"]);
    assert_eq!(elsewhere, WhoAnswer::default());
    assert_eq!(
        lines(&ask(&rbac, AccessQuestion::ReadSecrets, &[]).people),
        ["dev | secrets: get | payments | "],
    );
    // Nothing on what has no namespace.
    assert!(who_in_payments(&rbac, right("get", "", "nodes", false)).is_empty());
    let (_, rows) = rights(&rbac, &Account::group("dev"));
    assert_eq!(
        rows,
        [
            "ReadSecrets | secrets: get | payments |  | edit",
            "Change | secrets: create | payments |  | edit",
        ],
    );
}

#[test]
fn a_role_binding_gives_the_namespace_itself() {
    let rules = json!([rule(&[""], &["namespaces"], &["*"])]);
    let rbac = Cluster::default()
        .role("", "r", rules)
        .role(
            "payments",
            "one",
            json!([named(&[""], &["namespaces"], &["delete"], &["payments"])]),
        )
        .role(
            "payments",
            "other",
            json!([named(&[""], &["namespaces"], &["delete"], &["billing"])]),
        )
        .bind("payments", "all", "ClusterRole/r", &[user("all")])
        .bind("payments", "one", "Role/one", &[user("one")])
        .bind("payments", "other", "Role/other", &[user("other")])
        .read();
    assert_eq!(
        who_in_payments(&rbac, right("delete", "", "namespaces", false)),
        [
            "all | namespaces: delete | payments | ",
            "one | namespaces: delete | payments | ",
        ],
    );
    for verb in ["list", "create", "deletecollection"] {
        assert!(who_in_payments(&rbac, right(verb, "", "namespaces", false)).is_empty());
    }
    let (_, rows) = rights(&rbac, &Account::user("all"));
    assert_eq!(
        rows,
        [
            "ChangeNamespaces | namespaces: update patch | payments |  | r",
            "Delete | namespaces: delete | payments |  | r",
            "Read | namespaces: get | payments |  | r",
        ],
    );
    assert_eq!(
        rights(&rbac, &Account::user("one")).1,
        ["Delete | namespaces: delete | payments |  | one"],
    );
    assert!(rights(&rbac, &Account::user("other")).1.is_empty());
}

#[test]
fn a_role_is_the_one_of_the_namespace_of_its_binding() {
    let rbac = Cluster::default()
        .role("billing", "r", json!([rule(&[""], &["secrets"], &["get"])]))
        .role("payments", "r", json!([rule(&[""], &["pods"], &["get"])]))
        .bind("payments", "b", "Role/r", &[user("u")])
        // No server takes it; it gives nothing.
        .bind("", "b", "Role/r", &[user("u")])
        .read();
    assert!(who_in_payments(&rbac, AccessQuestion::ReadSecrets).is_empty());
    assert_eq!(
        rights(&rbac, &Account::user("u")).1,
        ["Read | pods: get | payments |  | r"],
    );
}

#[test]
fn a_binding_without_its_role_gives_nothing_and_the_others_count() {
    let rbac = Cluster::default()
        .role("", "view", json!([rule(&[""], &["pods"], &["list"])]))
        .bind("payments", "gone", "Role/gone", &[user("u")])
        .bind("", "also-gone", "ClusterRole/gone", &[user("u")])
        .bind("payments", "view", "ClusterRole/view", &[user("u")])
        .read();
    let (answer, rows) = rights(&rbac, &Account::user("u"));
    assert_eq!(rows, ["Read | pods: list | payments |  | view"]);
    let names: Vec<_> = answer
        .without_role
        .iter()
        .map(|source| source.binding.name.as_str())
        .collect();
    assert_eq!(names, ["also-gone", "gone"]);
    assert!(answer.unread.is_empty());
    assert_eq!(
        ask(&rbac, AccessQuestion::Everything, &[]),
        WhoAnswer::default()
    );
}

#[test]
fn a_role_that_was_not_read_is_not_a_missing_one() {
    let bindings = Cluster::default()
        .bind("payments", "a", "Role/r", &[user("u")])
        .bind("billing", "b", "Role/r", &[user("u")])
        .bind("", "c", "ClusterRole/r", &[user("u")]);
    let mut rbac = Rbac::default();
    for (list, items) in RbacList::ALL.into_iter().zip(bindings.lists).skip(2) {
        let body = json!({"items": items}).to_string();
        rbac.add(list, body.as_bytes()).expect("a list");
        rbac.read_whole(list, None);
    }
    // The Roles of one namespace only.
    rbac.read_whole(RbacList::Roles, Some("payments"));
    let (answer, rows) = rights(&rbac, &Account::user("u"));
    assert!(rows.is_empty());
    let names = |sources: &[kd_api::access::AccessSource]| -> Vec<String> {
        sources
            .iter()
            .map(|source| source.binding.name.clone())
            .collect()
    };
    assert_eq!(names(&answer.without_role), ["a"]);
    assert_eq!(names(&answer.unread), ["c", "b"]);
    let cluster_role = RbacName {
        namespace: None,
        name: "r".to_string(),
    };
    assert_eq!(rbac.role(&cluster_role), Found::Unread);
}

// ------------------------------------------------------------------ subjects

#[test]
fn the_namespace_of_a_service_account() {
    let rules = json!([rule(&[""], &["secrets"], &["get"])]);
    let without = json!({"kind": "ServiceAccount", "name": "api"});
    let rbac = Cluster::default()
        .role("", "r", rules)
        .bind(
            "payments",
            "own",
            "ClusterRole/r",
            std::slice::from_ref(&without),
        )
        .bind("payments", "far", "ClusterRole/r", &[sa("ci", "runner")])
        // There is no namespace to take: the server matches nobody.
        .bind("", "nobody", "ClusterRole/r", &[without])
        .read();
    let answer = ask(&rbac, AccessQuestion::ReadSecrets, &[]);
    assert_eq!(
        lines(&answer.service_accounts),
        [
            "ci/runner | secrets: get | payments | ",
            "payments/api | secrets: get | payments | ",
        ],
    );
    assert_eq!(answer.people.total, 0);
}

#[test]
fn a_service_account_by_its_user_name() {
    let rbac = Cluster::default()
        .role("", "r", json!([rule(&[""], &["secrets"], &["get"])]))
        .bind(
            "",
            "b",
            "ClusterRole/r",
            &[
                user("system:serviceaccount:payments:api"),
                sa("payments", "api"),
            ],
        )
        .read();
    let answer = ask(&rbac, AccessQuestion::ReadSecrets, &[]);
    assert_eq!(
        lines(&answer.service_accounts),
        ["payments/api | secrets: get | everywhere | "],
    );
    assert_eq!(answer.service_accounts.rows[0].grants.len(), 1);
    assert_eq!(answer.kubernetes.total, 0);
}

#[test]
fn a_user_is_not_the_group_of_the_same_name() {
    let rbac = Cluster::default()
        .role("", "r", json!([rule(&[""], &["pods"], &["get"])]))
        .bind("", "b", "ClusterRole/r", &[group("ops")])
        .bind(
            "",
            "robot",
            "ClusterRole/r",
            &[json!({"kind": "Robot", "name": "ops"})],
        )
        .read();
    assert!(rights(&rbac, &Account::user("ops")).1.is_empty());
    assert_eq!(rights(&rbac, &Account::group("ops")).1.len(), 1);
    // Names are compared as they are written.
    assert!(rights(&rbac, &Account::group("Ops")).1.is_empty());
}

#[test]
fn the_groups_of_an_account_give_it_their_rights() {
    let rbac = Cluster::default()
        .role("", "read", json!([rule(&[""], &["pods"], &["get"])]))
        .role("", "delete", json!([rule(&[""], &["pods"], &["delete"])]))
        .role("", "secrets", json!([rule(&[""], &["secrets"], &["get"])]))
        .bind(
            "",
            "all",
            "ClusterRole/read",
            &[group("system:serviceaccounts")],
        )
        .bind(
            "",
            "payments",
            "ClusterRole/delete",
            &[group("system:serviceaccounts:payments")],
        )
        .bind("", "dev", "ClusterRole/secrets", &[group("dev")])
        .read();
    let (answer, rows) = rights(&rbac, &Account::service_account("payments", "api"));
    assert_eq!(
        rows,
        [
            "Delete | pods: delete | everywhere |  | delete",
            "Read | pods: get | everywhere |  | read",
        ],
    );
    assert_eq!(
        answer.rows[0].sources[0].group.as_deref(),
        Some("system:serviceaccounts:payments"),
    );
    assert_eq!(
        rights(&rbac, &Account::service_account("billing", "api")).1,
        ["Read | pods: get | everywhere |  | read"],
    );

    // The groups of a person are the ones the user gives.
    let alice = Account::user("alice");
    assert!(rights(&rbac, &alice).1.is_empty());
    let answer = super::account(&rbac, &Served::of(&[]), &alice, &["dev".to_string()]);
    assert_eq!(answer.groups, ["dev", "system:authenticated"]);
    assert_eq!(
        rows_of(&answer),
        ["ReadSecrets | secrets: get | everywhere |  | secrets"],
    );
}

fn rows_of(answer: &AccountAnswer) -> Vec<String> {
    rows(&answer.rows)
}

#[test]
fn what_every_signed_in_account_has_is_put_aside_unless_it_is_sensitive() {
    let rbac = Cluster::default()
        .role("", "basic", json!([rule(&[""], &["pods"], &["get"])]))
        .role(
            "",
            "bad",
            json!([rule(&[""], &["secrets", "pods"], &["get"])]),
        )
        .bind(
            "",
            "basic",
            "ClusterRole/basic",
            &[group("system:authenticated")],
        )
        .bind(
            "",
            "bad",
            "ClusterRole/bad",
            &[group("system:authenticated")],
        )
        .read();
    let (answer, own) = rights(&rbac, &Account::user("alice"));
    assert_eq!(own, ["ReadSecrets | secrets: get | everywhere |  | bad"]);
    assert_eq!(
        rows(&answer.as_everybody),
        [
            "Read | pods: get | everywhere |  | bad",
            "Read | pods: get | everywhere |  | basic",
        ],
    );
    // It is the right of the group itself, and not one of a request without an account.
    let (answer, own) = rights(&rbac, &Account::group("system:authenticated"));
    assert_eq!(own.len(), 3);
    assert!(answer.as_everybody.is_empty());
    let (answer, own) = rights(&rbac, &Account::user("system:anonymous"));
    assert!(own.is_empty() && answer.as_everybody.is_empty());
}

#[test]
fn the_members_of_system_masters_are_not_limited() {
    let rbac = Cluster::default().read();
    assert!(rights(&rbac, &Account::group("system:masters")).0.unlimited);
    assert!(!rights(&rbac, &Account::user("system:masters")).0.unlimited);
    assert!(!rights(&rbac, &Account::user("alice")).0.unlimited);
    let groups = ["system:masters".to_string()];
    let alice = Account::user("alice");
    assert!(super::account(&rbac, &Served::of(&[]), &alice, &groups).unlimited);
    // Nobody is given a group by hand to a ServiceAccount.
    let robot = Account::service_account("payments", "api");
    assert!(!super::account(&rbac, &Served::of(&[]), &robot, &groups).unlimited);
}

// ------------------------------------------------------------------ the answer to "who"

#[test]
fn an_account_is_one_row_for_the_widest_of_its_rights() {
    let secrets = |verbs: &[&str]| json!([rule(&[""], &["secrets"], verbs)]);
    let rbac = Cluster::default()
        .role("", "get", secrets(&["get"]))
        .role("", "list", secrets(&["list"]))
        .role("", "all", secrets(&["*"]))
        .bind("a", "get", "ClusterRole/get", &[group("dev")])
        .bind("a", "list", "ClusterRole/list", &[group("dev")])
        .bind("b", "both", "ClusterRole/get", &[group("dev")])
        .bind("b", "both-list", "ClusterRole/list", &[group("dev")])
        .bind("c", "get", "ClusterRole/get", &[group("dev"), group("ops")])
        .bind("", "all", "ClusterRole/all", &[group("ops")])
        .read();
    let answer = ask(&rbac, AccessQuestion::ReadSecrets, &[]);
    assert_eq!(
        lines(&answer.people),
        [
            "ops | secrets: get list watch | everywhere | ",
            // What it has in `c` is less than that: the sentence does not say it.
            "dev | secrets: get list | a b | ",
        ],
    );
    let sources: Vec<_> = answer.people.rows[1]
        .grants
        .iter()
        .map(|grant| (place(&grant.place), grant.source.binding.name.clone()))
        .collect();
    assert_eq!(sources.len(), 5);
    assert_eq!(sources[4], ("c".to_string(), "get".to_string()));
    assert_eq!(answer.people.rows[0].grants[0].source.binding.name, "all");
    assert_eq!(
        lines(&ask(&rbac, AccessQuestion::ReadSecrets, &["c"]).people),
        [
            "ops | secrets: get list watch | everywhere | ",
            "dev | secrets: get | c | ",
        ],
    );
}

#[test]
fn everybody_comes_first_and_the_accounts_of_kubernetes_are_apart() {
    let rbac = Cluster::default()
        .role("", "all", everything())
        .role("", "secrets", json!([rule(&[""], &["secrets"], &["get"])]))
        .role("", "system:x", json!([rule(&[""], &["secrets"], &["get"])]))
        .bind(
            "",
            "admins",
            "ClusterRole/all",
            &[group("system:masters"), group("sre")],
        )
        .bind(
            "payments",
            "open",
            "ClusterRole/secrets",
            &[group("system:authenticated"), user("eks:addon-manager")],
        )
        .bind(
            "",
            "system",
            "ClusterRole/system:x",
            &[
                sa("kube-system", "controller"),
                sa("kube-system", "addon"),
                sa("tools", "copy"),
            ],
        )
        .bind(
            "",
            "addon",
            "ClusterRole/secrets",
            &[sa("kube-system", "addon")],
        )
        .read();
    let answer = ask(&rbac, AccessQuestion::ReadSecrets, &[]);
    let names = |list: &HolderList| -> Vec<String> {
        list.rows
            .iter()
            .map(|holder| label(&holder.account))
            .collect()
    };
    assert_eq!(names(&answer.people), ["system:authenticated", "sre"]);
    assert_eq!(
        names(&answer.service_accounts),
        ["kube-system/addon", "tools/copy"],
    );
    assert_eq!(
        names(&answer.kubernetes),
        [
            "system:masters",
            "kube-system/controller",
            "eks:addon-manager",
        ],
    );
}

#[test]
fn a_way_to_the_secrets_by_a_pod_is_told_apart() {
    let rbac = Cluster::default()
        .role("", "all", everything())
        .role("", "secrets", json!([rule(&[""], &["secrets"], &["get"])]))
        .role(
            "",
            "one",
            json!([named(&[""], &["secrets"], &["get"], &["db"])]),
        )
        .role(
            "",
            "jobs",
            json!([rule(&["batch"], &["jobs"], &["create"])]),
        )
        .role("", "exec", json!([rule(&[""], &["pods/exec"], &["get"])]))
        .role(
            "",
            "kubelet",
            json!([rule(&[""], &["nodes/proxy"], &["get"])]),
        )
        .role(
            "",
            "none",
            json!([rule(&["batch"], &["jobs"], &["patch", "delete"])]),
        )
        .bind("", "admin", "ClusterRole/all", &[user("admin")])
        .bind("payments", "ci", "ClusterRole/jobs", &[sa("ci", "runner")])
        .bind("payments", "dev", "ClusterRole/exec", &[group("dev")])
        .bind(
            "payments",
            "dev-secrets",
            "ClusterRole/secrets",
            &[group("dev")],
        )
        .bind("payments", "ops", "ClusterRole/exec", &[group("ops")])
        .bind(
            "payments",
            "ops-secrets",
            "ClusterRole/one",
            &[group("ops")],
        )
        .bind("", "far", "ClusterRole/exec", &[group("far")])
        .bind("payments", "far", "ClusterRole/secrets", &[group("far")])
        .bind("", "kubelet", "ClusterRole/kubelet", &[user("agent")])
        .bind("payments", "none", "ClusterRole/none", &[user("none")])
        .bind(
            "",
            "controller",
            "ClusterRole/jobs",
            &[user("system:controller")],
        )
        .read();
    let answer = ask(&rbac, AccessQuestion::ReadSecrets, &["payments"]);
    assert_eq!(answer.people.total, 4);
    assert_eq!(
        lines(&answer.by_pod),
        [
            "agent | nodes/proxy: get | everywhere | ",
            // `ops` reads one Secret by itself, and all of them by a Pod.
            "ops | pods/exec: get | payments | ",
            "ci/runner | jobs: create | payments | ",
        ],
    );
    assert_eq!(
        lines(&answer.kubernetes),
        ["system:controller | jobs: create | everywhere | "],
    );
    // `far` reads the Secrets of `payments` only: elsewhere it needs a Pod.
    let anywhere = ask(&rbac, AccessQuestion::ReadSecrets, &[]);
    assert!(lines(&anywhere.by_pod).contains(&"far | pods/exec: get | everywhere | ".to_string()));
    // The other questions have no such way.
    let shell = ask(&rbac, AccessQuestion::OpenShell, &["payments"]);
    assert_eq!(shell.by_pod.total, 0);
}

#[test]
fn the_ready_questions() {
    let names = |rules: Value, question: AccessQuestion| -> Vec<String> {
        lines(&ask(&with_rules(rules), question, &[]).people)
    };
    assert_eq!(
        names(
            json!([rule(
                &[""],
                &["pods/exec", "nodes/proxy", "pods/attach"],
                &["create"]
            )]),
            AccessQuestion::OpenShell,
        ),
        ["u | pods/exec: create, nodes/proxy: create | everywhere | "],
    );
    assert_eq!(
        names(
            json!([rule(&[""], &["pods/ephemeralcontainers"], &["patch"])]),
            AccessQuestion::OpenShell,
        ),
        ["u | pods/ephemeralcontainers: patch | everywhere | "],
    );
    assert_eq!(
        names(
            json!([
                rule(
                    &["", "apps"],
                    &["pods", "deployments"],
                    &["delete", "deletecollection"]
                ),
                rule(&["coordination.k8s.io"], &["leases"], &["delete"]),
            ]),
            AccessQuestion::Delete,
        ),
        ["u | pods: delete deletecollection, deployments: delete deletecollection | everywhere | "],
    );
    assert!(
        names(
            json!([rule(&["coordination.k8s.io"], &["leases"], &["delete"])]),
            AccessQuestion::Delete,
        )
        .is_empty()
    );
    let rbac_group = "rbac.authorization.k8s.io";
    assert_eq!(
        names(
            json!([
                rule(&[rbac_group], &["rolebindings"], &["create", "get"]),
                rule(&[rbac_group], &["clusterroles"], &["bind", "update"]),
                rule(&[""], &["groups"], &["impersonate"]),
            ]),
            AccessQuestion::ChangeRights,
        ),
        [
            "u | rolebindings: create, clusterroles: update bind, groups: impersonate | everywhere | "
        ],
    );
    // Everything is one rule, not many that come near.
    assert_eq!(
        names(everything(), AccessQuestion::Everything),
        ["u | *: * | everywhere | "],
    );
    for rules in [
        json!([rule(&["*"], &["*"], &["get", "list", "watch", "delete"])]),
        json!([rule(&["", "apps"], &["*"], &["*"])]),
        json!([rule(&["*"], &["pods"], &["*"])]),
    ] {
        assert!(names(rules, AccessQuestion::Everything).is_empty());
    }
}

// ------------------------------------------------------------------ the rights of an account

#[test]
fn the_rights_of_an_account_in_sections() {
    let rbac = Cluster::default()
        .role(
            "payments",
            "api",
            json!([
                named(&[""], &["secrets"], &["get"], &["stripe-keys", "db"]),
                rule(&["batch"], &["jobs"], &["create", "patch", "delete", "get"]),
                rule(&[""], &["pods/exec", "pods/portforward"], &["create"]),
                rule(&[""], &["pods/eviction"], &["create"]),
                rule(
                    &["", "apps"],
                    &["services", "pods", "deployments"],
                    &["watch", "list", "get"]
                ),
                rule(&["policy"], &["podsecuritypolicies"], &["use"]),
            ]),
        )
        .bind("payments", "api", "Role/api", &[sa("payments", "api")])
        .read();
    let (answer, rows) = rights(&rbac, &Account::service_account("payments", "api"));
    assert_eq!(
        rows,
        [
            "ReadSecrets | secrets: get | payments | db stripe-keys | api",
            "OpenShell | pods/exec: create | payments |  | api",
            "CreatePods | jobs: create | payments |  | api",
            "Delete | jobs: delete | payments |  | api",
            "Delete | pods/eviction: create | payments |  | api",
            "Change | jobs: create patch | payments |  | api",
            "Read | pods: get list watch, deployments: get list watch, services: get list watch \
             | payments |  | api",
            "Read | jobs: get | payments |  | api",
            "Other | pods/portforward: create | payments |  | api",
            "Other | podsecuritypolicies: use | payments |  | api",
        ],
    );
    // A pair of a group and a resource that does not exist is not said.
    let read = &answer.rows[6].held;
    assert_eq!(read[0].groups, [""]);
    assert_eq!(read[1].groups, ["apps"]);
}

#[test]
fn a_role_that_gives_everything_is_one_row() {
    let rbac = Cluster::default()
        .role("", "cluster-admin", everything())
        .bind("", "sre", "ClusterRole/cluster-admin", &[group("sre")])
        .bind(
            "payments",
            "sre",
            "ClusterRole/cluster-admin",
            &[group("sre")],
        )
        .read();
    let (_, rows) = rights(&rbac, &Account::group("sre"));
    assert_eq!(
        rows,
        [
            "Everything | *: * | everywhere |  | cluster-admin",
            "Everything | *: * | payments |  | cluster-admin",
        ],
    );
}

#[test]
fn a_wildcard_has_the_sensitive_rights_and_its_verbs() {
    let rbac = with_rules(json!([
        rule(&["*"], &["*"], &["get", "list", "watch"]),
        rule(&["apps"], &["deployments"], &["get", "patch"]),
        named(&[""], &["configmaps"], &["get", "update"], &["app"]),
    ]));
    let (_, rows) = rights(&rbac, &Account::user("u"));
    assert_eq!(
        rows,
        [
            "ReadSecrets | secrets: get list watch | everywhere |  | r",
            // `get` is enough to run a command.
            "OpenShell | pods/exec: get | everywhere |  | r",
            "CreatePods | deployments: patch | everywhere |  | r",
            "NodeProxy | nodes/proxy: get | everywhere |  | r",
            "Change | deployments: patch | everywhere |  | r",
            "Change | configmaps: update | everywhere | app | r",
            "Read | *: get list watch | everywhere |  | r",
        ],
    );
    // Every verb, in the words of the sections.
    let rbac = with_rules(json!([rule(&["apps"], &["deployments"], &["*"])]));
    assert_eq!(
        rights(&rbac, &Account::user("u")).1,
        [
            "CreatePods | deployments: create update patch | everywhere |  | r",
            "Delete | deployments: delete deletecollection | everywhere |  | r",
            "Change | deployments: create update patch | everywhere |  | r",
            "Read | deployments: get list watch | everywhere |  | r",
        ],
    );
}

#[test]
fn every_sensitive_right_has_its_row() {
    let one = |group: &str, resource: &str, verb: &str| -> Vec<SensitiveRight> {
        let rbac = with_rules(json!([rule(&[group], &[resource], &[verb])]));
        let (answer, _) = rights(&rbac, &Account::user("u"));
        answer
            .rows
            .iter()
            .filter_map(|row| match row.group {
                RightGroup::Sensitive(right) => Some(right),
                _ => None,
            })
            .collect()
    };
    let rbac_group = "rbac.authorization.k8s.io";
    let admission = "admissionregistration.k8s.io";
    let certificates = "certificates.k8s.io";
    for (group, resource, verb, right) in [
        ("*", "*", "*", SensitiveRight::Everything),
        ("", "secrets", "watch", SensitiveRight::ReadSecrets),
        ("", "pods/exec", "get", SensitiveRight::OpenShell),
        ("", "pods", "create", SensitiveRight::CreatePods),
        ("batch", "cronjobs", "patch", SensitiveRight::CreatePods),
        (rbac_group, "roles", "update", SensitiveRight::ChangeRights),
        (
            rbac_group,
            "clusterrolebindings",
            "create",
            SensitiveRight::ChangeRights,
        ),
        (
            rbac_group,
            "clusterroles",
            "escalate",
            SensitiveRight::PassLimits,
        ),
        (rbac_group, "roles", "bind", SensitiveRight::PassLimits),
        ("", "users", "impersonate", SensitiveRight::Impersonate),
        (
            "",
            "serviceaccounts/token",
            "create",
            SensitiveRight::CreateTokens,
        ),
        ("", "nodes/proxy", "create", SensitiveRight::NodeProxy),
        (
            certificates,
            "certificatesigningrequests/approval",
            "update",
            SensitiveRight::ApproveCertificates,
        ),
        (
            admission,
            "mutatingwebhookconfigurations",
            "patch",
            SensitiveRight::AdmissionWebhooks,
        ),
        (
            "",
            "persistentvolumes",
            "create",
            SensitiveRight::CreateVolumes,
        ),
        ("", "namespaces", "patch", SensitiveRight::ChangeNamespaces),
    ] {
        assert_eq!(one(group, resource, verb), [right], "{verb} {resource}");
    }
    for (group, resource, verb) in [
        ("", "secrets", "create"),
        ("", "pods", "get"),
        ("", "pods/log", "get"),
        ("batch", "jobs", "patch"),
        (rbac_group, "roles", "get"),
        ("", "nodes", "get"),
        ("", "serviceaccounts", "create"),
        ("", "persistentvolumeclaims", "create"),
    ] {
        assert!(one(group, resource, verb).is_empty(), "{verb} {resource}");
    }
}

#[test]
fn a_binding_can_be_given_by_a_role_binding() {
    // The example of the documentation: `role-grantor` in one namespace.
    let rbac = Cluster::default()
        .role(
            "",
            "role-grantor",
            json!([
                rule(
                    &["rbac.authorization.k8s.io"],
                    &["rolebindings"],
                    &["create"]
                ),
                named(
                    &["rbac.authorization.k8s.io"],
                    &["clusterroles"],
                    &["bind"],
                    &["admin", "edit", "view"],
                ),
            ]),
        )
        .bind("payments", "b", "ClusterRole/role-grantor", &[user("u")])
        .read();
    assert_eq!(
        rights(&rbac, &Account::user("u")).1,
        [
            "ChangeRights | rolebindings: create | payments |  | role-grantor",
            "PassLimits | clusterroles: bind | payments | admin edit view | role-grantor",
        ],
    );
}

#[test]
fn one_role_in_several_namespaces_is_one_row() {
    let mut cluster =
        Cluster::default().role("", "view", json!([rule(&[""], &["pods"], &["get"])]));
    for namespace in ["c", "a", "b"] {
        cluster = cluster.bind(namespace, "view", "ClusterRole/view", &[group("dev")]);
    }
    let (answer, rows) = rights(&cluster.read(), &Account::group("dev"));
    assert_eq!(rows, ["Read | pods: get | a b c |  | view"]);
    assert_eq!(answer.rows[0].sources.len(), 3);
}

#[test]
fn urls_and_reviews_are_the_other_rights() {
    let rbac = Cluster::default()
        .role(
            "",
            "r",
            json!([
                {"nonResourceURLs": ["/metrics", "*"], "verbs": ["get"]},
                rule(&["authorization.k8s.io"], &["subjectaccessreviews"], &["create"]),
            ]),
        )
        .bind("", "b", "ClusterRole/r", &[user("u")])
        .bind("payments", "b", "ClusterRole/r", &[user("v")])
        .read();
    assert_eq!(
        rights(&rbac, &Account::user("u")).1,
        [
            "Other | /*: get, /metrics: get | everywhere |  | r",
            "Other | subjectaccessreviews: create | everywhere |  | r",
        ],
    );
    assert!(rights(&rbac, &Account::user("v")).1.is_empty());
}

// ------------------------------------------------------------------ the lists

#[test]
fn the_lists_as_the_server_writes_them() {
    let mut rbac = Rbac::default();
    let page = rbac
        .add(
            RbacList::ClusterRoles,
            br#"{"kind":"ClusterRoleList","metadata":{"continue":"abc","remainingItemCount":3},
                "items":[
                  {"metadata":{"name":"empty","managedFields":[{"manager":"x"}]},"rules":null},
                  {"metadata":{"name":"aggregated"},
                   "aggregationRule":{"clusterRoleSelectors":[{"matchLabels":{"a":"b"}}]},
                   "rules":[{"apiGroups":[""],"resources":["secrets"],"verbs":["get"]}]}]}"#,
        )
        .expect("a page");
    assert_eq!(page.objects, 2);
    assert_eq!(page.next.as_deref(), Some("abc"));
    let page = rbac
        .add(
            RbacList::ClusterRoleBindings,
            br#"{"metadata":{"continue":""},"items":[
                {"metadata":{"name":"none"},"roleRef":{"kind":"ClusterRole","name":"aggregated"},
                 "subjects":null},
                {"metadata":{"name":"one"},"roleRef":{"kind":"ClusterRole","name":"aggregated"},
                 "subjects":[{"kind":"User","name":"al\u202eice"}]}]}"#,
        )
        .expect("a page");
    assert_eq!(page.next, None);
    // An aggregated ClusterRole has its rules in it.
    assert_eq!(
        lines(&ask(&rbac, AccessQuestion::ReadSecrets, &[]).people),
        ["alice | secrets: get | everywhere | "],
    );
    assert_eq!(rbac.accounts(), [Account::user("alice")]);
    // What is not a list is not an empty one.
    for body in [
        &b"<html>"[..],
        b"{}",
        br#"{"kind":"Status","status":"Failure"}"#,
    ] {
        assert!(rbac.add(RbacList::Roles, body).is_err());
    }
    assert_eq!(
        rbac.add(RbacList::Roles, br#"{"items":null}"#)
            .expect("an empty list")
            .objects,
        0,
    );
}

#[test]
fn a_large_cluster_answers_at_once() {
    const NAMESPACES: usize = 1_000;
    let resources: Vec<String> = (0..60).map(|index| format!("things{index}")).collect();
    let resources: Vec<&str> = resources.iter().map(String::as_str).collect();
    let mut cluster = Cluster::default().role(
        "",
        "edit",
        json!([
            rule(
                &["", "apps", "example.io"],
                &resources,
                &["get", "list", "watch", "create"]
            ),
            rule(
                &[""],
                &["secrets", "pods", "pods/exec"],
                &["get", "list", "create"]
            ),
        ]),
    );
    for index in 0..NAMESPACES {
        let namespace = format!("team-{index}");
        let bot = sa(&namespace, "bot");
        cluster = cluster
            .role(
                &namespace,
                "bot",
                json!([rule(&[""], &["secrets"], &["get"])]),
            )
            .bind(&namespace, "bot", "Role/bot", std::slice::from_ref(&bot))
            .bind(&namespace, "edit", "ClusterRole/edit", &[group("dev"), bot]);
    }
    let rbac = cluster.read();
    let served = Served::of(&[]);
    let start = std::time::Instant::now();
    let answer = ask(&rbac, AccessQuestion::ReadSecrets, &[]);
    let dev = super::account(&rbac, &served, &Account::group("dev"), &[]);
    let took = start.elapsed();

    assert_eq!(answer.people.rows[0].grants.len(), NAMESPACES);
    assert_eq!(answer.service_accounts.total, NAMESPACES);
    assert_eq!(answer.service_accounts.rows.len(), 500);
    assert!(dev.rows.iter().all(|row| row.sources.len() == NAMESPACES));
    // A page that waits for this would feel stuck; a debug build on a busy machine is far
    // below it.
    assert!(took < std::time::Duration::from_secs(5), "{took:?}");
}
