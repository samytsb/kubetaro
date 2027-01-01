//! The texts of the page "Compare" (S1 to S10 of `docs/behaviour.md`).

/// The keys, each with its English text.
pub mod keys {
    // ---- the page ----
    /// "Compare".
    pub const TITLE: &str = "compare.title";
    /// "Show".
    pub const SHOW: &str = "compare.show";
    /// "Versions".
    pub const GROUP_VERSIONS: &str = "compare.group.versions";
    /// "Replicas".
    pub const GROUP_REPLICAS: &str = "compare.group.replicas";
    /// "CPU and memory".
    pub const GROUP_RESOURCES: &str = "compare.group.resources";
    /// "Configuration".
    pub const GROUP_CONFIGURATION: &str = "compare.group.configuration";
    /// "Volumes".
    pub const GROUP_VOLUMES: &str = "compare.group.volumes";
    /// "Network".
    pub const GROUP_NETWORK: &str = "compare.group.network";
    /// "Other fields".
    pub const GROUP_OTHER: &str = "compare.group.other";
    /// "Hide: {group}".
    pub const HIDE_GROUP: &str = "compare.hide_group";
    /// "Show: {group}".
    pub const SHOW_GROUP: &str = "compare.show_group";
    /// "Copy as Markdown".
    pub const COPY: &str = "compare.copy";
    /// "Read both sides again".
    pub const REFRESH: &str = "compare.refresh";
    /// "Reading both sides…".
    pub const READING: &str = "compare.reading";

    // ---- the two sides ----
    /// "Object".
    pub const COL_OBJECT: &str = "compare.col.object";
    /// "What differs".
    pub const COL_WHAT: &str = "compare.col.what";
    /// "Left side".
    pub const SIDE_LEFT: &str = "compare.side.left";
    /// "Right side".
    pub const SIDE_RIGHT: &str = "compare.side.right";
    /// "Choose".
    pub const SIDE_CHOOSE: &str = "compare.side.choose";
    /// "a namespace, or another cluster".
    pub const SIDE_CHOOSE_HINT: &str = "compare.side.choose_hint";
    /// "{namespace} · the open cluster".
    pub const SIDE_OPEN: &str = "compare.side.open";
    /// "not read yet".
    pub const SIDE_NOT_READ: &str = "compare.side.not_read";
    /// "{namespace} · being read".
    pub const SIDE_BEING_READ: &str = "compare.side.being_read";
    /// "{namespace} · read at {time}, connection closed".
    pub const SIDE_CLOSED: &str = "compare.side.closed";

    // ---- the choice of a side ----
    /// "Find a namespace".
    pub const FIND_LEFT: &str = "compare.find.left";
    /// "Find a namespace or a context".
    pub const FIND_RIGHT: &str = "compare.find.right";
    /// "Namespaces of {cluster}".
    pub const MENU_NAMESPACES: &str = "compare.menu.namespaces";
    /// "Another cluster".
    pub const MENU_CLUSTERS: &str = "compare.menu.clusters";
    /// "on the left".
    pub const MENU_LEFT: &str = "compare.menu.left";
    /// "on the right".
    pub const MENU_RIGHT: &str = "compare.menu.right";
    /// "Nothing has this name."
    pub const MENU_NONE: &str = "compare.menu.none";
    /// "Choosing another cluster contacts nothing: the page asks before it reads it."
    pub const MENU_FOOT: &str = "compare.menu.foot";
    /// "What should {namespace} be compared with?"
    pub const CHOOSE_TITLE: &str = "compare.choose.title";
    /// "Another namespace of {cluster}, or a namespace of another cluster of your kubeconfig. The
    /// page only reads."
    pub const CHOOSE_TEXT: &str = "compare.choose.text";

    // ---- another cluster, before it is read ----
    /// "Read {cluster} once?"
    pub const ASK_TITLE: &str = "compare.ask.title";
    /// "Kubetaro connects to it, reads this namespace, then closes the connection. {open} stays
    /// open next to it. Nothing that is read is kept on the disk."
    pub const ASK_TEXT: &str = "compare.ask.text";
    /// "Cluster".
    pub const ASK_CLUSTER: &str = "compare.ask.cluster";
    /// "Namespace".
    pub const ASK_NAMESPACE: &str = "compare.ask.namespace";
    /// "Access".
    pub const ASK_ACCESS: &str = "compare.ask.access";
    /// "The plugin {plugin} will run. You have not approved it yet for this context: Kubetaro will
    /// ask you first."
    pub const ASK_PLUGIN_NEW: &str = "compare.ask.plugin_new";
    /// "{open} is not connected: nothing was read. Try again once it is."
    pub const ASK_NOT_CONNECTED: &str = "compare.ask.not_connected";
    /// "The plugin {plugin} will run. Kubetaro never runs one that you have not approved."
    pub const ASK_PLUGIN_UNKNOWN: &str = "compare.ask.plugin_unknown";
    /// "The plugin {plugin} will run. You already approved it for this context."
    pub const ASK_PLUGIN_KNOWN: &str = "compare.ask.plugin_known";
    /// "With what the kubeconfig has for this context. No program will run."
    pub const ASK_DIRECT: &str = "compare.ask.direct";
    /// "Read and compare".
    pub const ASK_READ: &str = "compare.ask.read";
    /// "Reading {namespace} on {cluster}…".
    pub const READING_OTHER: &str = "compare.reading_other";
    /// "{cluster} has no namespace {namespace}."
    pub const NO_NAMESPACE: &str = "compare.no_namespace";
    /// "Nothing was compared."
    pub const NOTHING_COMPARED: &str = "compare.nothing_compared";

    // ---- the answer ----
    /// "{differ} and {lone}."
    pub const LEDE_BOTH: &str = "compare.lede.both";
    /// "{count} objects differ" (counted).
    pub const LEDE_DIFFER: &str = "compare.lede.differ";
    /// "{count} are on one side only" (counted).
    pub const LEDE_LONE: &str = "compare.lede.lone";
    /// "{count} objects are on one side only" (counted).
    pub const LEDE_LONE_ONLY: &str = "compare.lede.lone_only";
    /// "{count} are the same." (counted).
    pub const LEDE_SAME: &str = "compare.lede.same";
    /// "{count} objects read, the same on both sides." (counted).
    pub const LEDE_ALL_SAME: &str = "compare.lede.all_same";
    /// "Nothing to compare: neither side has any of the objects this page reads."
    pub const LEDE_EMPTY: &str = "compare.lede.empty";
    /// "A difference is not a mistake: the page shows both sides, without saying which one is
    /// right."
    pub const SUB: &str = "compare.sub";
    /// "Different".
    pub const SECTION_DIFFER: &str = "compare.section.differ";
    /// "On one side only".
    pub const SECTION_LONE: &str = "compare.section.lone";
    /// "and {count} others" (counted).
    pub const AND_OTHERS: &str = "compare.and_others";
    /// "{name} on the right".
    pub const NAME_ON_RIGHT: &str = "compare.name_on_right";
    /// "Helm release".
    pub const RELEASE: &str = "compare.release";
    /// "Helm releases".
    pub const RELEASES: &str = "compare.releases";
    /// "{count} lines differ" (counted).
    pub const LINES_DIFFER: &str = "compare.lines.differ";
    /// "{count} are the same" (counted).
    pub const LINES_SAME: &str = "compare.lines.same";
    /// "{count} hidden" (counted).
    pub const LINES_MASKED: &str = "compare.lines.masked";
    /// "{count} more not listed" (counted).
    pub const LINES_MORE: &str = "compare.lines.more";
    /// "Open in {place}".
    pub const OPEN_IN: &str = "compare.open_in";
    /// "{cluster} is not open".
    pub const NOT_OPEN: &str = "compare.not_open";
    /// "{count} objects differ only by what is hidden" (counted).
    pub const FOLD_MASKED: &str = "compare.fold.masked";
    /// "{count} objects are the same" (counted).
    pub const FOLD_SAME: &str = "compare.fold.same";
    /// "{count} more objects are not listed." (counted).
    pub const NOT_LISTED: &str = "compare.not_listed";

    // ---- what a side has ----
    /// "present".
    pub const PRESENT: &str = "compare.value.present";
    /// "present".
    pub const PRESENT_HER: &str = "compare.value.present_her";
    /// "absent".
    pub const ABSENT: &str = "compare.value.absent";
    /// "absent".
    pub const ABSENT_HER: &str = "compare.value.absent_her";
    /// "value not shown".
    pub const HIDDEN: &str = "compare.value.hidden";
    /// "no Secret named": a certificate the controller has of its own.
    pub const NO_SECRET: &str = "compare.value.no_secret";
    /// "different, not shown".
    pub const HIDDEN_OTHER: &str = "compare.value.hidden_other";
    /// "{min} to {max}".
    pub const RANGE: &str = "compare.value.range";

    // ---- what a line is about ----
    /// "Image".
    pub const FIELD_IMAGE: &str = "compare.field.image";
    /// "Chart".
    pub const FIELD_CHART: &str = "compare.field.chart";
    /// "Replicas".
    pub const FIELD_REPLICAS: &str = "compare.field.replicas";
    /// "CPU requested".
    pub const FIELD_CPU_REQUEST: &str = "compare.field.cpu_request";
    /// "Memory requested".
    pub const FIELD_MEMORY_REQUEST: &str = "compare.field.memory_request";
    /// "CPU limit".
    pub const FIELD_CPU_LIMIT: &str = "compare.field.cpu_limit";
    /// "Memory limit".
    pub const FIELD_MEMORY_LIMIT: &str = "compare.field.memory_limit";
    /// "Type".
    pub const FIELD_TYPE: &str = "compare.field.type";
    /// "Store".
    pub const FIELD_STORE: &str = "compare.field.store";
    /// "Remote key".
    pub const FIELD_REMOTE_KEY: &str = "compare.field.remote_key";
    /// "Variable".
    pub const FIELD_VARIABLE: &str = "compare.field.variable";
    /// "Variables from".
    pub const FIELD_VARIABLES_FROM: &str = "compare.field.variables_from";
    /// "Command".
    pub const FIELD_COMMAND: &str = "compare.field.command";
    /// "Arguments".
    pub const FIELD_ARGUMENTS: &str = "compare.field.arguments";
    /// "Key".
    pub const FIELD_KEY: &str = "compare.field.key";
    /// "Volume".
    pub const FIELD_VOLUME: &str = "compare.field.volume";
    /// "Volume size".
    pub const FIELD_VOLUME_SIZE: &str = "compare.field.volume_size";
    /// "Mount".
    pub const FIELD_MOUNT: &str = "compare.field.mount";
    /// "Hosts".
    pub const FIELD_HOSTS: &str = "compare.field.hosts";
    /// "Route".
    pub const FIELD_ROUTE: &str = "compare.field.route";
    /// "Certificates".
    pub const FIELD_CERTIFICATES: &str = "compare.field.certificates";
    /// "Class".
    pub const FIELD_CLASS: &str = "compare.field.class";
    /// "Port".
    pub const FIELD_PORT: &str = "compare.field.port";
    /// "Selector".
    pub const FIELD_SELECTOR: &str = "compare.field.selector";
    /// "Container".
    pub const FIELD_CONTAINER: &str = "compare.field.container";
    /// "In the list": `containers` or `initContainers`.
    pub const FIELD_CONTAINER_LIST: &str = "compare.field.container_list";
    /// "Schedule".
    pub const FIELD_SCHEDULE: &str = "compare.field.schedule";
    /// "Label".
    pub const FIELD_LABEL: &str = "compare.field.label";
    /// "Label of the Pods".
    pub const FIELD_POD_LABEL: &str = "compare.field.pod_label";
    /// "Annotation".
    pub const FIELD_ANNOTATION: &str = "compare.field.annotation";
    /// "Annotation of the Pods".
    pub const FIELD_POD_ANNOTATION: &str = "compare.field.pod_annotation";

    // ---- what was not read ----
    /// "{kinds}, not compared."
    pub const GAP_KINDS: &str = "compare.gap.kinds";
    /// "Helm releases, not compared."
    pub const GAP_RELEASES: &str = "compare.gap.releases";
    /// "Helm releases whose chart is not known: {names}."
    pub const GAP_UNKNOWN: &str = "compare.gap.unknown";
    /// "On at least one side, the objects that were read do not tell it: the page cannot say
    /// whether they are the same."
    pub const WHY_UNKNOWN: &str = "compare.why.unknown";
    /// "The names that point to them could not be checked: two different names may be one object."
    pub const WHY_NAMES: &str = "compare.why.names";
    /// "Other versions of ConfigMaps and Secrets made by Kustomize, which nothing read here uses,
    /// not compared."
    pub const GAP_ASIDE: &str = "compare.gap.aside";
    /// "{place}: {count}".
    pub const WHY_COUNT: &str = "compare.why.count";
    /// "HorizontalPodAutoscalers, not read: a number of replicas may be the one they chose."
    pub const GAP_AUTOSCALERS: &str = "compare.gap.autoscalers";
    /// "{place}: {user} is not allowed to list them."
    pub const WHY_REFUSED: &str = "compare.why.refused";
    /// "{place}: this account is not allowed to list them."
    pub const WHY_NO_RIGHT: &str = "compare.why.no_right";
    /// "{place}: there are more of them than the app reads."
    pub const WHY_TOO_MUCH: &str = "compare.why.too_much";
    /// "{place}: the answer did not come in time."
    pub const WHY_TIMEOUT: &str = "compare.why.timeout";
    /// "{place}: Kubetaro could not read them."
    pub const WHY_FAILED: &str = "compare.why.failed";

    // ---- what the page does not say ----
    /// "What this page does not say".
    pub const LIMITS: &str = "compare.limits";
    /// "Secrets are compared by name and type: their content was not read. For the variables, the
    /// arguments, the annotations and the ConfigMaps, the page says what differs without showing
    /// the values, which can hold a password."
    pub const LIMIT_VALUES: &str = "compare.limit.values";
    /// "Left aside, because a tool or the server writes them: the default values, the labels and
    /// annotations of Helm, Argo CD and kubectl, the checksums, the dates, the IP addresses."
    pub const LIMIT_NOISE: &str = "compare.limit.noise";

    // ---- the copy and the sheet of the shortcuts ----
    /// "{left} next to {right}".
    pub const MARKDOWN_SIDES: &str = "compare.markdown.sides";
    /// "Read on {datetime}".
    pub const MARKDOWN_READ: &str = "compare.markdown.read";
    /// "Tried on {datetime}": nothing could be read then.
    pub const MARKDOWN_TRIED: &str = "compare.markdown.tried";
    /// "Left out of this copy: {groups}."
    pub const MARKDOWN_MASKED: &str = "compare.markdown.masked";
    /// "Choose a side".
    pub const SHORTCUT_SIDES: &str = "compare.shortcut.sides";
}

/// Every key of this module (the coverage and the locale tests check it).
pub const ALL_KEYS: &[&str] = &[
    keys::TITLE,
    keys::SHOW,
    keys::GROUP_VERSIONS,
    keys::GROUP_REPLICAS,
    keys::GROUP_RESOURCES,
    keys::GROUP_CONFIGURATION,
    keys::GROUP_VOLUMES,
    keys::GROUP_NETWORK,
    keys::GROUP_OTHER,
    keys::HIDE_GROUP,
    keys::SHOW_GROUP,
    keys::COPY,
    keys::REFRESH,
    keys::READING,
    keys::COL_OBJECT,
    keys::COL_WHAT,
    keys::SIDE_LEFT,
    keys::SIDE_RIGHT,
    keys::SIDE_CHOOSE,
    keys::SIDE_CHOOSE_HINT,
    keys::SIDE_OPEN,
    keys::SIDE_NOT_READ,
    keys::SIDE_BEING_READ,
    keys::SIDE_CLOSED,
    keys::FIND_LEFT,
    keys::FIND_RIGHT,
    keys::MENU_NAMESPACES,
    keys::MENU_CLUSTERS,
    keys::MENU_LEFT,
    keys::MENU_RIGHT,
    keys::MENU_NONE,
    keys::MENU_FOOT,
    keys::CHOOSE_TITLE,
    keys::CHOOSE_TEXT,
    keys::ASK_TITLE,
    keys::ASK_TEXT,
    keys::ASK_CLUSTER,
    keys::ASK_NAMESPACE,
    keys::ASK_ACCESS,
    keys::ASK_NOT_CONNECTED,
    keys::ASK_PLUGIN_UNKNOWN,
    keys::ASK_PLUGIN_NEW,
    keys::ASK_PLUGIN_KNOWN,
    keys::ASK_DIRECT,
    keys::ASK_READ,
    keys::READING_OTHER,
    keys::NO_NAMESPACE,
    keys::NOTHING_COMPARED,
    keys::LEDE_BOTH,
    keys::LEDE_DIFFER,
    keys::LEDE_LONE,
    keys::LEDE_LONE_ONLY,
    keys::LEDE_SAME,
    keys::LEDE_ALL_SAME,
    keys::LEDE_EMPTY,
    keys::SUB,
    keys::SECTION_DIFFER,
    keys::SECTION_LONE,
    keys::AND_OTHERS,
    keys::NAME_ON_RIGHT,
    keys::RELEASE,
    keys::RELEASES,
    keys::LINES_DIFFER,
    keys::LINES_SAME,
    keys::LINES_MASKED,
    keys::LINES_MORE,
    keys::OPEN_IN,
    keys::NOT_OPEN,
    keys::FOLD_MASKED,
    keys::FOLD_SAME,
    keys::NOT_LISTED,
    keys::PRESENT,
    keys::PRESENT_HER,
    keys::ABSENT,
    keys::ABSENT_HER,
    keys::HIDDEN,
    keys::NO_SECRET,
    keys::HIDDEN_OTHER,
    keys::RANGE,
    keys::FIELD_IMAGE,
    keys::FIELD_CHART,
    keys::FIELD_REPLICAS,
    keys::FIELD_CPU_REQUEST,
    keys::FIELD_MEMORY_REQUEST,
    keys::FIELD_CPU_LIMIT,
    keys::FIELD_MEMORY_LIMIT,
    keys::FIELD_TYPE,
    keys::FIELD_STORE,
    keys::FIELD_REMOTE_KEY,
    keys::FIELD_VARIABLE,
    keys::FIELD_VARIABLES_FROM,
    keys::FIELD_COMMAND,
    keys::FIELD_ARGUMENTS,
    keys::FIELD_KEY,
    keys::FIELD_VOLUME,
    keys::FIELD_VOLUME_SIZE,
    keys::FIELD_MOUNT,
    keys::FIELD_HOSTS,
    keys::FIELD_ROUTE,
    keys::FIELD_CERTIFICATES,
    keys::FIELD_CLASS,
    keys::FIELD_PORT,
    keys::FIELD_SELECTOR,
    keys::FIELD_CONTAINER,
    keys::FIELD_CONTAINER_LIST,
    keys::FIELD_SCHEDULE,
    keys::FIELD_LABEL,
    keys::FIELD_POD_LABEL,
    keys::FIELD_ANNOTATION,
    keys::FIELD_POD_ANNOTATION,
    keys::GAP_KINDS,
    keys::GAP_RELEASES,
    keys::GAP_UNKNOWN,
    keys::WHY_UNKNOWN,
    keys::WHY_NAMES,
    keys::GAP_ASIDE,
    keys::WHY_COUNT,
    keys::GAP_AUTOSCALERS,
    keys::WHY_REFUSED,
    keys::WHY_NO_RIGHT,
    keys::WHY_TOO_MUCH,
    keys::WHY_TIMEOUT,
    keys::WHY_FAILED,
    keys::LIMITS,
    keys::LIMIT_VALUES,
    keys::LIMIT_NOISE,
    keys::MARKDOWN_SIDES,
    keys::MARKDOWN_READ,
    keys::MARKDOWN_TRIED,
    keys::MARKDOWN_MASKED,
    keys::SHORTCUT_SIDES,
];
