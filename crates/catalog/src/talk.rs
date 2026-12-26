//! The texts of the page "Who can talk to whom" (E1 to E12 of `docs/behaviour.md`).

/// The keys, each with its English text.
pub mod keys {
    /// "Who can talk to whom".
    pub const TITLE: &str = "talk.title";
    /// "Questions about the NetworkPolicies".
    pub const TABS: &str = "talk.tabs";
    /// "Between two Pods".
    pub const TAB_BETWEEN: &str = "talk.tab.between";
    /// "Around a Pod".
    pub const TAB_AROUND: &str = "talk.tab.around";
    /// "From".
    pub const FROM: &str = "talk.from";
    /// "To".
    pub const TO: &str = "talk.to";
    /// "Port".
    pub const PORT: &str = "talk.port";
    /// "Pod or workload".
    pub const WHO: &str = "talk.who";
    /// "all".
    pub const ANY_PORT: &str = "talk.any_port";
    /// "every port".
    pub const ALL_PORTS: &str = "talk.all_ports";
    /// "Swap the two ends".
    pub const SWAP: &str = "talk.swap";
    /// "Reading the policies…"
    pub const READING: &str = "talk.reading";
    /// "Find a Pod or a workload".
    pub const FIND_END: &str = "talk.find.end";
    /// "Find a Pod, or type an IP address".
    pub const FIND_ADDRESS: &str = "talk.find.address";
    /// "Type a port: 8080, 53/UDP".
    pub const FIND_PORT: &str = "talk.find.port";
    /// "address outside the cluster".
    pub const OUTSIDE: &str = "talk.outside";
    /// "Choose two Pods or workloads to see what the NetworkPolicies let through".
    pub const START_BETWEEN: &str = "talk.start.between";
    /// "Choose a Pod or a workload to see who may come in, and where it may go".
    pub const START_AROUND: &str = "talk.start.around";
    /// "The NetworkPolicies let {from} reach {to}".
    pub const LEDE_ALL: &str = "talk.lede.all";
    /// "The NetworkPolicies let {from} reach {to} on {port}".
    pub const LEDE_ALL_PORT: &str = "talk.lede.all_port";
    /// "The NetworkPolicies do not let {from} reach {to}".
    pub const LEDE_NOTHING: &str = "talk.lede.nothing";
    /// "The NetworkPolicies do not let {from} reach {to} on {port}".
    pub const LEDE_NOTHING_PORT: &str = "talk.lede.nothing_port";
    /// "The app cannot tell whether the NetworkPolicies let {from} reach {to}".
    pub const LEDE_UNKNOWN: &str = "talk.lede.unknown";
    /// "The app cannot tell whether the NetworkPolicies let {from} reach {to} on {port}".
    pub const LEDE_UNKNOWN_PORT: &str = "talk.lede.unknown_port";
    /// "The NetworkPolicies let {from} reach {to}, on ports {ports} only" (counted).
    pub const LEDE_SOME: &str = "talk.lede.some";
    /// "The NetworkPolicies let {from} reach {to}, on some ports only".
    pub const LEDE_SOME_PORTS: &str = "talk.lede.some_ports";
    /// ", but other rules count too".
    pub const LEDE_OTHERS: &str = "talk.lede.others";
    /// ", for some requests only".
    pub const LEDE_FILTERS: &str = "talk.lede.filters";
    /// "{name} does not exist any more".
    pub const GONE: &str = "talk.gone";
    /// "{name} has ended: it has no network any more".
    pub const ENDED: &str = "talk.ended";
    /// "There is no Pod behind {name}".
    pub const NO_PODS: &str = "talk.no_pods";
    /// "{name} could not be read".
    pub const UNREAD: &str = "talk.unread";
    /// "One rule nearly fits: it asks for the label {wanted}, {who} has {found}".
    pub const NEAR_LABEL: &str = "talk.near.label";
    /// "One rule nearly fits: it asks for the label {wanted}, which {who} does not have".
    pub const NEAR_LABEL_NONE: &str = "talk.near.label_none";
    /// "One rule nearly fits: it asks for the namespace {wanted}, {who} is in {found}".
    pub const NEAR_NAMESPACE: &str = "talk.near.namespace";
    /// "One rule nearly fits: it asks for a namespace with the label {wanted}, the one of {who} has {found}".
    pub const NEAR_NAMESPACE_LABEL: &str = "talk.near.namespace_label";
    /// "One rule nearly fits: it asks for a namespace with the label {wanted}, which the one of {who} does not have".
    pub const NEAR_NAMESPACE_LABEL_NONE: &str = "talk.near.namespace_label_none";
    /// "One rule nearly fits: it opens {wanted}, not {found}".
    pub const NEAR_PORT: &str = "talk.near.port";
    /// "The answer is another one for {names}".
    pub const DIFFER: &str = "talk.differ";
    /// "No port is open on both sides".
    pub const NO_COMMON_PORT: &str = "talk.no_common_port";
    /// "Port {service} of the Service leads to port {pod} of its Pods: the policies only know the second one".
    pub const POD_PORT: &str = "talk.pod_port";
    /// "{count} Pods" (counted).
    pub const PODS: &str = "talk.pods";
    /// "It may go out".
    pub const GATE_OUT: &str = "talk.gate.out";
    /// "It may not go out".
    pub const GATE_OUT_NOT: &str = "talk.gate.out_not";
    /// "It may come in".
    pub const GATE_IN: &str = "talk.gate.in";
    /// "It may not come in".
    pub const GATE_IN_NOT: &str = "talk.gate.in_not";
    /// "Not sure".
    pub const GATE_UNSURE: &str = "talk.gate.unsure";
    /// "no policy limits what goes out".
    pub const GATE_OPEN_OUT: &str = "talk.gate.open_out";
    /// "no policy limits what comes in".
    pub const GATE_OPEN_IN: &str = "talk.gate.open_in";
    /// "by {policy}".
    pub const GATE_BY: &str = "talk.gate.by";
    /// "by {policy}, on {ports}".
    pub const GATE_BY_PORTS: &str = "talk.gate.by_ports";
    /// "{count} policies, no rule for it" (counted).
    pub const GATE_NO_RULE: &str = "talk.gate.no_rule";
    /// "refused by {policy}".
    pub const GATE_REFUSED: &str = "talk.gate.refused";
    /// "a Pod always reaches itself".
    pub const GATE_ITSELF: &str = "talk.gate.itself";
    /// "an address has no policy".
    pub const GATE_ADDRESS: &str = "talk.gate.address";
    /// "it is on the network of its Node".
    pub const GATE_HOST: &str = "talk.gate.host";
    /// "its own Node always passes".
    pub const GATE_ITS_NODE: &str = "talk.gate.its_node";
    /// "its policies could not be read".
    pub const GATE_UNREAD: &str = "talk.gate.unread";
    /// "{kind} can decide too".
    pub const GATE_OTHERS: &str = "talk.gate.others";
    /// "a rule may let it through".
    pub const GATE_MAYBE: &str = "talk.gate.maybe";
    /// "its Pods are not known".
    pub const GATE_NO_END: &str = "talk.gate.no_end";
    /// "What may come in to {name}".
    pub const SECTION_IN: &str = "talk.section.in";
    /// "Where {name} may go".
    pub const SECTION_OUT: &str = "talk.section.out";
    /// "Who may come in".
    pub const WHO_IN: &str = "talk.section.who_in";
    /// "Where it may go".
    pub const WHERE_OUT: &str = "talk.section.where_out";
    /// "One rule is enough to pass".
    pub const ONE_IS_ENOUGH: &str = "talk.one_is_enough";
    /// "One rule is enough to pass, unless another one refuses".
    pub const ONE_UNLESS_REFUSED: &str = "talk.one_unless_refused";
    /// "Everywhere: no NetworkPolicy selects these Pods for what goes out".
    pub const OPEN_OUT: &str = "talk.open.out";
    /// "Everything: no NetworkPolicy selects these Pods for what comes in".
    pub const OPEN_IN: &str = "talk.open.in";
    /// "A Pod always reaches itself, whatever the rules say".
    pub const OPEN_ITSELF: &str = "talk.open.itself";
    /// "The Node a Pod runs on always passes, whatever the rules say".
    pub const OPEN_ITS_NODE: &str = "talk.open.its_node";
    /// "These Pods are on the network of their Node: most network plugins then ignore the NetworkPolicies".
    pub const ON_NODE: &str = "talk.on_node";
    /// "The policies could not be read".
    pub const POLICIES_UNREAD: &str = "talk.policies_unread";
    /// "Always open, whatever the rules say: itself, and the Node it runs on (the probes of the kubelet)".
    pub const ALWAYS: &str = "talk.always";
    /// "{count} more rules are not shown" (counted).
    pub const MORE_RULES: &str = "talk.more_rules";
    /// "Nobody".
    pub const NOBODY: &str = "talk.peer.nobody";
    /// ": this policy has no rule".
    pub const NOBODY_TEXT: &str = "talk.peer.nobody_text";
    /// "Everybody, in the cluster and outside".
    pub const EVERYBODY: &str = "talk.peer.everybody";
    /// "Pods {labels} of the namespace {namespace}".
    pub const PODS_IN: &str = "talk.peer.pods_in";
    /// "Pods {labels} of the namespaces {namespace}".
    pub const PODS_IN_SOME: &str = "talk.peer.pods_in_some";
    /// "Pods {labels} of every namespace".
    pub const PODS_ANYWHERE: &str = "talk.peer.pods_anywhere";
    /// "Every Pod of the namespace {namespace}".
    pub const ALL_PODS_IN: &str = "talk.peer.all_pods_in";
    /// "Every Pod of the namespaces {namespace}".
    pub const ALL_PODS_IN_SOME: &str = "talk.peer.all_pods_in_some";
    /// "Every Pod of the cluster".
    pub const ALL_PODS: &str = "talk.peer.all_pods";
    /// "Addresses {cidr}".
    pub const BLOCK: &str = "talk.peer.block";
    /// "Addresses {cidr}, except {except}".
    pub const BLOCK_EXCEPT: &str = "talk.peer.block_except";
    /// "What Cilium calls {names}".
    pub const ENTITIES: &str = "talk.peer.entities";
    /// "The DNS names {names}".
    pub const NAMES: &str = "talk.peer.names";
    /// "The Pods behind the Services {names}".
    pub const SERVICES: &str = "talk.peer.services";
    /// "{names}, which the app does not read".
    pub const ELSEWHERE: &str = "talk.peer.elsewhere";
    /// "A rule the app cannot read".
    pub const UNREADABLE: &str = "talk.peer.unreadable";
    /// "Refuses: ".
    pub const REFUSES: &str = "talk.refuses";
    /// ", some requests only".
    pub const SOME_REQUESTS: &str = "talk.some_requests";
    /// "lets it through".
    pub const PASSES: &str = "talk.miss.passes";
    /// "refuses it".
    pub const REFUSED: &str = "talk.miss.refused";
    /// "not sure".
    pub const UNSURE: &str = "talk.miss.unsure";
    /// "{found} instead of {wanted}".
    pub const INSTEAD: &str = "talk.miss.instead";
    /// "without {wanted}".
    pub const WITHOUT: &str = "talk.miss.without";
    /// "another namespace".
    pub const OTHER_NAMESPACE: &str = "talk.miss.namespace";
    /// "other labels".
    pub const OTHER_LABELS: &str = "talk.miss.labels";
    /// "another port".
    pub const OTHER_PORT: &str = "talk.miss.port";
    /// "another address".
    pub const OTHER_ADDRESS: &str = "talk.miss.address";
    /// "addresses, not Pods".
    pub const NOT_PODS: &str = "talk.miss.not_pods";
    /// "Pods, not addresses".
    pub const NOT_ADDRESSES: &str = "talk.miss.not_addresses";
    /// "about something else".
    pub const SOMETHING_ELSE: &str = "talk.miss.something_else";
    /// "no Pod has these labels".
    pub const NOW_NO_LABELS: &str = "talk.now.no_labels";
    /// "no Pod for now".
    pub const NOW_NONE: &str = "talk.now.none";
    /// "outside the cluster".
    pub const NOW_OUTSIDE: &str = "talk.now.outside";
    /// "Pods not known".
    pub const NOW_UNKNOWN: &str = "talk.now.unknown";
    /// "The rule asks for".
    pub const ASKS: &str = "talk.asks";
    /// "{name} has".
    pub const HAS: &str = "talk.has";
    /// "Namespace".
    pub const WHAT_NAMESPACE: &str = "talk.what.namespace";
    /// "Namespace label".
    pub const WHAT_NAMESPACE_LABEL: &str = "talk.what.namespace_label";
    /// "Label".
    pub const WHAT_LABEL: &str = "talk.what.label";
    /// "Address".
    pub const WHAT_ADDRESS: &str = "talk.what.address";
    /// "What it is".
    pub const WHAT_PODS: &str = "talk.what.pods";
    /// "a Pod".
    pub const A_POD: &str = "talk.what.a_pod";
    /// "Port of {name}".
    pub const WHAT_PORT: &str = "talk.what.port";
    /// "For Cilium".
    pub const WHAT_ENTITY: &str = "talk.what.entity";
    /// "DNS name".
    pub const WHAT_NAME: &str = "talk.what.name";
    /// "Service".
    pub const WHAT_SERVICE: &str = "talk.what.service";
    /// "nothing".
    pub const FOUND_NOTHING: &str = "talk.found.nothing";
    /// "not known".
    pub const FOUND_UNKNOWN: &str = "talk.found.unknown";
    /// "fits".
    pub const FITS: &str = "talk.fits";
    /// "does not fit".
    pub const DOES_NOT_FIT: &str = "talk.does_not_fit";
    /// "The rule names no namespace: it only means the Pods of its own."
    pub const HINT_OWN_NAMESPACE: &str = "talk.hint.own_namespace";
    /// "This range holds the address of a Pod: some network plugins count it, others do not."
    pub const HINT_BLOCK_OF_PODS: &str = "talk.hint.block_of_pods";
    /// "The Service listens on {service}, its Pods on {pod}: the policies only look at the port of the Pod."
    pub const HINT_SERVICE_PORT: &str = "talk.hint.service_port";
    /// "The Pod does not declare this port. The policies do not need it to."
    pub const HINT_NOT_DECLARED: &str = "talk.hint.not_declared";
    /// "No port of the Pod has this name."
    pub const HINT_NO_SUCH_NAME: &str = "talk.hint.no_such_name";
    /// "This Pod is on the network of its Node: it may not count as a Pod."
    pub const HINT_HOST_NETWORK: &str = "talk.hint.host_network";
    /// "For Cilium, a range of addresses never means a Pod or a Node."
    pub const HINT_BLOCK_NOT_PODS: &str = "talk.hint.block_not_pods";
    /// "Cilium does not look at this label, unless it is set to."
    pub const HINT_IGNORED_LABEL: &str = "talk.hint.ignored_label";
    /// "The DNS is closed to {name}".
    pub const DNS_TITLE: &str = "talk.dns.title";
    /// "No rule lets it reach {server} on port 53. It cannot find the address of any Service by its name, not even of those that are open to it."
    pub const DNS_TEXT: &str = "talk.dns.text";
    /// "the DNS of the cluster".
    pub const DNS_SERVER: &str = "talk.dns.server";
    /// "{into}, and {out}".
    pub const AROUND_BOTH: &str = "talk.around.both";
    /// "Everything may come in to {name}".
    pub const AROUND_IN_ALL: &str = "talk.around.in_all";
    /// "Everything may come in to {name}, except what is refused".
    pub const AROUND_IN_BUT: &str = "talk.around.in_but";
    /// "{count} rules let others in to {name}" (counted).
    pub const AROUND_IN: &str = "talk.around.in";
    /// "Nothing may come in to {name}".
    pub const AROUND_IN_NOTHING: &str = "talk.around.in_nothing";
    /// "The app cannot tell what may come in to {name}".
    pub const AROUND_IN_UNKNOWN: &str = "talk.around.in_unknown";
    /// "it may go everywhere".
    pub const AROUND_OUT_ALL: &str = "talk.around.out_all";
    /// "it may go everywhere, except where it is refused".
    pub const AROUND_OUT_BUT: &str = "talk.around.out_but";
    /// "{count} let it out" (counted).
    pub const AROUND_OUT: &str = "talk.around.out";
    /// "{count} rules let it out" (counted).
    pub const AROUND_OUT_RULES: &str = "talk.around.out_rules";
    /// "it may go nowhere".
    pub const AROUND_OUT_NOTHING: &str = "talk.around.out_nothing";
    /// "the app cannot tell where it may go".
    pub const AROUND_OUT_UNKNOWN: &str = "talk.around.out_unknown";
    /// "All the rest is closed, both ways".
    pub const CLOSED_BOTH: &str = "talk.closed.both";
    /// "Nothing else may come in".
    pub const CLOSED_IN: &str = "talk.closed.in";
    /// "It may go nowhere else".
    pub const CLOSED_OUT: &str = "talk.closed.out";
    /// "{count} {kind} ({group}) of {namespace} can decide too. The app does not read these rules." (counted).
    pub const GAP_OTHERS: &str = "talk.gap.others";
    /// "{count} {kind} ({group}) of the whole cluster can decide too. The app does not read these rules." (counted).
    pub const GAP_OTHERS_CLUSTER: &str = "talk.gap.others_cluster";
    /// "The app does not know which other kinds of policies this cluster has: one of them could change the answer."
    pub const GAP_KINDS: &str = "talk.gap.kinds";
    /// "{verb} is denied on {resource} in {namespace}: the answer may be another one."
    pub const GAP_FORBIDDEN: &str = "talk.gap.forbidden";
    /// "{verb} is denied on {resource}: the answer may be another one."
    pub const GAP_FORBIDDEN_CLUSTER: &str = "talk.gap.forbidden_cluster";
    /// "{resource} could not be read ({code}): the answer may be another one."
    pub const GAP_FAILED: &str = "talk.gap.failed";
    /// "There are too many {resource}: only the first ones were read, the answer may be another one."
    pub const GAP_CUT: &str = "talk.gap.cut";
    /// "Not valid for Cilium, so without effect: {names}."
    pub const GAP_INVALID: &str = "talk.gap.invalid";
    /// "These rules may not be applied".
    pub const NOT_ENFORCED: &str = "talk.not_enforced";
    /// "{name} does not apply the NetworkPolicies: without another plugin that does, they close nothing."
    pub const NOT_ENFORCED_TEXT: &str = "talk.not_enforced_text";
    /// "The app reads the rules, it sends nothing between the Pods."
    pub const LIMIT_READS: &str = "talk.limit.reads";
    /// "The NetworkPolicies of Kubernetes are counted."
    pub const LIMIT_KUBERNETES: &str = "talk.limit.kubernetes";
    /// "The NetworkPolicies of Kubernetes and those of Cilium are counted, with the default settings of Cilium."
    pub const LIMIT_CILIUM: &str = "talk.limit.cilium";
    /// "{name} runs on this cluster: it applies them."
    pub const APPLIED: &str = "talk.applied";
    /// "{name} runs on this cluster: whether it applies them depends on its settings."
    pub const APPLIED_MAYBE: &str = "talk.applied_maybe";
    /// "The app sees no network plugin it knows here: without one that applies them, these rules close nothing."
    pub const APPLIED_UNSEEN: &str = "talk.applied_unseen";
    /// "See who may come in".
    pub const LINK_WHY: &str = "talk.link.why";
    /// "Who may talk to it".
    pub const LINK: &str = "talk.link";
    /// "Who may come in to {name}, and where it may go".
    pub const LINK_TITLE: &str = "talk.link.title";
    /// "Tabs of Who can talk to whom".
    pub const SHORTCUT_TABS: &str = "talk.shortcut.tabs";
    /// "Choose a Pod or a workload".
    pub const SHORTCUT_FIND: &str = "talk.shortcut.find";
    /// "Choose a port".
    pub const SHORTCUT_PORT: &str = "talk.shortcut.port";
    /// "Read the policies again".
    pub const SHORTCUT_REFRESH: &str = "talk.shortcut.refresh";
}

/// All of them.
pub const ALL_KEYS: &[&str] = &[
    keys::TITLE,
    keys::TABS,
    keys::TAB_BETWEEN,
    keys::TAB_AROUND,
    keys::FROM,
    keys::TO,
    keys::PORT,
    keys::WHO,
    keys::ANY_PORT,
    keys::ALL_PORTS,
    keys::SWAP,
    keys::READING,
    keys::FIND_END,
    keys::FIND_ADDRESS,
    keys::FIND_PORT,
    keys::OUTSIDE,
    keys::START_BETWEEN,
    keys::START_AROUND,
    keys::LEDE_ALL,
    keys::LEDE_ALL_PORT,
    keys::LEDE_NOTHING,
    keys::LEDE_NOTHING_PORT,
    keys::LEDE_UNKNOWN,
    keys::LEDE_UNKNOWN_PORT,
    keys::LEDE_SOME,
    keys::LEDE_SOME_PORTS,
    keys::LEDE_OTHERS,
    keys::LEDE_FILTERS,
    keys::GONE,
    keys::ENDED,
    keys::NO_PODS,
    keys::UNREAD,
    keys::NEAR_LABEL,
    keys::NEAR_LABEL_NONE,
    keys::NEAR_NAMESPACE,
    keys::NEAR_NAMESPACE_LABEL,
    keys::NEAR_NAMESPACE_LABEL_NONE,
    keys::NEAR_PORT,
    keys::DIFFER,
    keys::NO_COMMON_PORT,
    keys::POD_PORT,
    keys::PODS,
    keys::GATE_OUT,
    keys::GATE_OUT_NOT,
    keys::GATE_IN,
    keys::GATE_IN_NOT,
    keys::GATE_UNSURE,
    keys::GATE_OPEN_OUT,
    keys::GATE_OPEN_IN,
    keys::GATE_BY,
    keys::GATE_BY_PORTS,
    keys::GATE_NO_RULE,
    keys::GATE_REFUSED,
    keys::GATE_ITSELF,
    keys::GATE_ADDRESS,
    keys::GATE_HOST,
    keys::GATE_ITS_NODE,
    keys::GATE_UNREAD,
    keys::GATE_OTHERS,
    keys::GATE_MAYBE,
    keys::GATE_NO_END,
    keys::SECTION_IN,
    keys::SECTION_OUT,
    keys::WHO_IN,
    keys::WHERE_OUT,
    keys::ONE_IS_ENOUGH,
    keys::ONE_UNLESS_REFUSED,
    keys::OPEN_OUT,
    keys::OPEN_IN,
    keys::OPEN_ITSELF,
    keys::OPEN_ITS_NODE,
    keys::ON_NODE,
    keys::POLICIES_UNREAD,
    keys::ALWAYS,
    keys::MORE_RULES,
    keys::NOBODY,
    keys::NOBODY_TEXT,
    keys::EVERYBODY,
    keys::PODS_IN,
    keys::PODS_IN_SOME,
    keys::PODS_ANYWHERE,
    keys::ALL_PODS_IN,
    keys::ALL_PODS_IN_SOME,
    keys::ALL_PODS,
    keys::BLOCK,
    keys::BLOCK_EXCEPT,
    keys::ENTITIES,
    keys::NAMES,
    keys::SERVICES,
    keys::ELSEWHERE,
    keys::UNREADABLE,
    keys::REFUSES,
    keys::SOME_REQUESTS,
    keys::PASSES,
    keys::REFUSED,
    keys::UNSURE,
    keys::INSTEAD,
    keys::WITHOUT,
    keys::OTHER_NAMESPACE,
    keys::OTHER_LABELS,
    keys::OTHER_PORT,
    keys::OTHER_ADDRESS,
    keys::NOT_PODS,
    keys::NOT_ADDRESSES,
    keys::SOMETHING_ELSE,
    keys::NOW_NO_LABELS,
    keys::NOW_NONE,
    keys::NOW_OUTSIDE,
    keys::NOW_UNKNOWN,
    keys::ASKS,
    keys::HAS,
    keys::WHAT_NAMESPACE,
    keys::WHAT_NAMESPACE_LABEL,
    keys::WHAT_LABEL,
    keys::WHAT_ADDRESS,
    keys::WHAT_PODS,
    keys::A_POD,
    keys::WHAT_PORT,
    keys::WHAT_ENTITY,
    keys::WHAT_NAME,
    keys::WHAT_SERVICE,
    keys::FOUND_NOTHING,
    keys::FOUND_UNKNOWN,
    keys::FITS,
    keys::DOES_NOT_FIT,
    keys::HINT_OWN_NAMESPACE,
    keys::HINT_BLOCK_OF_PODS,
    keys::HINT_SERVICE_PORT,
    keys::HINT_NOT_DECLARED,
    keys::HINT_NO_SUCH_NAME,
    keys::HINT_HOST_NETWORK,
    keys::HINT_BLOCK_NOT_PODS,
    keys::HINT_IGNORED_LABEL,
    keys::DNS_TITLE,
    keys::DNS_TEXT,
    keys::DNS_SERVER,
    keys::AROUND_BOTH,
    keys::AROUND_IN_ALL,
    keys::AROUND_IN_BUT,
    keys::AROUND_IN,
    keys::AROUND_IN_NOTHING,
    keys::AROUND_IN_UNKNOWN,
    keys::AROUND_OUT_ALL,
    keys::AROUND_OUT_BUT,
    keys::AROUND_OUT,
    keys::AROUND_OUT_RULES,
    keys::AROUND_OUT_NOTHING,
    keys::AROUND_OUT_UNKNOWN,
    keys::CLOSED_BOTH,
    keys::CLOSED_IN,
    keys::CLOSED_OUT,
    keys::GAP_OTHERS,
    keys::GAP_OTHERS_CLUSTER,
    keys::GAP_KINDS,
    keys::GAP_FORBIDDEN,
    keys::GAP_FORBIDDEN_CLUSTER,
    keys::GAP_FAILED,
    keys::GAP_CUT,
    keys::GAP_INVALID,
    keys::NOT_ENFORCED,
    keys::NOT_ENFORCED_TEXT,
    keys::LIMIT_READS,
    keys::LIMIT_KUBERNETES,
    keys::LIMIT_CILIUM,
    keys::APPLIED,
    keys::APPLIED_MAYBE,
    keys::APPLIED_UNSEEN,
    keys::LINK_WHY,
    keys::LINK,
    keys::LINK_TITLE,
    keys::SHORTCUT_TABS,
    keys::SHORTCUT_FIND,
    keys::SHORTCUT_PORT,
    keys::SHORTCUT_REFRESH,
];
