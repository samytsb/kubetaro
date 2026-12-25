//! "Who has this right": the bindings read towards their subjects.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use kd_api::access::{
    ACCESS_MAX_ROWS, AccessPlace, AccessQuestion, AccessSource, Account, AccountKind, Grant, Held,
    Holder, HolderList, RbacName, WhoAnswer,
};

use super::model::{Found, Rbac};
use super::rules::{Given, Scope, Wanted, add, by_pod, of_question};

/// The namespace of the control plane.
const KUBE_SYSTEM: &str = "kube-system";
/// The start of the names of the roles Kubernetes makes.
const SYSTEM_ROLE: &str = "system:";

/// The rights of each account.
type Grants = BTreeMap<Account, Vec<Grant>>;

/// Who has the right `question` asks for, in one of `namespaces` (empty: in any of them).
pub fn who(rbac: &Rbac, question: &AccessQuestion, namespaces: &[String]) -> WhoAnswer {
    let direct = grants(rbac, &of_question(question), namespaces);
    let mut by_pod = match question {
        AccessQuestion::ReadSecrets => grants(rbac, &by_pod(), namespaces),
        _ => Grants::new(),
    };
    for (account, grants) in &mut by_pod {
        if let Some(direct) = direct.get(account) {
            let own = Reach::of(direct);
            grants.retain(|grant| !own.covers(&grant.place, namespaces));
        }
    }
    by_pod.retain(|_, grants| !grants.is_empty());

    let mut people = Grants::new();
    let mut service_accounts = Grants::new();
    let mut kubernetes = Grants::new();
    for (account, grants) in direct {
        let list = if is_of_kubernetes(&account, &grants) {
            &mut kubernetes
        } else if account.kind == AccountKind::ServiceAccount {
            &mut service_accounts
        } else {
            &mut people
        };
        list.insert(account, grants);
    }
    let mut others = Grants::new();
    for (account, grants) in by_pod {
        if kubernetes.contains_key(&account) || is_of_kubernetes(&account, &grants) {
            // Its direct right, if any, says more than this one.
            kubernetes.entry(account).or_insert(grants);
        } else {
            others.insert(account, grants);
        }
    }
    WhoAnswer {
        people: listed(people),
        service_accounts: listed(service_accounts),
        by_pod: listed(others),
        kubernetes: listed(kubernetes),
    }
}

/// What each account has of what is asked, by each binding.
fn grants(rbac: &Rbac, asked: &[Wanted], namespaces: &[String]) -> Grants {
    let mut given: HashMap<(&RbacName, Scope), Given> = HashMap::new();
    let mut all = Grants::new();
    for binding in rbac.bindings() {
        let namespace = binding.at.namespace.as_deref();
        if let Some(namespace) = namespace
            && !namespaces.is_empty()
            && !namespaces.iter().any(|picked| picked == namespace)
        {
            continue;
        }
        let Found::Role(role) = rbac.role(&binding.role) else {
            continue;
        };
        let scope = Scope::of(namespace);
        let given = given
            .entry((&binding.role, scope))
            .or_insert_with(|| Given::of(role, asked, scope));
        for part in given.at(namespace) {
            for account in &binding.subjects {
                all.entry(account.clone()).or_default().push(Grant {
                    held: part.held.clone(),
                    place: place(namespace),
                    names: part.names.clone(),
                    source: AccessSource {
                        binding: binding.at.clone(),
                        role: binding.role.clone(),
                        group: None,
                    },
                });
            }
        }
    }
    all
}

pub(super) fn place(namespace: Option<&str>) -> AccessPlace {
    match namespace {
        None => AccessPlace::Everywhere,
        Some(namespace) => AccessPlace::Namespaces(vec![namespace.to_string()]),
    }
}

/// Where an account has a right on every object.
#[derive(Default)]
struct Reach<'a> {
    everywhere: bool,
    namespaces: BTreeSet<&'a str>,
}

impl<'a> Reach<'a> {
    fn of(grants: &'a [Grant]) -> Reach<'a> {
        let mut reach = Reach::default();
        for grant in grants.iter().filter(|grant| grant.names.is_empty()) {
            match &grant.place {
                AccessPlace::Everywhere => reach.everywhere = true,
                AccessPlace::Namespaces(namespaces) => {
                    reach
                        .namespaces
                        .extend(namespaces.iter().map(String::as_str));
                }
            }
        }
        reach
    }

    /// Whether `place`, as far as `asked` goes (empty: everywhere), is inside.
    fn covers(&self, place: &AccessPlace, asked: &[String]) -> bool {
        let places = match place {
            _ if self.everywhere => return true,
            AccessPlace::Everywhere if asked.is_empty() => return false,
            AccessPlace::Everywhere => asked,
            AccessPlace::Namespaces(namespaces) => namespaces,
        };
        places
            .iter()
            .all(|namespace| self.namespaces.contains(namespace.as_str()))
    }
}

/// Whether `account` is one of Kubernetes itself: by its name, or, for a ServiceAccount of
/// `kube-system`, because only the roles of Kubernetes give it this.
fn is_of_kubernetes(account: &Account, grants: &[Grant]) -> bool {
    account.is_reserved()
        || (account.kind == AccountKind::ServiceAccount
            && account.namespace == KUBE_SYSTEM
            && grants
                .iter()
                .all(|grant| grant.source.role.name.starts_with(SYSTEM_ROLE)))
}

fn listed(grants: Grants) -> HolderList {
    let mut rows: Vec<Holder> = grants
        .into_iter()
        .map(|(account, grants)| holder(account, grants))
        .collect();
    rows.sort_by_cached_key(|holder| {
        (
            !holder.account.is_everybody(),
            width(&holder.place, &holder.names, &holder.held),
            holder.account.clone(),
        )
    });
    let total = rows.len();
    rows.truncate(ACCESS_MAX_ROWS);
    HolderList { total, rows }
}

/// How wide a right is, the widest first: on every object, everywhere, in more namespaces,
/// with more verbs.
pub(super) type Width = (bool, bool, Reverse<usize>, Reverse<usize>);

pub(super) fn width(place: &AccessPlace, names: &[String], held: &[Held]) -> Width {
    let namespaces = match place {
        AccessPlace::Everywhere => 0,
        AccessPlace::Namespaces(namespaces) => namespaces.len(),
    };
    let verbs = held.iter().map(|held| held.verbs.len()).sum();
    (
        !names.is_empty(),
        *place != AccessPlace::Everywhere,
        Reverse(namespaces),
        Reverse(verbs),
    )
}

/// The row of an account: the widest of its rights in words, then all of them.
fn holder(account: Account, mut grants: Vec<Grant>) -> Holder {
    // What several bindings give at one place on the same objects is held together...
    let mut by_place: BTreeMap<(Option<String>, Vec<String>), Vec<Held>> = BTreeMap::new();
    for grant in &grants {
        let held = by_place
            .entry((grant.source.binding.namespace.clone(), grant.names.clone()))
            .or_default();
        grant.held.iter().for_each(|own| add(held, own));
    }
    // ...and what is the same in several namespaces is said once.
    let mut summaries: Vec<(AccessPlace, Vec<String>, Vec<Held>)> = Vec::new();
    for ((namespace, names), held) in by_place {
        let same = summaries
            .iter_mut()
            .find_map(|(place, own, of)| match place {
                AccessPlace::Namespaces(namespaces)
                    if namespace.is_some() && *own == names && *of == held =>
                {
                    Some(namespaces)
                }
                _ => None,
            });
        match (same, &namespace) {
            (Some(namespaces), Some(namespace)) => namespaces.push(namespace.clone()),
            _ => summaries.push((place(namespace.as_deref()), names, held)),
        }
    }
    let (place, names, held) = summaries
        .into_iter()
        .min_by_key(|(place, names, held)| width(place, names, held))
        .unwrap_or((AccessPlace::Everywhere, Vec::new(), Vec::new()));
    let in_summary = |grant: &Grant| {
        grant.names == names
            && match (&place, &grant.place) {
                (AccessPlace::Everywhere, AccessPlace::Everywhere) => true,
                (AccessPlace::Namespaces(all), AccessPlace::Namespaces(own)) => {
                    own.iter().all(|namespace| all.contains(namespace))
                }
                _ => false,
            }
    };
    grants.sort_by_cached_key(|grant| {
        (
            !in_summary(grant),
            width(&grant.place, &grant.names, &grant.held),
            grant.source.clone(),
        )
    });
    Holder {
        account,
        held,
        place,
        names,
        grants,
    }
}
