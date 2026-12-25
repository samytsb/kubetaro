//! The texts of the page "Access rights" (Q1 to Q8 of `docs/behaviour.md`).

/// The keys, each with its English text.
pub mod keys {
    /// "Access rights".
    pub const TITLE: &str = "rights.title";
    /// "Questions about the rights".
    pub const TABS: &str = "rights.tabs";
    /// "Who has this right".
    pub const TAB_WHO: &str = "rights.tab.who";
    /// "The rights of an account".
    pub const TAB_ACCOUNT: &str = "rights.tab.account";
    /// "Right".
    pub const QUESTIONS: &str = "rights.questions";
    /// "Read Secrets".
    pub const ASK_SECRETS: &str = "rights.ask.read_secrets";
    /// "Open a shell".
    pub const ASK_SHELL: &str = "rights.ask.open_shell";
    /// "Delete".
    pub const ASK_DELETE: &str = "rights.ask.delete";
    /// "Change the rights".
    pub const ASK_RIGHTS: &str = "rights.ask.change_rights";
    /// "Do everything".
    pub const ASK_EVERYTHING: &str = "rights.ask.everything";
    /// "Other…".
    pub const ASK_OTHER: &str = "rights.ask.other";
    /// "Verb".
    pub const VERB: &str = "rights.verb";
    /// "Resource".
    pub const RESOURCE: &str = "rights.resource";
    /// "Find or type a verb".
    pub const FIND_VERB: &str = "rights.find.verb";
    /// "Find a resource, or type a URL".
    pub const FIND_RESOURCE: &str = "rights.find.resource";
    /// "Find an account, or type its name".
    pub const FIND_ACCOUNT: &str = "rights.find.account";
    /// "Find a group, or type its name".
    pub const FIND_GROUP: &str = "rights.find.group";
    /// "User".
    pub const USER: &str = "rights.user";
    /// "Group".
    pub const GROUP: &str = "rights.group";
    /// "You".
    pub const YOU: &str = "rights.you";
    /// "Account".
    pub const ACCOUNT: &str = "rights.account";
    /// "choose".
    pub const CHOOSE: &str = "rights.choose";
    /// "Their groups".
    pub const GROUPS: &str = "rights.groups";
    /// "none".
    pub const GROUPS_NONE: &str = "rights.groups.none";
    /// "{count} groups" (counted).
    pub const GROUPS_COUNT: &str = "rights.groups.count";
    /// "Choose an account to see its rights".
    pub const CHOOSE_FIRST: &str = "rights.choose_first";
    /// "Read at {time}".
    pub const READ_AT: &str = "rights.read_at";
    /// "Reading the roles…".
    pub const READING: &str = "rights.reading";
    /// "Refresh".
    pub const REFRESH: &str = "rights.refresh";
    /// "{count} people or groups" (counted).
    pub const PEOPLE: &str = "rights.people";
    /// "{count} ServiceAccounts" (counted).
    pub const SERVICE_ACCOUNTS: &str = "rights.service_accounts";
    /// "{a} and {b}".
    pub const AND: &str = "rights.and";
    /// "At least {who}".
    pub const AT_LEAST: &str = "rights.at_least";
    /// "Every signed-in account".
    pub const EVERYBODY: &str = "rights.everybody";
    /// "Anybody, even without an account,".
    pub const ANYBODY: &str = "rights.anybody";
    /// "{who} can {do}" (counted).
    pub const CAN: &str = "rights.can";
    /// "Nobody can {do}".
    pub const NOBODY: &str = "rights.nobody";
    /// "Only accounts of Kubernetes can {do}".
    pub const ONLY_KUBERNETES: &str = "rights.only_kubernetes";
    /// "Nobody can {do} directly".
    pub const ONLY_BY_POD: &str = "rights.only_by_pod";
    /// "No account found that can {do}, but the answer is incomplete".
    pub const NONE_FOUND: &str = "rights.none_found";
    /// "read the Secrets {of}".
    pub const DO_SECRETS: &str = "rights.do.read_secrets";
    /// "open a shell {in}".
    pub const DO_SHELL: &str = "rights.do.open_shell";
    /// "delete Pods, workloads or volumes {in}".
    pub const DO_DELETE: &str = "rights.do.delete";
    /// "change the rights {in}".
    pub const DO_RIGHTS: &str = "rights.do.change_rights";
    /// "do everything {in}".
    pub const DO_EVERYTHING: &str = "rights.do.everything";
    /// "of {namespace}".
    pub const OF_ONE: &str = "rights.of.one_namespace";
    /// "of at least one namespace".
    pub const OF_ANY: &str = "rights.of.any_namespace";
    /// "of at least one of the {number} chosen namespaces".
    pub const OF_SOME: &str = "rights.of.some_namespaces";
    /// "in {namespace}".
    pub const IN_ONE: &str = "rights.in.one_namespace";
    /// "in at least one namespace".
    pub const IN_ANY: &str = "rights.in.any_namespace";
    /// "in at least one of the {number} chosen namespaces".
    pub const IN_SOME: &str = "rights.in.some_namespaces";
    /// "read {what} {in}".
    pub const VERB_GET: &str = "rights.verb.get";
    /// "list {what} {in}".
    pub const VERB_LIST: &str = "rights.verb.list";
    /// "watch {what} {in}".
    pub const VERB_WATCH: &str = "rights.verb.watch";
    /// "create {what} {in}".
    pub const VERB_CREATE: &str = "rights.verb.create";
    /// "replace {what} {in}".
    pub const VERB_UPDATE: &str = "rights.verb.update";
    /// "change {what} {in}".
    pub const VERB_PATCH: &str = "rights.verb.patch";
    /// "delete {what} {in}".
    pub const VERB_DELETE: &str = "rights.verb.delete";
    /// "delete {what} all at once {in}".
    pub const VERB_DELETE_ALL: &str = "rights.verb.deletecollection";
    /// "do everything on {what} {in}".
    pub const VERB_ANY: &str = "rights.verb.any";
    /// "use the verb {verb} on {what} {in}".
    pub const VERB_OTHER: &str = "rights.verb.other";
    /// "{kind}".
    pub const SOME_OF_KIND: &str = "rights.some_of_kind";
    /// "{resource} is not a resource the app knows on this cluster: the answer takes it as written".
    pub const NOT_SERVED: &str = "rights.not_served";
    /// "Account".
    pub const COL_ACCOUNT: &str = "rights.col.account";
    /// "Right".
    pub const COL_RIGHT: &str = "rights.col.right";
    /// "Verbs".
    pub const COL_VERBS: &str = "rights.col.verbs";
    /// "Where".
    pub const COL_WHERE: &str = "rights.col.where";
    /// "Role".
    pub const COL_ROLE: &str = "rights.col.role";
    /// "Binding".
    pub const COL_BINDING: &str = "rights.col.binding";
    /// "People and groups".
    pub const SECTION_PEOPLE: &str = "rights.section.people";
    /// "ServiceAccounts".
    pub const SECTION_SERVICE_ACCOUNTS: &str = "rights.section.service_accounts";
    /// "Sensitive rights".
    pub const SECTION_SENSITIVE: &str = "rights.section.sensitive";
    /// "Delete".
    pub const SECTION_DELETE: &str = "rights.section.delete";
    /// "Change".
    pub const SECTION_CHANGE: &str = "rights.section.change";
    /// "Read".
    pub const SECTION_READ: &str = "rights.section.read";
    /// "Others".
    pub const SECTION_OTHER: &str = "rights.section.other";
    /// "everywhere".
    pub const EVERYWHERE: &str = "rights.everywhere";
    /// "{count} namespaces" (counted).
    pub const NAMESPACES: &str = "rights.namespaces";
    /// ", only {names}".
    pub const ONLY: &str = "rights.only";
    /// "and {count} others" (counted).
    pub const OTHERS: &str = "rights.others";
    /// "{count} more are not shown" (counted).
    pub const NOT_SHOWN: &str = "rights.not_shown";
    /// "by the group {group}".
    pub const BY_GROUP: &str = "rights.by_group";
    /// "by way of {kinds}".
    pub const WITH: &str = "rights.with";
    /// "Every resource".
    pub const ALL_RESOURCES: &str = "rights.all_resources";
    /// "Everything of {group}".
    pub const ALL_OF_GROUP: &str = "rights.all_of_group";
    /// "all".
    pub const ALL_VERBS: &str = "rights.all_verbs";
    /// "every signed-in account".
    pub const IS_AUTHENTICATED: &str = "rights.is.authenticated";
    /// "the requests without an account".
    pub const IS_UNAUTHENTICATED: &str = "rights.is.unauthenticated";
    /// "every ServiceAccount".
    pub const IS_SERVICE_ACCOUNTS: &str = "rights.is.service_accounts";
    /// "every ServiceAccount of {namespace}".
    pub const IS_SERVICE_ACCOUNTS_OF: &str = "rights.is.service_accounts_of";
    /// "By way of a Pod, {count} accounts" (counted).
    pub const BY_POD: &str = "rights.by_pod";
    /// ": creating Pods or opening a shell in them reaches these Secrets".
    pub const BY_POD_TEXT: &str = "rights.by_pod_text";
    /// "Accounts of Kubernetes, {number}".
    pub const KUBERNETES: &str = "rights.kubernetes";
    /// ": those of the control plane and of the cloud provider, whose names start with system: or eks:".
    pub const KUBERNETES_TEXT: &str = "rights.kubernetes_text";
    /// "What every signed-in account can do".
    pub const AS_EVERYBODY: &str = "rights.as_everybody";
    /// ": {count} rights given to the group system:authenticated" (counted).
    pub const AS_EVERYBODY_TEXT: &str = "rights.as_everybody_text";
    /// "{count} bindings give nothing" (counted).
    pub const WITHOUT_ROLE: &str = "rights.without_role";
    /// ": the role does not exist".
    pub const WITHOUT_ROLE_TEXT: &str = "rights.without_role_text";
    /// "{count} bindings are not known" (counted).
    pub const UNREAD: &str = "rights.unread";
    /// ": the role could not be read".
    pub const UNREAD_TEXT: &str = "rights.unread_text";
    /// "Unfold or fold".
    pub const FOLD: &str = "rights.fold";
    /// "Used by {count} Pods" (counted).
    pub const PODS: &str = "rights.pods";
    /// "Used by no Pod the app sees".
    pub const NO_POD: &str = "rights.no_pod";
    /// "In the groups {groups}" (counted).
    pub const IN_GROUPS: &str = "rights.in_groups";
    /// "In {namespace}, {account} can {list}".
    pub const ACCOUNT_CAN_IN: &str = "rights.account_can_in";
    /// "In every namespace, {account} can {list}".
    pub const ACCOUNT_CAN_EVERYWHERE: &str = "rights.account_can_everywhere";
    /// "Depending on the namespace, {account} can {list}".
    pub const ACCOUNT_CAN_SOMEWHERE: &str = "rights.account_can_somewhere";
    /// "{account} has no sensitive right".
    pub const ACCOUNT_CALM: &str = "rights.account_calm";
    /// "{account} has no right of its own".
    pub const ACCOUNT_NOTHING: &str = "rights.account_nothing";
    /// "No sensitive right found for {account}, but the answer is incomplete".
    pub const ACCOUNT_CALM_SEEN: &str = "rights.account_calm_seen";
    /// "{account} can do everything: the RBAC does not limit the group system:masters".
    pub const ACCOUNT_UNLIMITED: &str = "rights.account_unlimited";
    /// "do everything".
    pub const CAN_EVERYTHING: &str = "rights.right.everything";
    /// "read Secrets".
    pub const CAN_SECRETS: &str = "rights.right.read_secrets";
    /// "read {count} Secrets" (counted).
    pub const CAN_SOME_SECRETS: &str = "rights.right.read_some_secrets";
    /// "open a shell in the Pods".
    pub const CAN_SHELL: &str = "rights.right.open_shell";
    /// "create Pods".
    pub const CAN_PODS: &str = "rights.right.create_pods";
    /// "change the rights".
    pub const CAN_RIGHTS: &str = "rights.right.change_rights";
    /// "give more rights than it has".
    pub const CAN_PASS: &str = "rights.right.pass_limits";
    /// "act as another account".
    pub const CAN_IMPERSONATE: &str = "rights.right.impersonate";
    /// "create tokens of ServiceAccounts".
    pub const CAN_TOKENS: &str = "rights.right.create_tokens";
    /// "reach the kubelet of the Nodes".
    pub const CAN_NODES: &str = "rights.right.node_proxy";
    /// "approve certificates".
    pub const CAN_CERTIFICATES: &str = "rights.right.approve_certificates";
    /// "change the admission webhooks".
    pub const CAN_WEBHOOKS: &str = "rights.right.admission_webhooks";
    /// "create PersistentVolumes".
    pub const CAN_VOLUMES: &str = "rights.right.create_volumes";
    /// "change namespaces".
    pub const CAN_NAMESPACES: &str = "rights.right.change_namespaces";
    /// "Whoever creates Pods, or opens a shell in them, also reaches the Secrets and the ServiceAccounts of their namespace.".
    pub const NOTE_POD: &str = "rights.note_pod";
    /// "Only the RBAC is read: an access entry of EKS, the IAM of GKE or an authorization webhook may give more.".
    pub const LIMIT_RBAC: &str = "rights.limit.rbac";
    /// "The cluster does not know the members of a group: they come from the certificate or the sign-in of each person.".
    pub const LIMIT_GROUPS: &str = "rights.limit.groups";
    /// "The cluster does not know the groups of a user: add them in the filter row to see what they give.".
    pub const LIMIT_USER: &str = "rights.limit.user";
    /// "The members of the group system:masters can do everything, whatever the RBAC says.".
    pub const LIMIT_MASTERS: &str = "rights.limit.masters";
    /// "Incomplete answer".
    pub const INCOMPLETE: &str = "rights.incomplete";
    /// ": rights given everywhere may be missing.".
    pub const MISSING_CLUSTER_BINDINGS: &str = "rights.missing.cluster_role_bindings";
    /// ": rights given in one namespace may be missing.".
    pub const MISSING_BINDINGS: &str = "rights.missing.role_bindings";
    /// ": what some roles give is not known.".
    pub const MISSING_ROLES: &str = "rights.missing.roles";
    /// "Read only in {namespaces}.".
    pub const READ_IN: &str = "rights.read_in";
    /// "Its rights".
    pub const OF_OBJECT: &str = "rights.of_object";
    /// "What the ServiceAccount {name} can do".
    pub const OF_OBJECT_TITLE: &str = "rights.of_object_title";
    /// "Tabs of Access rights".
    pub const SHORTCUT_TABS: &str = "rights.shortcut.tabs";
    /// "Next right".
    pub const SHORTCUT_NEXT: &str = "rights.shortcut.next";
    /// "Find a resource, or an account".
    pub const SHORTCUT_FIND: &str = "rights.shortcut.find";
    /// "Read the roles again".
    pub const SHORTCUT_REFRESH: &str = "rights.shortcut.refresh";
}

/// Every key of [`keys`].
pub const ALL_KEYS: &[&str] = &[
    keys::TITLE,
    keys::TABS,
    keys::TAB_WHO,
    keys::TAB_ACCOUNT,
    keys::QUESTIONS,
    keys::ASK_SECRETS,
    keys::ASK_SHELL,
    keys::ASK_DELETE,
    keys::ASK_RIGHTS,
    keys::ASK_EVERYTHING,
    keys::ASK_OTHER,
    keys::VERB,
    keys::RESOURCE,
    keys::FIND_VERB,
    keys::FIND_RESOURCE,
    keys::FIND_ACCOUNT,
    keys::FIND_GROUP,
    keys::USER,
    keys::GROUP,
    keys::YOU,
    keys::ACCOUNT,
    keys::CHOOSE,
    keys::GROUPS,
    keys::GROUPS_NONE,
    keys::GROUPS_COUNT,
    keys::CHOOSE_FIRST,
    keys::READ_AT,
    keys::READING,
    keys::REFRESH,
    keys::PEOPLE,
    keys::SERVICE_ACCOUNTS,
    keys::AND,
    keys::AT_LEAST,
    keys::EVERYBODY,
    keys::ANYBODY,
    keys::CAN,
    keys::NOBODY,
    keys::ONLY_KUBERNETES,
    keys::ONLY_BY_POD,
    keys::NONE_FOUND,
    keys::DO_SECRETS,
    keys::DO_SHELL,
    keys::DO_DELETE,
    keys::DO_RIGHTS,
    keys::DO_EVERYTHING,
    keys::OF_ONE,
    keys::OF_ANY,
    keys::OF_SOME,
    keys::IN_ONE,
    keys::IN_ANY,
    keys::IN_SOME,
    keys::VERB_GET,
    keys::VERB_LIST,
    keys::VERB_WATCH,
    keys::VERB_CREATE,
    keys::VERB_UPDATE,
    keys::VERB_PATCH,
    keys::VERB_DELETE,
    keys::VERB_DELETE_ALL,
    keys::VERB_ANY,
    keys::VERB_OTHER,
    keys::SOME_OF_KIND,
    keys::NOT_SERVED,
    keys::COL_ACCOUNT,
    keys::COL_RIGHT,
    keys::COL_VERBS,
    keys::COL_WHERE,
    keys::COL_ROLE,
    keys::COL_BINDING,
    keys::SECTION_PEOPLE,
    keys::SECTION_SERVICE_ACCOUNTS,
    keys::SECTION_SENSITIVE,
    keys::SECTION_DELETE,
    keys::SECTION_CHANGE,
    keys::SECTION_READ,
    keys::SECTION_OTHER,
    keys::EVERYWHERE,
    keys::NAMESPACES,
    keys::ONLY,
    keys::OTHERS,
    keys::NOT_SHOWN,
    keys::BY_GROUP,
    keys::WITH,
    keys::ALL_RESOURCES,
    keys::ALL_OF_GROUP,
    keys::ALL_VERBS,
    keys::IS_AUTHENTICATED,
    keys::IS_UNAUTHENTICATED,
    keys::IS_SERVICE_ACCOUNTS,
    keys::IS_SERVICE_ACCOUNTS_OF,
    keys::BY_POD,
    keys::BY_POD_TEXT,
    keys::KUBERNETES,
    keys::KUBERNETES_TEXT,
    keys::AS_EVERYBODY,
    keys::AS_EVERYBODY_TEXT,
    keys::WITHOUT_ROLE,
    keys::WITHOUT_ROLE_TEXT,
    keys::UNREAD,
    keys::UNREAD_TEXT,
    keys::FOLD,
    keys::PODS,
    keys::NO_POD,
    keys::IN_GROUPS,
    keys::ACCOUNT_CAN_IN,
    keys::ACCOUNT_CAN_EVERYWHERE,
    keys::ACCOUNT_CAN_SOMEWHERE,
    keys::ACCOUNT_CALM,
    keys::ACCOUNT_NOTHING,
    keys::ACCOUNT_CALM_SEEN,
    keys::ACCOUNT_UNLIMITED,
    keys::CAN_EVERYTHING,
    keys::CAN_SECRETS,
    keys::CAN_SOME_SECRETS,
    keys::CAN_SHELL,
    keys::CAN_PODS,
    keys::CAN_RIGHTS,
    keys::CAN_PASS,
    keys::CAN_IMPERSONATE,
    keys::CAN_TOKENS,
    keys::CAN_NODES,
    keys::CAN_CERTIFICATES,
    keys::CAN_WEBHOOKS,
    keys::CAN_VOLUMES,
    keys::CAN_NAMESPACES,
    keys::NOTE_POD,
    keys::LIMIT_RBAC,
    keys::LIMIT_GROUPS,
    keys::LIMIT_USER,
    keys::LIMIT_MASTERS,
    keys::INCOMPLETE,
    keys::MISSING_CLUSTER_BINDINGS,
    keys::MISSING_BINDINGS,
    keys::MISSING_ROLES,
    keys::READ_IN,
    keys::OF_OBJECT,
    keys::OF_OBJECT_TITLE,
    keys::SHORTCUT_TABS,
    keys::SHORTCUT_NEXT,
    keys::SHORTCUT_FIND,
    keys::SHORTCUT_REFRESH,
];
