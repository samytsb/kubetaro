//! What a rule covers, and what a role gives of what is asked.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use kd_api::access::{AccessQuestion, AccessRight, AccessTarget, Held, SensitiveRight};
use kd_api::resources::ResourceKind;

use super::model::{Role, Rule};

pub(super) const ALL: &str = "*";
const RBAC_GROUP: &str = "rbac.authorization.k8s.io";
const DELETE_COLLECTION: &str = "deletecollection";

/// The verbs in the order they are shown.
const VERBS: [&str; 8] = [
    "get",
    "list",
    "watch",
    "create",
    "update",
    "patch",
    "delete",
    DELETE_COLLECTION,
];
pub(super) const READ: &[&str] = &["get", "list", "watch"];
pub(super) const CHANGE: &[&str] = &["create", "update", "patch"];
pub(super) const DELETE: &[&str] = &["delete", DELETE_COLLECTION];
const WRITE: &[&str] = &["create", "update", "patch", "delete", DELETE_COLLECTION];

/// The verbs of a request on one namespace: a RoleBinding in it gives them.
const ON_ITS_NAMESPACE: &[&str] = &["get", "update", "patch", "delete"];

/// Where a verb comes in a list of verbs.
pub(super) fn verb_rank(verb: &str) -> usize {
    match verb {
        ALL => 0,
        verb => VERBS
            .iter()
            .position(|known| *known == verb)
            .map_or(VERBS.len() + 1, |rank| rank + 1),
    }
}

/// Sorts `verbs` as they are shown, each once.
pub(super) fn sort_verbs(verbs: &mut Vec<String>) {
    verbs.sort_by(|a, b| verb_rank(a).cmp(&verb_rank(b)).then_with(|| a.cmp(b)));
    verbs.dedup();
}

impl Rule {
    /// Whether it gives `verb`.
    pub fn gives(&self, verb: &str) -> bool {
        self.verbs.iter().any(|own| own == ALL || own == verb)
    }

    /// Whether it is about `resource` (with its subresource) of `group`.
    pub fn covers(&self, group: &str, resource: &str) -> bool {
        let of_group = self.groups.iter().any(|own| own == ALL || own == group);
        of_group
            && self.resources.iter().any(|own| {
                own == ALL
                    || own == resource
                    || own.strip_prefix("*/").is_some_and(|subresource| {
                        resource
                            .split_once('/')
                            .is_some_and(|(_, asked)| asked == subresource)
                    })
            })
    }

    /// Whether it is about `url`.
    pub fn covers_url(&self, url: &str) -> bool {
        self.urls.iter().any(|own| {
            own == url
                || own
                    .strip_suffix(ALL)
                    .is_some_and(|start| url.starts_with(start))
        })
    }

    /// Whether it gives every verb on every object of the cluster.
    pub(super) fn is_everything(&self) -> bool {
        self.gives(ALL) && self.covers(ALL, ALL) && self.names.is_empty()
    }

    /// Its `resourceNames`, sorted.
    pub(super) fn sorted_names(&self) -> Vec<String> {
        let mut names = self.names.clone();
        names.sort();
        names.dedup();
        names
    }
}

/// The resources the cluster serves, and whether their objects are in a namespace: a
/// RoleBinding gives nothing on the others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    /// Whether it is in a namespace, by plural then by group.
    known: HashMap<String, BTreeMap<String, bool>>,
}

/// The ones without a namespace that no discovery of the app lists: they have no list of
/// their own.
const NOT_LISTED: &[(&str, &str)] = &[
    ("", "componentstatuses"),
    ("", "users"),
    ("", "groups"),
    ("authentication.k8s.io", "uids"),
    ("authentication.k8s.io", "userextras"),
    ("authentication.k8s.io", "tokenreviews"),
    ("authentication.k8s.io", "selfsubjectreviews"),
    ("authorization.k8s.io", "subjectaccessreviews"),
    ("authorization.k8s.io", "selfsubjectaccessreviews"),
    ("authorization.k8s.io", "selfsubjectrulesreviews"),
    ("certificates.k8s.io", "signers"),
];

impl Served {
    /// Those of `kinds`, what the discovery found, and those every cluster has.
    pub fn of(kinds: &[ResourceKind]) -> Served {
        let mut known: HashMap<String, BTreeMap<String, bool>> = HashMap::new();
        for kind in crate::kinds::builtin_kinds().iter().chain(kinds) {
            known
                .entry(kind.plural.clone())
                .or_default()
                .insert(kind.group.clone(), kind.namespaced);
        }
        for (group, plural) in NOT_LISTED {
            known
                .entry((*plural).to_string())
                .or_default()
                .insert((*group).to_string(), false);
        }
        Served { known }
    }

    /// Whether `resource` (its subresource left aside) of `group` has no namespace. One the
    /// cluster does not serve is taken as if it had one.
    pub fn is_cluster_scoped(&self, group: &str, resource: &str) -> bool {
        let Some(groups) = self.known.get(plural(resource)) else {
            return false;
        };
        if group == ALL {
            return groups.values().all(|namespaced| !namespaced);
        }
        groups.get(group) == Some(&false)
    }

    /// Whether a rule that names `resource` and `group` among `groups` means another of
    /// them: every group of a rule goes with every resource of it, and only some of these
    /// pairs exist.
    pub(super) fn is_of_another(&self, group: &str, resource: &str, groups: &[String]) -> bool {
        let Some(known) = self.known.get(plural(resource)) else {
            return false;
        };
        group != ALL
            && !known.contains_key(group)
            && groups
                .iter()
                .any(|other| other == ALL || known.contains_key(other))
    }
}

/// `resource` without its subresource.
fn plural(resource: &str) -> &str {
    resource
        .split_once('/')
        .map_or(resource, |(plural, _)| plural)
}

/// Whether this is the namespace itself.
pub(super) fn is_namespace(group: &str, resource: &str) -> bool {
    (group.is_empty() || group == ALL)
        && (resource == "namespaces" || resource.starts_with("namespaces/"))
}

/// Something asked: any of the verbs, on one thing.
#[derive(Debug, Clone)]
pub(super) struct Wanted {
    verbs: Vec<Cow<'static, str>>,
    on: On,
}

#[derive(Debug, Clone)]
enum On {
    Resource {
        group: Cow<'static, str>,
        resource: Cow<'static, str>,
        namespaced: bool,
    },
    Url(String),
}

fn wanted(verbs: &[&'static str], group: &'static str, resource: &'static str) -> Wanted {
    Wanted {
        verbs: verbs.iter().map(|verb| Cow::Borrowed(*verb)).collect(),
        on: On::Resource {
            group: Cow::Borrowed(group),
            resource: Cow::Borrowed(resource),
            namespaced: true,
        },
    }
}

/// The same on something without a namespace.
fn wanted_cluster(verbs: &[&'static str], group: &'static str, resource: &'static str) -> Wanted {
    let mut wanted = wanted(verbs, group, resource);
    if let On::Resource { namespaced, .. } = &mut wanted.on {
        *namespaced = false;
    }
    wanted
}

/// What a question asks.
pub(super) fn of_question(question: &AccessQuestion) -> Vec<Wanted> {
    match question {
        AccessQuestion::ReadSecrets => of_sensitive(SensitiveRight::ReadSecrets),
        AccessQuestion::OpenShell => {
            let mut all = of_sensitive(SensitiveRight::OpenShell);
            all.push(wanted_cluster(&["get", "create"], "", "nodes/proxy"));
            all
        }
        AccessQuestion::Delete => vec![
            wanted(DELETE, "", "pods"),
            wanted(DELETE, "apps", "deployments"),
            wanted(DELETE, "apps", "statefulsets"),
            wanted(DELETE, "apps", "daemonsets"),
            wanted(DELETE, "apps", "replicasets"),
            wanted(DELETE, "batch", "jobs"),
            wanted(DELETE, "batch", "cronjobs"),
            wanted(DELETE, "", "persistentvolumeclaims"),
            wanted_cluster(DELETE, "", "namespaces"),
        ],
        AccessQuestion::ChangeRights => [
            SensitiveRight::ChangeRights,
            SensitiveRight::PassLimits,
            SensitiveRight::Impersonate,
        ]
        .into_iter()
        .flat_map(of_sensitive)
        .collect(),
        AccessQuestion::Everything => of_sensitive(SensitiveRight::Everything),
        AccessQuestion::Other(AccessRight { verb, on }) => vec![Wanted {
            verbs: vec![Cow::Owned(verb.clone())],
            on: match on {
                AccessTarget::Resource {
                    group,
                    resource,
                    namespaced,
                } => On::Resource {
                    group: Cow::Owned(group.clone()),
                    resource: Cow::Owned(resource.clone()),
                    namespaced: *namespaced,
                },
                AccessTarget::Url(url) => On::Url(url.clone()),
            },
        }],
    }
}

/// The two ways to a Secret that go by a Pod.
pub(super) fn by_pod() -> Vec<Wanted> {
    let mut all = of_sensitive(SensitiveRight::CreatePods);
    all.extend(of_question(&AccessQuestion::OpenShell));
    all
}

/// What a sensitive right is made of.
pub(super) fn of_sensitive(right: SensitiveRight) -> Vec<Wanted> {
    match right {
        SensitiveRight::Everything => vec![wanted(&[ALL], ALL, ALL)],
        SensitiveRight::ReadSecrets => vec![wanted(READ, "", "secrets")],
        SensitiveRight::OpenShell => vec![
            wanted(&["get", "create"], "", "pods/exec"),
            wanted(&["update", "patch"], "", "pods/ephemeralcontainers"),
        ],
        SensitiveRight::CreatePods => vec![
            wanted(&["create"], "", "pods"),
            wanted(CHANGE, "apps", "deployments"),
            wanted(CHANGE, "apps", "statefulsets"),
            wanted(CHANGE, "apps", "daemonsets"),
            wanted(CHANGE, "apps", "replicasets"),
            // The template of a Job does not change once it is there.
            wanted(&["create"], "batch", "jobs"),
            wanted(CHANGE, "batch", "cronjobs"),
            wanted(CHANGE, "", "replicationcontrollers"),
        ],
        SensitiveRight::ChangeRights => vec![
            wanted(WRITE, RBAC_GROUP, "roles"),
            wanted(WRITE, RBAC_GROUP, "rolebindings"),
            wanted_cluster(WRITE, RBAC_GROUP, "clusterroles"),
            wanted_cluster(WRITE, RBAC_GROUP, "clusterrolebindings"),
        ],
        // `bind` on a ClusterRole is looked for in the namespace of the RoleBinding too, so
        // a RoleBinding can give it.
        SensitiveRight::PassLimits => vec![
            wanted(&["escalate", "bind"], RBAC_GROUP, "roles"),
            wanted(&["bind"], RBAC_GROUP, "clusterroles"),
            wanted_cluster(&["escalate"], RBAC_GROUP, "clusterroles"),
        ],
        SensitiveRight::Impersonate => vec![
            wanted_cluster(&["impersonate"], "", "users"),
            wanted_cluster(&["impersonate"], "", "groups"),
            wanted(&["impersonate"], "", "serviceaccounts"),
        ],
        SensitiveRight::CreateTokens => vec![wanted(&["create"], "", "serviceaccounts/token")],
        SensitiveRight::NodeProxy => vec![wanted_cluster(
            &["get", "create", "update", "patch", "delete"],
            "",
            "nodes/proxy",
        )],
        SensitiveRight::ApproveCertificates => vec![wanted_cluster(
            &["update", "patch"],
            "certificates.k8s.io",
            "certificatesigningrequests/approval",
        )],
        SensitiveRight::AdmissionWebhooks => vec![
            wanted_cluster(
                WRITE,
                "admissionregistration.k8s.io",
                "mutatingwebhookconfigurations",
            ),
            wanted_cluster(
                WRITE,
                "admissionregistration.k8s.io",
                "validatingwebhookconfigurations",
            ),
        ],
        SensitiveRight::CreateVolumes => {
            vec![wanted_cluster(&["create"], "", "persistentvolumes")]
        }
        SensitiveRight::ChangeNamespaces => {
            vec![wanted_cluster(&["update", "patch"], "", "namespaces")]
        }
    }
}

impl Wanted {
    /// Whether `verb` on `resource` of `group`, as a rule writes them, is a part of it.
    pub(super) fn is(&self, group: &str, resource: &str, verb: &str) -> bool {
        match &self.on {
            On::Resource {
                group: own,
                resource: asked,
                ..
            } => {
                (group == ALL || own == group)
                    && asked == resource
                    && self.verbs.iter().any(|asked| asked == verb)
            }
            On::Url(_) => false,
        }
    }
}

/// Where the binding of a role is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Scope {
    /// A ClusterRoleBinding.
    Cluster,
    /// A RoleBinding.
    Namespace,
}

impl Scope {
    pub(super) fn of(namespace: Option<&str>) -> Scope {
        match namespace {
            None => Scope::Cluster,
            Some(_) => Scope::Namespace,
        }
    }
}

/// What a role gives on the same objects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Part {
    /// The only objects (empty: all of them).
    pub names: Vec<String>,
    /// The verbs.
    pub held: Vec<Held>,
}

/// What a role gives of what is asked, for one [`Scope`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Given {
    /// Wherever the binding holds.
    parts: Vec<Part>,
    /// On the namespaces themselves, by a RoleBinding: only when its own one is named.
    on_namespace: Vec<Part>,
}

/// The verbs of each thing asked (by its place in the question), by names.
type Found = BTreeMap<Vec<String>, BTreeMap<usize, Vec<String>>>;

impl Given {
    pub(super) fn of(role: &Role, asked: &[Wanted], scope: Scope) -> Given {
        let mut everywhere = Found::new();
        let mut on_namespace = Found::new();
        for rule in &role.rules {
            let mut names = None;
            for (place, wanted) in asked.iter().enumerate() {
                let (covered, on_its_namespace) = match &wanted.on {
                    On::Resource {
                        group,
                        resource,
                        namespaced,
                    } => {
                        let outside = scope == Scope::Namespace && !namespaced;
                        let own = outside && is_namespace(group, resource);
                        (rule.covers(group, resource) && (!outside || own), own)
                    }
                    On::Url(url) => (scope == Scope::Cluster && rule.covers_url(url), false),
                };
                if !covered {
                    continue;
                }
                let is_url = matches!(wanted.on, On::Url(_));
                let verbs = wanted.verbs.iter().filter(|verb| {
                    rule.gives(verb)
                        && (is_url || rule.names.is_empty() || **verb != DELETE_COLLECTION)
                        && (!on_its_namespace || ON_ITS_NAMESPACE.contains(&verb.as_ref()))
                });
                let verbs: Vec<String> = verbs.map(|verb| verb.to_string()).collect();
                if verbs.is_empty() {
                    continue;
                }
                let names = names.get_or_insert_with(|| rule.sorted_names());
                let found = if on_its_namespace {
                    &mut on_namespace
                } else {
                    &mut everywhere
                };
                found
                    .entry(if is_url { Vec::new() } else { names.clone() })
                    .or_default()
                    .entry(place)
                    .or_default()
                    .extend(verbs);
            }
        }
        Given {
            parts: parts(everywhere, asked),
            on_namespace: parts(on_namespace, asked),
        }
    }

    /// What it gives by a binding of `namespace` (`None`: a ClusterRoleBinding).
    pub(super) fn at(&self, namespace: Option<&str>) -> Vec<Part> {
        let mut parts = self.parts.clone();
        let Some(namespace) = namespace else {
            return parts;
        };
        for own in &self.on_namespace {
            if !own.names.is_empty() && !own.names.iter().any(|name| name == namespace) {
                continue;
            }
            match parts.iter_mut().find(|part| part.names.is_empty()) {
                Some(part) => own.held.iter().for_each(|held| add(&mut part.held, held)),
                None => parts.push(Part {
                    names: Vec::new(),
                    held: own.held.clone(),
                }),
            }
        }
        parts
    }
}

/// Adds `held` to `all`, in the line of the same resource when there is one.
pub(super) fn add(all: &mut Vec<Held>, held: &Held) {
    match all
        .iter_mut()
        .find(|own| own.resource == held.resource && own.groups == held.groups)
    {
        Some(own) => {
            own.verbs.extend(held.verbs.iter().cloned());
            sort_verbs(&mut own.verbs);
        }
        None => all.push(held.clone()),
    }
}

fn parts(mut found: Found, asked: &[Wanted]) -> Vec<Part> {
    // What holds on every object says nothing more on some of them.
    if let Some(all) = found.get(&Vec::new()).cloned() {
        for (names, by_place) in &mut found {
            if names.is_empty() {
                continue;
            }
            for (place, verbs) in by_place.iter_mut() {
                if let Some(held) = all.get(place) {
                    verbs.retain(|verb| !held.contains(verb));
                }
            }
        }
    }
    found
        .into_iter()
        .filter_map(|(names, by_place)| {
            let mut held = Vec::new();
            for (place, mut verbs) in by_place {
                if verbs.is_empty() {
                    continue;
                }
                sort_verbs(&mut verbs);
                let (resource, groups) = match &asked[place].on {
                    On::Resource {
                        group, resource, ..
                    } => (resource.to_string(), vec![group.to_string()]),
                    On::Url(url) => (url.clone(), Vec::new()),
                };
                add(
                    &mut held,
                    &Held {
                        resource,
                        groups,
                        verbs,
                    },
                );
            }
            (!held.is_empty()).then_some(Part { names, held })
        })
        .collect()
}
