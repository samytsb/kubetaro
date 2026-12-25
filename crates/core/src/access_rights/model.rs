//! The roles and the bindings, as the four lists of the API server give them.

use std::collections::{BTreeSet, HashMap};

use kd_api::access::{ACCESS_MAX_ACCOUNTS, Account, RbacList, RbacName};
use kd_api::text::display_safe;
use serde::{Deserialize, Deserializer};

/// One rule of a role.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Rule {
    /// `verbs`.
    #[serde(deserialize_with = "texts")]
    pub verbs: Vec<String>,
    /// `apiGroups`: `""` is the core one.
    #[serde(rename = "apiGroups", deserialize_with = "texts")]
    pub groups: Vec<String>,
    /// `resources`, with their subresource if any.
    #[serde(deserialize_with = "texts")]
    pub resources: Vec<String>,
    /// `resourceNames`: empty for every object.
    #[serde(rename = "resourceNames", deserialize_with = "texts")]
    pub names: Vec<String>,
    /// `nonResourceURLs`.
    #[serde(rename = "nonResourceURLs", deserialize_with = "texts")]
    pub urls: Vec<String>,
}

/// The rules of a Role or of a ClusterRole.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Role {
    /// Its rules.
    pub rules: Vec<Rule>,
}

/// A RoleBinding or a ClusterRoleBinding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// Its namespace and its name.
    pub at: RbacName,
    /// The role it gives.
    pub role: RbacName,
    /// Who has it, each once.
    pub subjects: Vec<Account>,
}

/// What is known of the role of a binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found<'a> {
    /// It is there.
    Role(&'a Role),
    /// The list that would have it was read: it does not exist.
    Missing,
    /// That list was not read whole.
    Unread,
}

/// How much of a list was read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Extent {
    whole: bool,
    namespaces: BTreeSet<String>,
}

/// One page of a list, once it is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// How many objects it had.
    pub objects: usize,
    /// The token of the next one.
    pub next: Option<String>,
}

/// The RBAC of a cluster, as far as it was read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rbac {
    roles: HashMap<RbacName, Role>,
    bindings: Vec<Binding>,
    cluster_roles: Extent,
    namespaced_roles: Extent,
}

impl Rbac {
    /// Adds one page of `list`, the JSON of a `List`.
    pub fn add(&mut self, list: RbacList, body: &[u8]) -> Result<Page, serde_json::Error> {
        let namespaced = list.is_namespaced();
        match list {
            RbacList::ClusterRoles | RbacList::Roles => {
                let page: RawList<RawRole> = serde_json::from_slice(body)?;
                let read = page.read();
                for role in page.items {
                    if let Some(name) = role.metadata.name(namespaced) {
                        self.roles.insert(name, Role { rules: role.rules });
                    }
                }
                Ok(read)
            }
            RbacList::ClusterRoleBindings | RbacList::RoleBindings => {
                let page: RawList<RawBinding> = serde_json::from_slice(body)?;
                let read = page.read();
                self.bindings.extend(
                    page.items
                        .into_iter()
                        .filter_map(|binding| binding.read(namespaced)),
                );
                Ok(read)
            }
        }
    }

    /// `list` was read to its end, in the whole cluster (`None`) or in one namespace.
    pub fn read_whole(&mut self, list: RbacList, namespace: Option<&str>) {
        let extent = match list {
            RbacList::ClusterRoles => &mut self.cluster_roles,
            RbacList::Roles => &mut self.namespaced_roles,
            RbacList::ClusterRoleBindings | RbacList::RoleBindings => return,
        };
        match namespace {
            None => extent.whole = true,
            Some(namespace) => {
                extent.namespaces.insert(namespace.to_string());
            }
        }
    }

    /// Adds what was read of other lists.
    pub fn absorb(&mut self, other: Rbac) {
        self.roles.extend(other.roles);
        self.bindings.extend(other.bindings);
        for (own, other) in [
            (&mut self.cluster_roles, other.cluster_roles),
            (&mut self.namespaced_roles, other.namespaced_roles),
        ] {
            own.whole |= other.whole;
            own.namespaces.extend(other.namespaces);
        }
    }

    /// The bindings.
    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    /// The role `name`.
    pub fn role(&self, name: &RbacName) -> Found<'_> {
        if let Some(role) = self.roles.get(name) {
            return Found::Role(role);
        }
        let read = match &name.namespace {
            None => self.cluster_roles.whole,
            Some(namespace) => {
                self.namespaced_roles.whole || self.namespaced_roles.namespaces.contains(namespace)
            }
        };
        if read { Found::Missing } else { Found::Unread }
    }

    /// The accounts the bindings name, sorted, [`ACCESS_MAX_ACCOUNTS`] at most.
    pub fn accounts(&self) -> Vec<Account> {
        let accounts: BTreeSet<&Account> = self
            .bindings
            .iter()
            .flat_map(|binding| &binding.subjects)
            .collect();
        accounts
            .into_iter()
            .take(ACCESS_MAX_ACCOUNTS)
            .cloned()
            .collect()
    }
}

// ------------------------------------------------------------------ the JSON of the lists

#[derive(Deserialize)]
struct RawList<T> {
    #[serde(default)]
    metadata: RawListMeta,
    // Not a default: a body without `items` is not a list, and an empty answer would read as
    // "nobody".
    #[serde(deserialize_with = "or_default", bound = "T: Deserialize<'de>")]
    items: Vec<T>,
}

impl<T> RawList<T> {
    fn read(&self) -> Page {
        Page {
            objects: self.items.len(),
            next: self.metadata.next.clone().filter(|token| !token.is_empty()),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawListMeta {
    #[serde(rename = "continue")]
    next: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawMeta {
    #[serde(deserialize_with = "text")]
    namespace: String,
    #[serde(deserialize_with = "text")]
    name: String,
}

impl RawMeta {
    fn name(self, namespaced: bool) -> Option<RbacName> {
        if self.name.is_empty() || namespaced == self.namespace.is_empty() {
            return None;
        }
        Some(RbacName {
            namespace: namespaced.then_some(self.namespace),
            name: self.name,
        })
    }
}

#[derive(Deserialize)]
struct RawRole {
    #[serde(default)]
    metadata: RawMeta,
    #[serde(default, deserialize_with = "or_default")]
    rules: Vec<Rule>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawRef {
    #[serde(deserialize_with = "text")]
    kind: String,
    #[serde(deserialize_with = "text")]
    namespace: String,
    #[serde(deserialize_with = "text")]
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawBinding {
    #[serde(default)]
    metadata: RawMeta,
    #[serde(default)]
    role_ref: RawRef,
    #[serde(default, deserialize_with = "or_default")]
    subjects: Vec<RawRef>,
}

impl RawBinding {
    fn read(self, namespaced: bool) -> Option<Binding> {
        let at = self.metadata.name(namespaced)?;
        let role = RbacName {
            namespace: match self.role_ref.kind.as_str() {
                "ClusterRole" => None,
                // A Role is in the namespace of its binding, so a ClusterRoleBinding has none.
                "Role" => Some(at.namespace.clone()?),
                _ => return None,
            },
            name: self.role_ref.name,
        };
        let mut subjects: Vec<Account> = self
            .subjects
            .into_iter()
            .filter_map(|subject| subject.account(at.namespace.as_deref()))
            .collect();
        subjects.sort();
        subjects.dedup();
        Some(Binding { at, role, subjects })
    }
}

impl RawRef {
    /// The account of a subject. The namespace of a ServiceAccount is the one of its
    /// binding when it has none, so there is none in a ClusterRoleBinding.
    fn account(self, binding: Option<&str>) -> Option<Account> {
        if self.name.is_empty() {
            return None;
        }
        match self.kind.as_str() {
            "User" => Some(Account::user(self.name)),
            "Group" => Some(Account::group(self.name)),
            "ServiceAccount" => {
                let namespace = match self.namespace.as_str() {
                    "" => binding?,
                    namespace => namespace,
                };
                Some(Account::service_account(namespace, self.name))
            }
            _ => None,
        }
    }
}

/// A value that may be `null`, as Go writes an empty list.
fn or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

fn text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    or_default(deserializer).map(clean)
}

fn texts<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    let texts: Vec<String> = or_default(deserializer)?;
    Ok(texts.into_iter().map(clean).collect())
}

/// `text` as it is shown and compared.
pub(super) fn clean(text: String) -> String {
    match display_safe(&text) {
        std::borrow::Cow::Borrowed(_) => text,
        std::borrow::Cow::Owned(cleaned) => cleaned,
    }
}
