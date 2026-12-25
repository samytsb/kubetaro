//! "What this account can do": the bindings that name it or one of its groups, and the
//! rules of their roles put in sections.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use kd_api::access::{
    ACCESS_MAX_ROWS, AccessPlace, AccessSource, Account, AccountAnswer, AccountKind,
    GROUP_AUTHENTICATED, GROUP_MASTERS, Held, RbacName, RightGroup, RightRow, SensitiveRight,
};

use super::model::{Binding, Found, Rbac, Role};
use super::rules::{
    ALL, CHANGE, DELETE, Given, Part, READ, Scope, Served, Wanted, is_namespace, of_sensitive,
    sort_verbs,
};
use super::who::{place, width};

/// Every sensitive right but the first, which is a rule of its own.
const SENSITIVE: [SensitiveRight; 12] = [
    SensitiveRight::ReadSecrets,
    SensitiveRight::OpenShell,
    SensitiveRight::CreatePods,
    SensitiveRight::ChangeRights,
    SensitiveRight::PassLimits,
    SensitiveRight::Impersonate,
    SensitiveRight::CreateTokens,
    SensitiveRight::NodeProxy,
    SensitiveRight::ApproveCertificates,
    SensitiveRight::AdmissionWebhooks,
    SensitiveRight::CreateVolumes,
    SensitiveRight::ChangeNamespaces,
];

/// The resources a person knows best, in the order they are named.
const KNOWN: &[&str] = &[
    ALL,
    "pods",
    "deployments",
    "statefulsets",
    "daemonsets",
    "jobs",
    "cronjobs",
    "services",
    "ingresses",
    "configmaps",
    "secrets",
    "persistentvolumeclaims",
    "nodes",
    "namespaces",
    "serviceaccounts",
    "pods/log",
    "events",
    "replicasets",
    "horizontalpodautoscalers",
    "networkpolicies",
    "persistentvolumes",
    "storageclasses",
];

/// The groups that answer questions about rights: a `create` in them changes nothing.
const REVIEWS: [&str; 2] = ["authentication.k8s.io", "authorization.k8s.io"];

/// The subresources that are a way through the API server, not an object.
const WAYS: [&str; 5] = ["proxy", "portforward", "attach", "exec", "binding"];

/// What `account` can do, by itself and by its groups: those it is in for sure and
/// `groups`, the ones the user gave.
pub fn account(
    rbac: &Rbac,
    served: &Served,
    account: &Account,
    groups: &[String],
) -> AccountAnswer {
    let groups = groups_of(account, groups);
    let mut answer = AccountAnswer {
        unlimited: account.name == GROUP_MASTERS && account.kind == AccountKind::Group
            || groups.iter().any(|group| group == GROUP_MASTERS),
        ..AccountAnswer::default()
    };
    let mut rights: HashMap<(&RbacName, Scope), Rights> = HashMap::new();
    let mut rows = Rows::default();
    for binding in rbac.bindings() {
        let Some(group) = has(binding, account, &groups) else {
            continue;
        };
        let source = AccessSource {
            binding: binding.at.clone(),
            role: binding.role.clone(),
            group,
        };
        let role = match rbac.role(&binding.role) {
            Found::Role(role) => role,
            Found::Missing => {
                answer.without_role.push(source);
                continue;
            }
            Found::Unread => {
                answer.unread.push(source);
                continue;
            }
        };
        let namespace = binding.at.namespace.as_deref();
        let scope = Scope::of(namespace);
        let rights = rights
            .entry((&binding.role, scope))
            .or_insert_with(|| Rights::of(role, served, scope));
        for (section, part) in rights.at(namespace) {
            rows.add(section, part, namespace, &source);
        }
    }
    let (rows, as_everybody) = rows.sorted();
    answer.total = rows.len();
    answer.rows = rows;
    answer.rows.truncate(ACCESS_MAX_ROWS);
    answer.as_everybody = as_everybody;
    answer.as_everybody.truncate(ACCESS_MAX_ROWS);
    answer.without_role.sort();
    answer.unread.sort();
    answer.groups = groups;
    answer
}

/// The groups `account` is looked for in, those the user gave first, each once.
fn groups_of(account: &Account, given: &[String]) -> Vec<String> {
    let own = account.own_groups();
    let mut groups: Vec<String> = Vec::new();
    // The groups of a ServiceAccount are known, and a group is in no other one.
    let given = match account.kind {
        AccountKind::User => given,
        AccountKind::Group | AccountKind::ServiceAccount => &[],
    };
    for group in given.iter().chain(&own) {
        if !groups.contains(group) {
            groups.push(group.clone());
        }
    }
    groups
}

/// Whether `binding` is for `account`: `Some(None)` by its name, else by that group. The
/// group of every signed-in account comes last: another one says more.
fn has(binding: &Binding, account: &Account, groups: &[String]) -> Option<Option<String>> {
    if binding.subjects.contains(account) {
        return Some(None);
    }
    groups
        .iter()
        .find(|group| {
            binding
                .subjects
                .iter()
                .any(|subject| subject.kind == AccountKind::Group && subject.name == group.as_str())
        })
        .map(|group| Some(group.clone()))
}

/// What a role gives, in sections, for one [`Scope`].
struct Rights {
    sensitive: Vec<(SensitiveRight, Given)>,
    parts: Vec<(RightGroup, Part)>,
    /// On the namespaces themselves, by a RoleBinding.
    on_namespace: Vec<(RightGroup, Part)>,
}

impl Rights {
    fn of(role: &Role, served: &Served, scope: Scope) -> Rights {
        if role.rules.iter().any(super::Rule::is_everything) {
            // Nothing more to say of this role.
            return Rights {
                sensitive: Vec::new(),
                parts: vec![(
                    RightGroup::Sensitive(SensitiveRight::Everything),
                    Part {
                        names: Vec::new(),
                        held: vec![Held {
                            resource: ALL.to_string(),
                            groups: vec![ALL.to_string()],
                            verbs: vec![ALL.to_string()],
                        }],
                    },
                )],
                on_namespace: Vec::new(),
            };
        }
        let sensitive: Vec<(SensitiveRight, Vec<Wanted>)> = SENSITIVE
            .into_iter()
            .map(|right| (right, of_sensitive(right)))
            .collect();
        // The workloads of "create Pods" are said again as what they are.
        let said: Vec<&Wanted> = sensitive
            .iter()
            .filter(|(right, _)| *right != SensitiveRight::CreatePods)
            .flat_map(|(_, wanted)| wanted)
            .collect();
        let (parts, on_namespace) = sections(role, served, scope, &said);
        Rights {
            sensitive: sensitive
                .iter()
                .map(|(right, wanted)| (*right, Given::of(role, wanted, scope)))
                .collect(),
            parts,
            on_namespace,
        }
    }

    fn at(&self, namespace: Option<&str>) -> Vec<(RightGroup, Part)> {
        let mut all: Vec<(RightGroup, Part)> = Vec::new();
        for (right, given) in &self.sensitive {
            all.extend(
                given
                    .at(namespace)
                    .into_iter()
                    .map(|part| (RightGroup::Sensitive(*right), part)),
            );
        }
        all.extend(self.parts.iter().cloned());
        if let Some(namespace) = namespace {
            all.extend(
                self.on_namespace
                    .iter()
                    .filter(|(_, part)| {
                        part.names.is_empty() || part.names.iter().any(|name| name == namespace)
                    })
                    .map(|(section, part)| {
                        let part = Part {
                            names: Vec::new(),
                            held: part.held.clone(),
                        };
                        (*section, part)
                    }),
            );
        }
        all
    }
}

/// Section and names, then resource and group, then the verbs.
type Atoms = BTreeMap<(RightGroup, Vec<String>), BTreeMap<(String, String), BTreeSet<String>>>;

/// The rules of `role` in sections, without what `said` says; then those on the namespaces
/// themselves.
fn sections(
    role: &Role,
    served: &Served,
    scope: Scope,
    said: &[&Wanted],
) -> (Vec<(RightGroup, Part)>, Vec<(RightGroup, Part)>) {
    let mut atoms = Atoms::new();
    let mut on_namespace = Atoms::new();
    for rule in &role.rules {
        let names = rule.sorted_names();
        if scope == Scope::Cluster {
            for url in &rule.urls {
                // "*" alone is a resource everywhere else.
                let url = if url == ALL { "/*" } else { url.as_str() };
                atoms
                    .entry((RightGroup::Other, Vec::new()))
                    .or_default()
                    .entry((url.to_string(), String::new()))
                    .or_default()
                    .extend(rule.verbs.iter().cloned());
            }
        }
        for group in &rule.groups {
            for resource in &rule.resources {
                let own = scope == Scope::Namespace && served.is_cluster_scoped(group, resource);
                let itself = own && is_namespace(group, resource);
                if (own && !itself) || served.is_of_another(group, resource, &rule.groups) {
                    continue;
                }
                for verb in verbs_of(&rule.verbs) {
                    let impossible = (!names.is_empty() && verb == "deletecollection")
                        || (itself && !["get", "update", "patch", "delete"].contains(&verb));
                    if impossible || said.iter().any(|wanted| wanted.is(group, resource, verb)) {
                        continue;
                    }
                    let atoms = if itself {
                        &mut on_namespace
                    } else {
                        &mut atoms
                    };
                    atoms
                        .entry((section(group, resource, verb), names.clone()))
                        .or_default()
                        .entry((resource.clone(), group.clone()))
                        .or_default()
                        .insert(verb.to_string());
                }
            }
        }
    }
    (by_verbs(atoms), by_verbs(on_namespace))
}

/// The verbs of a rule, `*` as the ones everybody knows.
fn verbs_of(verbs: &[String]) -> Vec<&str> {
    if verbs.iter().any(|verb| verb == ALL) {
        return [READ, CHANGE, DELETE].concat();
    }
    verbs.iter().map(String::as_str).collect()
}

/// The section of `verb` on `resource`.
fn section(group: &str, resource: &str, verb: &str) -> RightGroup {
    let subresource = resource.split_once('/').map(|(_, subresource)| subresource);
    if REVIEWS.contains(&group) || subresource.is_some_and(|name| WAYS.contains(&name)) {
        return RightGroup::Other;
    }
    match verb {
        // An eviction deletes the Pod.
        "create" if resource == "pods/eviction" => RightGroup::Delete,
        verb if READ.contains(&verb) => RightGroup::Read,
        verb if CHANGE.contains(&verb) => RightGroup::Change,
        verb if DELETE.contains(&verb) => RightGroup::Delete,
        _ => RightGroup::Other,
    }
}

/// One part for the resources that have the same verbs.
fn by_verbs(atoms: Atoms) -> Vec<(RightGroup, Part)> {
    // What holds on every resource, or on every object, says nothing more on some of them.
    let wide: Vec<(RightGroup, String, String, BTreeSet<String>)> = atoms
        .iter()
        .filter(|((_, names), _)| names.is_empty())
        .flat_map(|((section, _), by_resource)| {
            by_resource.iter().map(|((resource, group), verbs)| {
                (*section, resource.clone(), group.clone(), verbs.clone())
            })
        })
        .collect();
    let has_wildcard = wide
        .iter()
        .any(|(_, resource, group, _)| resource == ALL || group == ALL);
    let mut all = Vec::new();
    for ((section, names), by_resource) in atoms {
        let mut by_verbs: BTreeMap<Vec<String>, Vec<Held>> = BTreeMap::new();
        for ((resource, group), mut verbs) in by_resource {
            if has_wildcard || !names.is_empty() {
                for (_, wide_resource, wide_group, held) in wide.iter().filter(|wide| {
                    wide.0 == section
                        && (!names.is_empty() || (&wide.1, &wide.2) != (&resource, &group))
                }) {
                    let is_url = resource.starts_with('/');
                    if !is_url
                        && (wide_resource == ALL || *wide_resource == resource)
                        && (wide_group == ALL || *wide_group == group)
                    {
                        verbs.retain(|verb| !held.contains(verb));
                    }
                }
            }
            if verbs.is_empty() {
                continue;
            }
            let mut verbs: Vec<String> = verbs.into_iter().collect();
            sort_verbs(&mut verbs);
            let same = by_verbs.entry(verbs.clone()).or_default();
            let groups = (!resource.starts_with('/')).then_some(group);
            match same.iter_mut().find(|held| held.resource == resource) {
                Some(held) => held.groups.extend(groups),
                None => same.push(Held {
                    resource,
                    groups: groups.into_iter().collect(),
                    verbs,
                }),
            }
        }
        for mut held in by_verbs.into_values() {
            held.sort_by_cached_key(|held| (rank(&held.resource), held.resource.clone()));
            all.push((
                section,
                Part {
                    names: names.clone(),
                    held,
                },
            ));
        }
    }
    all
}

fn rank(resource: &str) -> usize {
    KNOWN
        .iter()
        .position(|known| *known == resource)
        .unwrap_or(KNOWN.len())
}

/// What makes one row: the role, the section, the objects and the verbs, whether it holds
/// everywhere, and whether every signed-in account has it.
type RowKey = (RbacName, RightGroup, Vec<String>, Vec<Held>, bool, bool);

/// The rows as they are put together.
#[derive(Default)]
struct Rows {
    places: HashMap<RowKey, usize>,
    rows: Vec<(RightRow, bool)>,
}

impl Rows {
    fn add(
        &mut self,
        section: RightGroup,
        part: Part,
        namespace: Option<&str>,
        source: &AccessSource,
    ) {
        // A sensitive right is never put aside.
        let as_everybody = source.group.as_deref() == Some(GROUP_AUTHENTICATED)
            && !matches!(section, RightGroup::Sensitive(_));
        let key = (
            source.role.clone(),
            section,
            part.names.clone(),
            part.held.clone(),
            namespace.is_none(),
            as_everybody,
        );
        if let Some(row) = self.places.get(&key) {
            let row = &mut self.rows[*row].0;
            row.sources.push(source.clone());
            if let (AccessPlace::Namespaces(all), Some(namespace)) = (&mut row.place, namespace) {
                all.push(namespace.to_string());
            }
            return;
        }
        self.places.insert(key, self.rows.len());
        self.rows.push((
            RightRow {
                group: section,
                held: part.held,
                place: place(namespace),
                names: part.names,
                sources: vec![source.clone()],
            },
            as_everybody,
        ));
    }

    /// The rows in order, then those every signed-in account has.
    fn sorted(self) -> (Vec<RightRow>, Vec<RightRow>) {
        let mut own = Vec::new();
        let mut as_everybody = Vec::new();
        for (mut row, everybody) in self.rows {
            if let AccessPlace::Namespaces(namespaces) = &mut row.place {
                namespaces.sort();
                namespaces.dedup();
            }
            row.sources.sort();
            if everybody {
                as_everybody.push(row);
            } else {
                own.push(row);
            }
        }
        for rows in [&mut own, &mut as_everybody] {
            rows.sort_by_cached_key(|row| {
                (
                    row.group,
                    width(&row.place, &row.names, &row.held),
                    row.sources[0].role.clone(),
                    row.held[0].resource.clone(),
                )
            });
        }
        (own, as_everybody)
    }
}
