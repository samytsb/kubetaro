//! The texts of the page "Before an upgrade" (U1 to U9 of `docs/behaviour.md`).

/// The keys, each with its English text.
pub mod keys {
    // ---- the page ----
    /// "Before an upgrade".
    pub const TITLE: &str = "upgrade.title";
    /// "What is checked".
    pub const TABS: &str = "upgrade.tabs";
    /// "All".
    pub const TAB_ALL: &str = "upgrade.tab.all";
    /// "Versions".
    pub const TAB_VERSIONS: &str = "upgrade.tab.versions";
    /// "APIs".
    pub const TAB_APIS: &str = "upgrade.tab.apis";
    /// "Drain".
    pub const TAB_DRAIN: &str = "upgrade.tab.drain";
    /// "Webhooks".
    pub const TAB_WEBHOOKS: &str = "upgrade.tab.webhooks";
    /// "From {current} to".
    pub const FROM: &str = "upgrade.from";
    /// "Target version".
    pub const TARGET: &str = "upgrade.target";
    /// "Copy as Markdown".
    pub const COPY: &str = "upgrade.copy";
    /// "Read the cluster again".
    pub const REFRESH: &str = "upgrade.refresh";
    /// "Reading the cluster…".
    pub const READING: &str = "upgrade.reading";

    // ---- the answer ----
    /// "{count} points to settle before going to {target}" (counted).
    pub const LEDE: &str = "upgrade.lede";
    /// "Nothing blocking in what was read".
    pub const CALM: &str = "upgrade.calm";
    /// "The version of the cluster could not be read, and everything here depends on it".
    pub const NO_VERSION: &str = "upgrade.no_version";
    /// "{count} others to check." (counted).
    pub const OTHERS_TO_CHECK: &str = "upgrade.others_to_check";
    /// "{count} points to check." (counted).
    pub const TO_CHECK: &str = "upgrade.to_check";
    /// "{count} workloads will stop for a while during the drain of their Node." (counted).
    pub const WILL_STOP: &str = "upgrade.will_stop";
    /// "{count} checks could not be made." (counted).
    pub const NOT_CHECKED: &str = "upgrade.not_checked";

    // ---- the versions ----
    /// "{count} Nodes" (counted).
    pub const NODES: &str = "upgrade.nodes";
    /// "API server".
    pub const API_SERVER: &str = "upgrade.api_server";
    /// "Kubelets".
    pub const KUBELETS: &str = "upgrade.kubelets";
    /// "Accepted by a {target} API server".
    pub const ACCEPTED: &str = "upgrade.accepted";
    /// "The API server goes through each version, one at a time: {versions}".
    pub const STEPS: &str = "upgrade.steps";
    /// "{name} in {minor}".
    pub const IN_VERSION: &str = "upgrade.in_version";
    /// "To upgrade before the API server: a {target} accepts kubelets from {oldest} on".
    pub const TOO_OLD: &str = "upgrade.too_old";
    /// "Newer than {target}: a kubelet is never newer than its API server".
    pub const TOO_NEW: &str = "upgrade.too_new";
    /// "The version of the kubelet could not be read".
    pub const UNKNOWN_VERSION: &str = "upgrade.unknown_version";
    /// "{nodes} at most {gap} versions behind {target}".
    pub const NODES_FINE: &str = "upgrade.nodes_fine";

    // ---- the APIs ----
    /// "APIs removed in {target}".
    pub const APIS_IN: &str = "upgrade.apis_in";
    /// "APIs removed up to {target}".
    pub const APIS_UNTIL: &str = "upgrade.apis_until";
    /// "becomes".
    pub const BECOMES: &str = "upgrade.becomes";
    /// "served since {since}".
    pub const SINCE: &str = "upgrade.since";
    /// "removed in {removed}".
    pub const REMOVED_IN: &str = "upgrade.removed_in";
    /// "already removed in {removed}".
    pub const GONE_IN: &str = "upgrade.gone_in";
    /// "without a replacement".
    pub const ALONE: &str = "upgrade.alone";
    /// "A client".
    pub const CLIENT: &str = "upgrade.client";
    /// "Called since the API server started. Only its audit log says by whom".
    pub const CALLED: &str = "upgrade.called";
    /// "Call counter".
    pub const COUNTER: &str = "upgrade.counter";
    /// "{manager} wrote it in {version} on {date}. To check: it may have changed since".
    pub const WRITTEN: &str = "upgrade.written";
    /// "{manager} wrote them in {version}, last on {date}. To check: it may have changed since".
    pub const WRITTEN_MANY: &str = "upgrade.written_many";
    /// "Written in {version} by {manager}. To check: it may have changed since".
    pub const WRITTEN_BY: &str = "upgrade.written_by";
    /// "Trace in the object".
    pub const TRACE: &str = "upgrade.trace";
    /// "Kubernetes {removed} no longer has this kind of object: replace what it does before".
    pub const KIND_LEAVES: &str = "upgrade.kind_leaves";
    /// "{kind} in {version}: served, without a trace of use".
    pub const UNUSED: &str = "upgrade.unused";
    /// "{kind} in {version}: served, and its use could not be read whole".
    pub const UNUSED_SO_FAR: &str = "upgrade.unused_so_far";
    /// "This cluster serves none of the {count} APIs that leave" (counted).
    pub const NONE_SERVED: &str = "upgrade.none_served";
    /// "{count} other APIs leave, which this cluster does not serve" (counted).
    pub const OTHERS_NOT_SERVED: &str = "upgrade.others_not_served";
    /// "No API leaves up to {target}".
    pub const NONE_LEAVES: &str = "upgrade.none_leaves";
    /// "This version of the app knows the removals up to {known}. Those after it are not checked".
    pub const PAST_TABLE: &str = "upgrade.past_table";
    /// "Reading the counter of the calls to the deprecated APIs…".
    pub const READING_CALLS: &str = "upgrade.reading_calls";

    // ---- the Helm releases ----
    /// "{count} Helm releases were not read." (counted).
    pub const RELEASES_UNREAD: &str = "upgrade.releases_unread";
    /// "A release that names a removed API fails at its next upgrade. Their manifests are in
    /// Secrets.".
    pub const RELEASES_WHY: &str = "upgrade.releases_why";
    /// "Read the manifests".
    pub const READ_MANIFESTS: &str = "upgrade.read_manifests";
    /// "Reading the manifests…".
    pub const READING_MANIFESTS: &str = "upgrade.reading_manifests";
    /// "No Helm release".
    pub const NO_RELEASE: &str = "upgrade.no_release";
    /// "Manifests of the Helm releases".
    pub const MANIFESTS: &str = "upgrade.manifests";
    /// "{count} read at {time}, no value kept" (counted).
    pub const MANIFESTS_READ: &str = "upgrade.manifests_read";
    /// "Helm release".
    pub const RELEASE: &str = "upgrade.release";
    /// "Revision {revision} names it: the next upgrade of the release will fail".
    pub const NAMES_GONE: &str = "upgrade.names_gone";
    /// "Revision {revision} names it: once the cluster is in {removed}, the next upgrade of the
    /// release will fail".
    pub const NAMES_LEAVING: &str = "upgrade.names_leaving";
    /// "{count} releases" (counted).
    pub const RELEASES: &str = "upgrade.releases";
    /// "{count} other releases" (counted).
    pub const OTHER_RELEASES: &str = "upgrade.other_releases";
    /// "{releases}: no removed API up to {target}".
    pub const CLEAN: &str = "upgrade.clean";
    /// "{count} manifests could not be read" (counted).
    pub const MANIFESTS_FAILED: &str = "upgrade.manifests_failed";
    /// "{count} releases were left out: there are more than the app reads" (counted).
    pub const MANIFESTS_LEFT: &str = "upgrade.manifests_left";

    // ---- the drain ----
    /// "Drain of the Nodes".
    pub const DRAIN: &str = "upgrade.drain";
    /// "Needs {count} ready Pods" (counted).
    pub const NEEDS: &str = "upgrade.needs";
    /// "{needs} out of {covers}: never lets one stop".
    pub const BUDGET_NEVER: &str = "upgrade.budget_never";
    /// "{needs}, {ready} for now: unblocked once {count} more Pods are ready" (counted).
    pub const BUDGET_WAITS: &str = "upgrade.budget_waits";
    /// "Kubernetes cannot work it out: it lets no Pod stop".
    pub const BUDGET_FAILED: &str = "upgrade.budget_failed";
    /// "Changed, and Kubernetes has not worked it out again yet".
    pub const BUDGET_UNREAD: &str = "upgrade.budget_unread";
    /// "In {count} budgets, {names}: Kubernetes refuses the eviction" (counted).
    pub const SEVERAL_BUDGETS: &str = "upgrade.several_budgets";
    /// "Without a controller: the drain stops, and nothing makes it again if it is deleted".
    pub const NO_CONTROLLER: &str = "upgrade.no_controller";
    /// "Its volume is on this Node: it cannot start again elsewhere".
    pub const NODE_VOLUME: &str = "upgrade.node_volume";
    /// "{count} budgets" (counted).
    pub const BUDGETS: &str = "upgrade.budgets";
    /// "{budgets} each let at least 1 Pod go" (counted).
    pub const BUDGETS_FINE: &str = "upgrade.budgets_fine";
    /// "No Pod without a controller".
    pub const CONTROLLERS_FINE: &str = "upgrade.controllers_fine";
    /// "{count} workloads with only 1 replica" (counted).
    pub const SINGLE_NAME: &str = "upgrade.single_name";
    /// "{workloads}: down while its Pod starts again elsewhere".
    pub const SINGLE: &str = "upgrade.single";
    /// "{count} Pods with an emptyDir" (counted).
    pub const EMPTY_DIRS_NAME: &str = "upgrade.empty_dirs_name";
    /// "{pods}: what it holds is lost with the Pod".
    pub const EMPTY_DIRS: &str = "upgrade.empty_dirs";

    // ---- the webhooks ----
    /// "Admission webhooks".
    pub const WEBHOOKS: &str = "upgrade.webhooks";
    /// "Refuses {what}: no ready Pod behind {service}".
    pub const WEBHOOK_DOWN: &str = "upgrade.webhook_down";
    /// "{name}".
    pub const THE: &str = "upgrade.the";
    /// "everything".
    pub const EVERYTHING: &str = "upgrade.everything";
    /// "{count} webhooks" (counted).
    pub const WEBHOOK_COUNT: &str = "upgrade.webhook_count";
    /// "{webhooks} refuse everything when they do not answer: each has a ready Pod" (counted).
    pub const WEBHOOKS_FINE: &str = "upgrade.webhooks_fine";
    /// "No webhook refuses everything when it does not answer".
    pub const NO_WEBHOOK: &str = "upgrade.no_webhook";
    /// "{webhooks} are outside of the cluster: the app cannot tell whether they answer" (counted).
    pub const WEBHOOKS_OUTSIDE: &str = "upgrade.webhooks_outside";

    // ---- what could not be read ----
    /// "Version of the API server not read.".
    pub const GAP_VERSION: &str = "upgrade.gap.version";
    /// "Nodes not read.".
    pub const GAP_NODES: &str = "upgrade.gap.nodes";
    /// "APIs served by the cluster not read.".
    pub const GAP_SERVED: &str = "upgrade.gap.served";
    /// "Calls to the deprecated APIs not read.".
    pub const GAP_CALLS: &str = "upgrade.gap.calls";
    /// "{kinds} not read.".
    pub const GAP_OBJECTS: &str = "upgrade.gap.objects";
    /// "Pods not read.".
    pub const GAP_PODS: &str = "upgrade.gap.pods";
    /// "PodDisruptionBudgets not read.".
    pub const GAP_BUDGETS: &str = "upgrade.gap.budgets";
    /// "Deployments and StatefulSets not read.".
    pub const GAP_WORKLOADS: &str = "upgrade.gap.workloads";
    /// "PersistentVolumes not read.".
    pub const GAP_VOLUMES: &str = "upgrade.gap.volumes";
    /// "Admission webhooks not read.".
    pub const GAP_WEBHOOKS: &str = "upgrade.gap.webhooks";
    /// "Pods behind the webhooks not read.".
    pub const GAP_SERVICES: &str = "upgrade.gap.services";
    /// "Helm releases not read.".
    pub const GAP_RELEASES: &str = "upgrade.gap.releases";
    /// "The account {user} may not read the metrics of the API server.".
    pub const WHY_METRICS: &str = "upgrade.why.metrics";
    /// "The account {user} has no right to.".
    pub const WHY_REFUSED: &str = "upgrade.why.refused";
    /// "This account has no right to.".
    pub const WHY_NO_RIGHT: &str = "upgrade.why.no_right";
    /// "There is more than the app reads.".
    pub const WHY_TOO_MUCH: &str = "upgrade.why.too_much";
    /// "The answer did not come in time.".
    pub const WHY_TIMEOUT: &str = "upgrade.why.timeout";
    /// "The cluster did not give it.".
    pub const WHY_FAILED: &str = "upgrade.why.failed";

    // ---- what the page does not check ----
    /// "What this page does not check".
    pub const LIMITS: &str = "upgrade.limits";
    /// "Argo CD, External Secrets, cert-manager and the other controllers: each one publishes the
    /// versions of Kubernetes it accepts.".
    pub const LIMIT_CONTROLLERS: &str = "upgrade.limit.controllers";
    /// "kube-proxy, the network, the storage and the add-ons of your host.".
    pub const LIMIT_HOST: &str = "upgrade.limit.host";
    /// "The removals come from the documentation of Kubernetes, up to {known}.".
    pub const LIMIT_TABLE: &str = "upgrade.limit.table";
    /// "The calls to the deprecated APIs are counted by a single API server, since it started.".
    pub const LIMIT_COUNTER: &str = "upgrade.limit.counter";

    // ---- the Markdown copy ----
    /// "{context}, from {current} to {target}".
    pub const MARKDOWN_TITLE: &str = "upgrade.markdown.title";
    /// "Read on {datetime}. API server in {version}.".
    pub const MARKDOWN_READ: &str = "upgrade.markdown.read";
    /// "To check".
    pub const MARKDOWN_CHECK: &str = "upgrade.markdown.check";

    // ---- the shortcuts sheet ----
    /// "Tabs of Before an upgrade".
    pub const SHORTCUT_TABS: &str = "upgrade.shortcut.tabs";
    /// "Next target version".
    pub const SHORTCUT_TARGET: &str = "upgrade.shortcut.target";
}

/// Every key of [`keys`].
pub const ALL_KEYS: &[&str] = &[
    keys::TITLE,
    keys::TABS,
    keys::TAB_ALL,
    keys::TAB_VERSIONS,
    keys::TAB_APIS,
    keys::TAB_DRAIN,
    keys::TAB_WEBHOOKS,
    keys::FROM,
    keys::TARGET,
    keys::COPY,
    keys::REFRESH,
    keys::READING,
    keys::LEDE,
    keys::CALM,
    keys::NO_VERSION,
    keys::OTHERS_TO_CHECK,
    keys::TO_CHECK,
    keys::WILL_STOP,
    keys::NOT_CHECKED,
    keys::NODES,
    keys::API_SERVER,
    keys::KUBELETS,
    keys::ACCEPTED,
    keys::STEPS,
    keys::IN_VERSION,
    keys::TOO_OLD,
    keys::TOO_NEW,
    keys::UNKNOWN_VERSION,
    keys::NODES_FINE,
    keys::APIS_IN,
    keys::APIS_UNTIL,
    keys::BECOMES,
    keys::SINCE,
    keys::REMOVED_IN,
    keys::GONE_IN,
    keys::ALONE,
    keys::CLIENT,
    keys::CALLED,
    keys::COUNTER,
    keys::WRITTEN,
    keys::WRITTEN_MANY,
    keys::WRITTEN_BY,
    keys::TRACE,
    keys::KIND_LEAVES,
    keys::UNUSED,
    keys::UNUSED_SO_FAR,
    keys::NONE_SERVED,
    keys::OTHERS_NOT_SERVED,
    keys::NONE_LEAVES,
    keys::PAST_TABLE,
    keys::READING_CALLS,
    keys::RELEASES_UNREAD,
    keys::RELEASES_WHY,
    keys::READ_MANIFESTS,
    keys::READING_MANIFESTS,
    keys::NO_RELEASE,
    keys::MANIFESTS,
    keys::MANIFESTS_READ,
    keys::RELEASE,
    keys::NAMES_GONE,
    keys::NAMES_LEAVING,
    keys::RELEASES,
    keys::OTHER_RELEASES,
    keys::CLEAN,
    keys::MANIFESTS_FAILED,
    keys::MANIFESTS_LEFT,
    keys::DRAIN,
    keys::NEEDS,
    keys::BUDGET_NEVER,
    keys::BUDGET_WAITS,
    keys::BUDGET_FAILED,
    keys::BUDGET_UNREAD,
    keys::SEVERAL_BUDGETS,
    keys::NO_CONTROLLER,
    keys::NODE_VOLUME,
    keys::BUDGETS,
    keys::BUDGETS_FINE,
    keys::CONTROLLERS_FINE,
    keys::SINGLE_NAME,
    keys::SINGLE,
    keys::EMPTY_DIRS_NAME,
    keys::EMPTY_DIRS,
    keys::WEBHOOKS,
    keys::WEBHOOK_DOWN,
    keys::THE,
    keys::EVERYTHING,
    keys::WEBHOOK_COUNT,
    keys::WEBHOOKS_FINE,
    keys::NO_WEBHOOK,
    keys::WEBHOOKS_OUTSIDE,
    keys::GAP_VERSION,
    keys::GAP_NODES,
    keys::GAP_SERVED,
    keys::GAP_CALLS,
    keys::GAP_OBJECTS,
    keys::GAP_PODS,
    keys::GAP_BUDGETS,
    keys::GAP_WORKLOADS,
    keys::GAP_VOLUMES,
    keys::GAP_WEBHOOKS,
    keys::GAP_SERVICES,
    keys::GAP_RELEASES,
    keys::WHY_METRICS,
    keys::WHY_REFUSED,
    keys::WHY_NO_RIGHT,
    keys::WHY_TOO_MUCH,
    keys::WHY_TIMEOUT,
    keys::WHY_FAILED,
    keys::LIMITS,
    keys::LIMIT_CONTROLLERS,
    keys::LIMIT_HOST,
    keys::LIMIT_TABLE,
    keys::LIMIT_COUNTER,
    keys::MARKDOWN_TITLE,
    keys::MARKDOWN_READ,
    keys::MARKDOWN_CHECK,
    keys::SHORTCUT_TABS,
    keys::SHORTCUT_TARGET,
];

/// `text` in Markdown, on one line: nothing in it is markup.
pub fn markdown_text(text: &str) -> String {
    crate::chain_copy::escape_text(text)
}

/// `text` as code in Markdown, on one line.
pub fn markdown_code(text: &str) -> String {
    crate::chain_copy::code_span(text)
}
