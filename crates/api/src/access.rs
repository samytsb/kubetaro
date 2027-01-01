//! The page "Access rights": what the RBAC of the cluster gives, and to whom (Q1 to Q8 of
//! `docs/behaviour.md`).
//!
//! # What the UI sends and receives
//!
//! - [`crate::Command::AskAccess`] asks an [`AccessQuery`]. The host reads the roles and the
//!   bindings when it has none, or old ones, and answers with
//!   [`crate::Event::AccessUpdated`] (an [`AccessReport`]): once at once, with what it is
//!   doing, then with the answer.
//! - [`crate::Command::RefreshAccess`] reads them again.
//! - [`crate::Command::LeaveAccess`] stops the reading that runs: the page is closed.
//!
//! # What an answer is
//!
//! Names of accounts, roles and bindings, verbs and resources, as RBAC writes them. An
//! answer built on lists that could not all be read has [`AccessGap`]s: it is then a part
//! of the truth, and the page never says "nobody" from it.

use serde::{Deserialize, Serialize};

use crate::codes::{Code, Params};
use crate::time::UnixMillis;

/// Most rows of one list of an answer.
pub const ACCESS_MAX_ROWS: usize = 500;

/// Most accounts in [`AccessReport::accounts`].
pub const ACCESS_MAX_ACCOUNTS: usize = 5_000;

/// The group every signed-in account is in.
pub const GROUP_AUTHENTICATED: &str = "system:authenticated";
/// The group of the requests without an account.
pub const GROUP_UNAUTHENTICATED: &str = "system:unauthenticated";
/// The user of the requests without an account.
pub const USER_ANONYMOUS: &str = "system:anonymous";
/// The group RBAC does not limit.
pub const GROUP_MASTERS: &str = "system:masters";
/// The group of every ServiceAccount, and the start of the ones of a namespace.
pub const GROUP_SERVICE_ACCOUNTS: &str = "system:serviceaccounts";

/// The start of the user name of a ServiceAccount.
const SERVICE_ACCOUNT_USER: &str = "system:serviceaccount:";

/// The starts of the names Kubernetes and Amazon EKS keep for their own accounts.
const RESERVED: [&str; 2] = ["system:", "eks:"];

/// What an account is for RBAC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    /// A group.
    Group,
    /// A user: a person, or a program outside of the cluster.
    User,
    /// A ServiceAccount.
    ServiceAccount,
}

/// Who a role is given to: the subject of a binding.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Account {
    /// What it is.
    pub kind: AccountKind,
    /// The namespace of a ServiceAccount, empty for the others.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub namespace: String,
    /// Its name.
    pub name: String,
}

impl Account {
    /// The user `name`. The user name of a ServiceAccount is that ServiceAccount.
    pub fn user(name: impl Into<String>) -> Account {
        let name = name.into();
        if let Some((namespace, account)) = name
            .strip_prefix(SERVICE_ACCOUNT_USER)
            .and_then(|rest| rest.split_once(':'))
            .filter(|(namespace, account)| {
                !namespace.is_empty() && !account.is_empty() && !account.contains(':')
            })
        {
            return Account::service_account(namespace, account);
        }
        Account {
            kind: AccountKind::User,
            namespace: String::new(),
            name,
        }
    }

    /// The group `name`.
    pub fn group(name: impl Into<String>) -> Account {
        Account {
            kind: AccountKind::Group,
            namespace: String::new(),
            name: name.into(),
        }
    }

    /// The ServiceAccount `name` of `namespace`.
    pub fn service_account(namespace: impl Into<String>, name: impl Into<String>) -> Account {
        Account {
            kind: AccountKind::ServiceAccount,
            namespace: namespace.into(),
            name: name.into(),
        }
    }

    /// The groups it is in for sure: those the API server adds by itself. A member of a
    /// group is in these too.
    pub fn own_groups(&self) -> Vec<String> {
        let authenticated = || GROUP_AUTHENTICATED.to_string();
        match self.kind {
            AccountKind::ServiceAccount => vec![
                GROUP_SERVICE_ACCOUNTS.to_string(),
                format!("{GROUP_SERVICE_ACCOUNTS}:{}", self.namespace),
                authenticated(),
            ],
            AccountKind::User if self.name == USER_ANONYMOUS => {
                vec![GROUP_UNAUTHENTICATED.to_string()]
            }
            AccountKind::User => vec![authenticated()],
            AccountKind::Group => match self.name.as_str() {
                GROUP_AUTHENTICATED | GROUP_UNAUTHENTICATED => Vec::new(),
                name if is_service_accounts_of(name) => {
                    vec![GROUP_SERVICE_ACCOUNTS.to_string(), authenticated()]
                }
                _ => vec![authenticated()],
            },
        }
    }

    /// Whether it stands for many accounts nobody chose one by one: everybody, or every
    /// ServiceAccount of the cluster or of a namespace.
    pub fn is_everybody(&self) -> bool {
        match self.kind {
            AccountKind::User => self.name == USER_ANONYMOUS,
            AccountKind::Group => {
                matches!(
                    self.name.as_str(),
                    GROUP_AUTHENTICATED | GROUP_UNAUTHENTICATED | GROUP_SERVICE_ACCOUNTS
                ) || is_service_accounts_of(&self.name)
            }
            AccountKind::ServiceAccount => false,
        }
    }

    /// Whether its name is one Kubernetes or Amazon EKS keeps for its own accounts. What a
    /// ServiceAccount is depends on its roles: this says `false`.
    pub fn is_reserved(&self) -> bool {
        self.kind != AccountKind::ServiceAccount
            && !self.is_everybody()
            && RESERVED.iter().any(|start| self.name.starts_with(start))
    }
}

/// Whether `group` is the one of the ServiceAccounts of one namespace.
fn is_service_accounts_of(group: &str) -> bool {
    group
        .strip_prefix(GROUP_SERVICE_ACCOUNTS)
        .and_then(|rest| rest.strip_prefix(':'))
        .is_some_and(|namespace| !namespace.is_empty())
}

/// The questions of "Who has this right".
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessQuestion {
    /// Who reads the content of Secrets.
    #[default]
    ReadSecrets,
    /// Who runs a command in a Pod.
    OpenShell,
    /// Who deletes Pods, workloads, volumes, or a namespace.
    Delete,
    /// Who changes the roles and the bindings, gives more than it has, or acts as somebody
    /// else.
    ChangeRights,
    /// Who can do everything.
    Everything,
    /// A verb and a resource.
    Other(AccessRight),
}

/// A verb on a resource, or on a URL of the API server.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AccessRight {
    /// `get`, `delete`, `*`...
    pub verb: String,
    /// What it is on.
    pub on: AccessTarget,
}

/// What a verb is on.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessTarget {
    /// The objects of a kind.
    Resource {
        /// Its API group, empty for the core one.
        group: String,
        /// Its plural, with its subresource if any (`pods/exec`).
        resource: String,
        /// Whether its objects are in a namespace. A RoleBinding gives nothing on the
        /// others.
        namespaced: bool,
    },
    /// A URL that is not one of a resource (`/metrics`).
    Url(String),
}

/// What the page asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessQuery {
    /// Who can do this here.
    Who {
        /// The right.
        question: AccessQuestion,
        /// The namespaces picked for every list (empty: any of them).
        namespaces: Vec<String>,
    },
    /// What this account can do, everywhere.
    Account {
        /// The account.
        account: Account,
        /// The groups the user gave for it. The ones of [`Account::own_groups`] are added.
        groups: Vec<String>,
    },
}

/// A role or a binding.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RbacName {
    /// Its namespace. `None`: a ClusterRole or a ClusterRoleBinding.
    pub namespace: Option<String>,
    /// Its name.
    pub name: String,
}

/// Where a right comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AccessSource {
    /// The binding.
    pub binding: RbacName,
    /// The role it gives.
    pub role: RbacName,
    /// The group that has it, when it is not the account itself.
    pub group: Option<String>,
}

/// Where a right holds.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessPlace {
    /// In every namespace, and on what has none.
    Everywhere,
    /// In these ones, sorted.
    Namespaces(Vec<String>),
}

/// Verbs held on a resource.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Held {
    /// The plural of the resource with its subresource, `*` for all of them, or a URL
    /// (with its `/` at the start).
    pub resource: String,
    /// Its API groups in the role: `""` is the core one, `*` all of them. Empty for a URL.
    pub groups: Vec<String>,
    /// The verbs, those of reading first.
    pub verbs: Vec<String>,
}

/// One right of an account in the answer to "who".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    /// What it gives of what was asked.
    pub held: Vec<Held>,
    /// Where.
    pub place: AccessPlace,
    /// The only objects it is about (empty: all of them).
    pub names: Vec<String>,
    /// Where it comes from.
    pub source: AccessSource,
}

/// An account that has the right.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holder {
    /// The account.
    pub account: Account,
    /// What the widest of its rights give together: [`Holder::place`] and
    /// [`Holder::names`] are true of every verb in it.
    pub held: Vec<Held>,
    /// Where it has that.
    pub place: AccessPlace,
    /// The only objects that is about (empty: all of them).
    pub names: Vec<String>,
    /// Every right, the widest first: at least one.
    pub grants: Vec<Grant>,
}

/// A list of accounts, cut at [`ACCESS_MAX_ROWS`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HolderList {
    /// How many there are.
    pub total: usize,
    /// The first ones: everybody, then the widest rights, then by name.
    pub rows: Vec<Holder>,
}

/// Who has the right.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WhoAnswer {
    /// Users and groups.
    pub people: HolderList,
    /// ServiceAccounts.
    pub service_accounts: HolderList,
    /// For [`AccessQuestion::ReadSecrets`]: who creates Pods or opens a shell where it does
    /// not read every Secret by itself.
    pub by_pod: HolderList,
    /// The accounts of Kubernetes, by any of these ways.
    pub kubernetes: HolderList,
}

/// The rights worth a look before the others, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SensitiveRight {
    /// Every verb on every resource.
    Everything,
    /// The content of Secrets.
    ReadSecrets,
    /// A command in a Pod.
    OpenShell,
    /// A Pod, by itself or by a workload.
    CreatePods,
    /// The roles and their bindings.
    ChangeRights,
    /// Give more than one has: `escalate`, `bind`.
    PassLimits,
    /// Act as another account.
    Impersonate,
    /// Make the token of a ServiceAccount.
    CreateTokens,
    /// The kubelet of the Nodes.
    NodeProxy,
    /// Approve the certificate somebody asks for.
    ApproveCertificates,
    /// The webhooks that see and change every object.
    AdmissionWebhooks,
    /// A volume, which can be a folder of a Node.
    CreateVolumes,
    /// The namespaces, whose labels set the security of their Pods.
    ChangeNamespaces,
}

/// The section of a right of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RightGroup {
    /// Worth a look first.
    Sensitive(SensitiveRight),
    /// `delete`, `deletecollection`, the eviction of a Pod.
    Delete,
    /// `create`, `update`, `patch`.
    Change,
    /// `get`, `list`, `watch`.
    Read,
    /// The other verbs, the ways through the API server and its URLs.
    Other,
}

/// What one role gives to an account with the same verbs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RightRow {
    /// Its section.
    pub group: RightGroup,
    /// The resources, the best known first.
    pub held: Vec<Held>,
    /// Where.
    pub place: AccessPlace,
    /// The only objects it is about (empty: all of them).
    pub names: Vec<String>,
    /// The role, once for each binding that gives it: at least one.
    pub sources: Vec<AccessSource>,
}

/// What an account can do.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AccountAnswer {
    /// The groups it was looked for in.
    pub groups: Vec<String>,
    /// For a ServiceAccount: how many Pods the app sees run as it.
    pub pods: usize,
    /// It is in `system:masters`: RBAC does not limit it.
    pub unlimited: bool,
    /// Its rights, by section, the widest first in each.
    pub rows: Vec<RightRow>,
    /// How many rows there are, those past [`ACCESS_MAX_ROWS`] too.
    pub total: usize,
    /// What it has as every signed-in account does, when that is not sensitive.
    pub as_everybody: Vec<RightRow>,
    /// The bindings that give nothing: their role does not exist.
    pub without_role: Vec<AccessSource>,
    /// The bindings whose role could not be read: what they give is not known.
    pub unread: Vec<AccessSource>,
}

/// The answer to an [`AccessQuery`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessAnswer {
    /// To [`AccessQuery::Who`].
    Who(WhoAnswer),
    /// To [`AccessQuery::Account`].
    Account(AccountAnswer),
}

/// The four lists RBAC is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RbacList {
    /// ClusterRoles.
    ClusterRoles,
    /// Roles.
    Roles,
    /// ClusterRoleBindings.
    ClusterRoleBindings,
    /// RoleBindings.
    RoleBindings,
}

impl RbacList {
    /// Every list.
    pub const ALL: [RbacList; 4] = [
        RbacList::ClusterRoles,
        RbacList::Roles,
        RbacList::ClusterRoleBindings,
        RbacList::RoleBindings,
    ];

    /// Its kind as it is written for a person, never translated (`ClusterRoles`).
    pub fn title(self) -> &'static str {
        match self {
            RbacList::ClusterRoles => "ClusterRoles",
            RbacList::Roles => "Roles",
            RbacList::ClusterRoleBindings => "ClusterRoleBindings",
            RbacList::RoleBindings => "RoleBindings",
        }
    }

    /// Its plural in the API.
    pub fn plural(self) -> &'static str {
        match self {
            RbacList::ClusterRoles => "clusterroles",
            RbacList::Roles => "roles",
            RbacList::ClusterRoleBindings => "clusterrolebindings",
            RbacList::RoleBindings => "rolebindings",
        }
    }

    /// Whether its objects are in a namespace.
    pub fn is_namespaced(self) -> bool {
        matches!(self, RbacList::Roles | RbacList::RoleBindings)
    }
}

/// A list that was not read whole: the answer may miss something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessGap {
    /// The list.
    pub list: RbacList,
    /// Why: `access.*`, or the code of a connection that failed.
    pub code: Code,
    /// Its parameters: the user and the `kubectl auth can-i` command of a refusal.
    pub params: Params,
    /// The namespaces it was read in all the same.
    pub read_in: Vec<String>,
}

/// Who the app is for the API server, as RBAC names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessYou {
    /// The account.
    pub account: Account,
    /// Its groups.
    pub groups: Vec<String>,
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessReport {
    /// The question it answers.
    pub query: AccessQuery,
    /// The roles and the bindings are being read.
    pub reading: bool,
    /// When they were last read.
    pub read_at: Option<UnixMillis>,
    /// What could not be read whole.
    pub gaps: Vec<AccessGap>,
    /// The answer, `None` until they were read once.
    pub answer: Option<AccessAnswer>,
    /// The accounts the bindings name, for the picker: cut at [`ACCESS_MAX_ACCOUNTS`].
    pub accounts: Vec<Account>,
    /// Who the user is, when the API server said it.
    pub you: Option<AccessYou>,
}

impl AccessReport {
    /// Nothing could be read: [`Self::read_at`] is when it was asked for. A list that is too
    /// long was read, but for its end.
    pub fn nothing_read(&self) -> bool {
        RbacList::ALL.iter().all(|list| {
            let mut gaps = self.gaps.iter();
            gaps.any(|gap| {
                gap.list == *list && gap.read_in.is_empty() && gap.code != Code::AccessTooMany
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_name_of_a_service_account_is_that_account() {
        assert_eq!(
            Account::user("system:serviceaccount:payments:api"),
            Account::service_account("payments", "api"),
        );
        for name in [
            "system:serviceaccount:payments",
            "system:serviceaccount::api",
            "system:serviceaccount:payments:",
            "system:serviceaccount:a:b:c",
            "alice",
        ] {
            assert_eq!(Account::user(name).kind, AccountKind::User, "{name}");
        }
    }

    #[test]
    fn the_groups_the_server_adds() {
        assert_eq!(
            Account::service_account("payments", "api").own_groups(),
            [
                "system:serviceaccounts",
                "system:serviceaccounts:payments",
                "system:authenticated"
            ],
        );
        assert_eq!(
            Account::user("alice").own_groups(),
            ["system:authenticated"]
        );
        assert_eq!(Account::group("dev").own_groups(), ["system:authenticated"]);
        assert_eq!(
            Account::user("system:anonymous").own_groups(),
            ["system:unauthenticated"],
        );
        assert!(
            Account::group("system:authenticated")
                .own_groups()
                .is_empty()
        );
        assert!(
            Account::group("system:unauthenticated")
                .own_groups()
                .is_empty()
        );
        assert_eq!(
            Account::group("system:serviceaccounts:payments").own_groups(),
            ["system:serviceaccounts", "system:authenticated"],
        );
    }

    #[test]
    fn everybody_is_never_one_of_the_accounts_of_kubernetes() {
        let everybody = [
            Account::group("system:authenticated"),
            Account::group("system:unauthenticated"),
            Account::user("system:anonymous"),
            Account::group("system:serviceaccounts"),
            Account::group("system:serviceaccounts:payments"),
        ];
        for account in everybody {
            assert!(account.is_everybody(), "{account:?}");
            assert!(!account.is_reserved(), "{account:?}");
        }
        let kubernetes = [
            Account::group("system:masters"),
            Account::group("system:nodes"),
            Account::user("system:kube-scheduler"),
            Account::user("eks:addon-manager"),
        ];
        for account in kubernetes {
            assert!(!account.is_everybody(), "{account:?}");
            assert!(account.is_reserved(), "{account:?}");
        }
        // A user may be called as a group is, and the other way round.
        for account in [
            Account::user("sre"),
            Account::service_account("kube-system", "coredns"),
            Account::group("kubeadm:cluster-admins"),
        ] {
            assert!(!account.is_everybody() && !account.is_reserved());
        }
    }
}
