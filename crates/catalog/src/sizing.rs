//! The texts of the page "Right-sizing" (M11 to M18 of `docs/behaviour.md`).

/// The keys, each with its English text.
pub mod keys {
    /// "Right-sizing".
    pub const TITLE: &str = "sizing.title";
    /// "Workloads on the page".
    pub const TABS: &str = "sizing.tabs";
    /// "All".
    pub const TAB_ALL: &str = "sizing.tab.all";
    /// "To raise": the workloads that may run short.
    pub const TAB_RAISE: &str = "sizing.tab.raise";
    /// "To lower": those that reserve more than they use.
    pub const TAB_LOWER: &str = "sizing.tab.lower";
    /// "7 days, read at {time}", after the name of the Prometheus.
    pub const READ_AT: &str = "sizing.read_at";
    /// "Reading 7 days…"
    pub const READING: &str = "sizing.reading";
    /// "Reading 7 days: {done} of {total}".
    pub const READING_GROUPS: &str = "sizing.reading_groups";
    /// "Read again".
    pub const REFRESH: &str = "sizing.refresh";
    /// "{cpu} and {memory}".
    pub const AMOUNTS: &str = "sizing.amounts";
    /// "{amounts} are reserved for nothing, and {count} workloads may run short" (counted).
    pub const LEDE_BOTH: &str = "sizing.lede.both";
    /// "{amounts} are reserved for nothing".
    pub const LEDE_SPARE: &str = "sizing.lede.spare";
    /// "{count} workloads may run short" (counted).
    pub const LEDE_RAISE: &str = "sizing.lede.raise";
    /// "What the workloads ask for follows what they use".
    pub const LEDE_NONE: &str = "sizing.lede.none";
    /// "No Deployment, StatefulSet or DaemonSet here".
    pub const LEDE_NOTHING: &str = "sizing.lede.nothing";
    /// "The Prometheus could not be read": there is no number at all.
    pub const LEDE_UNREAD: &str = "sizing.lede.unread";
    /// "That is {cpu} of the CPU and {memory} of the memory the Nodes offer."
    pub const SHARE_BOTH: &str = "sizing.share.both";
    /// "That is {cpu} of the CPU the Nodes offer."
    pub const SHARE_CPU: &str = "sizing.share.cpu";
    /// "That is {memory} of the memory the Nodes offer."
    pub const SHARE_MEMORY: &str = "sizing.share.memory";
    /// "Workload".
    pub const COL_WORKLOAD: &str = "sizing.col.workload";
    /// "Usual CPU / requested, per Pod".
    pub const COL_CPU: &str = "sizing.col.cpu";
    /// "Memory peak / requested, per Pod".
    pub const COL_MEMORY: &str = "sizing.col.memory";
    /// "Why".
    pub const COL_WHY: &str = "sizing.col.why";
    /// "Too much, all its Pods".
    pub const COL_SPARE: &str = "sizing.col.spare";
    /// "DaemonSet, one per Node".
    pub const PER_NODE: &str = "sizing.per_node";
    /// "none": no CPU is requested.
    pub const NONE_CPU: &str = "sizing.none.cpu";
    /// "none": no memory is requested.
    pub const NONE_MEMORY: &str = "sizing.none.memory";
    /// "Killed for lack of memory, {time}".
    pub const WHY_KILLED: &str = "sizing.why.killed";
    /// "Memory at {share} of its limit".
    pub const WHY_MEMORY_LIMIT: &str = "sizing.why.memory_limit";
    /// "Peak over the request".
    pub const WHY_MEMORY_OVER: &str = "sizing.why.memory_over";
    /// "No request": neither CPU nor memory.
    pub const WHY_NO_REQUEST: &str = "sizing.why.no_request";
    /// "No memory request".
    pub const WHY_NO_MEMORY: &str = "sizing.why.no_memory";
    /// "No CPU request".
    pub const WHY_NO_CPU: &str = "sizing.why.no_cpu";
    /// "CPU often at its limit".
    pub const WHY_CPU_LIMIT: &str = "sizing.why.cpu_limit";
    /// "CPU over the request".
    pub const WHY_CPU_OVER: &str = "sizing.why.cpu_over";
    /// "Nothing to change".
    pub const FOLD_FINE: &str = "sizing.fold.fine";
    /// "what they request follows what they use".
    pub const FOLD_FINE_TEXT: &str = "sizing.fold.fine_text";
    /// "Not measured enough".
    pub const FOLD_UNSEEN: &str = "sizing.fold.unseen";
    /// "less than 5 days seen out of 7, no value proposed".
    pub const FOLD_UNSEEN_TEXT: &str = "sizing.fold.unseen_text";
    /// "Followed by a VerticalPodAutoscaler".
    pub const FOLD_VERTICAL: &str = "sizing.fold.vertical";
    /// "it chooses their requests, or advises them".
    pub const FOLD_VERTICAL_TEXT: &str = "sizing.fold.vertical_text";
    /// "{count} days seen" (counted).
    pub const SEEN_DAYS: &str = "sizing.seen.days";
    /// "less than a day seen".
    pub const SEEN_LESS: &str = "sizing.seen.less";
    /// "never measured".
    pub const SEEN_NEVER: &str = "sizing.seen.never";
    /// "No workload read may run short."
    pub const NO_RAISE: &str = "sizing.no_raise";
    /// "No request to lower among the workloads read."
    pub const NO_LOWER: &str = "sizing.no_lower";
    /// "This needs the Prometheus of the cluster".
    pub const EMPTY_TITLE: &str = "sizing.empty.title";
    /// Why: a week of readings, which metrics-server does not keep.
    pub const EMPTY_NOTE: &str = "sizing.empty.note";
    /// "Choose the Prometheus…"
    pub const EMPTY_ACTION: &str = "sizing.empty.action";
    /// "Change the Prometheus ({service})": the tooltip of its name.
    pub const SOURCE_TITLE: &str = "sizing.source_title";
    /// "The page is not whole. "
    pub const INCOMPLETE: &str = "sizing.incomplete";
    /// "{message}. A value proposed could fight one of them."
    pub const GAP_SCALER: &str = "sizing.gap_scaler";
    /// "{count} more, not shown: pick a namespace." (counted).
    pub const MORE_ROWS: &str = "sizing.more_rows";
    /// "{name} could not work out these 7 days".
    pub const FAILED_QUERY: &str = "sizing.failed.query";
    /// "The answer of {name} is too large".
    pub const FAILED_LARGE: &str = "sizing.failed.large";
    /// "Retry".
    pub const RETRY: &str = "sizing.retry";
    /// "{count} workloads are not read yet." (counted).
    pub const UNREAD: &str = "sizing.unread";
    /// "Read the rest".
    pub const READ_MORE: &str = "sizing.read_more";
    /// "Container".
    pub const CONTAINER: &str = "sizing.container";
    /// "Used, 7 d".
    pub const USED: &str = "sizing.used";
    /// "Proposed".
    pub const PROPOSED: &str = "sizing.proposed";
    /// "unchanged".
    pub const SAME: &str = "sizing.same";
    /// "added to the Pod".
    pub const ADDED: &str = "sizing.added";
    /// "How much memory {container} really needs is not known".
    pub const NOTE_KILLED: &str = "sizing.note.killed";
    /// ": its limit cut it at {limit}. The value proposed is a first step, to look at again in a week."
    pub const NOTE_KILLED_LIMIT: &str = "sizing.note.killed_limit";
    /// ": it has no limit, so the Node itself ran short."
    pub const NOTE_KILLED_NODE: &str = "sizing.note.killed_node";
    /// "{name} targets {percent} of the {resource} requested."
    pub const NOTE_SCALER: &str = "sizing.note.scaler";
    /// " It will add Pods from {after} on, against {before} today. The value proposed allows for it."
    pub const NOTE_SCALER_MOVES: &str = "sizing.note.scaler_moves";
    /// " It adds Pods from {before} on."
    pub const NOTE_SCALER_STAYS: &str = "sizing.note.scaler_stays";
    /// " It cannot work today: a container has no request."
    pub const NOTE_SCALER_BLIND: &str = "sizing.note.scaler_blind";
    /// "{container} is not in this {kind}".
    pub const NOTE_ADDED: &str = "sizing.note.added";
    /// ": it is added as the Pods are created. Its request is set where it is configured."
    pub const NOTE_ADDED_TEXT: &str = "sizing.note.added_text";
    /// "These Pods will leave the class Guaranteed".
    pub const NOTE_CLASS: &str = "sizing.note.class";
    /// ": a Node short of memory will evict them sooner."
    pub const NOTE_CLASS_TEXT: &str = "sizing.note.class_text";
    /// "{seen} only, out of 7 days."
    pub const NOTE_PARTIAL: &str = "sizing.note.partial";
    /// "No value is proposed: it takes 5 days of readings out of 7."
    pub const NOTE_UNSEEN: &str = "sizing.note.unseen";
    /// "The Prometheus has no reading of these containers."
    pub const NOTE_NEVER: &str = "sizing.note.never";
    /// "{name} chooses the requests of this {kind}, or advises them: the app proposes none."
    pub const NOTE_VERTICAL: &str = "sizing.note.vertical";
    /// What the numbers are: "CPU: what its busiest Pod goes over 5% of the time only. Memory: its peak, and 20% more."
    pub const NOTE_RULE: &str = "sizing.note.rule";
    /// "Argo CD manages this {kind}: a sync can undo an edit made here. The YAML belongs in Git."
    pub const NOTE_ARGO: &str = "sizing.note.argo";
    /// "YAML to copy".
    pub const YAML: &str = "sizing.yaml";
    /// "Reading this {kind}…"
    pub const YAML_READING: &str = "sizing.yaml_reading";
    /// "Your account cannot read this {kind} (403): its YAML cannot be written."
    pub const YAML_FORBIDDEN: &str = "sizing.yaml_forbidden";
    /// "This {kind} does not exist any more."
    pub const YAML_GONE: &str = "sizing.yaml_gone";
    /// "This {kind} could not be read: fold and unfold its row to try again."
    pub const YAML_FAILED: &str = "sizing.yaml_failed";
    /// "Only containers added to the Pods change: this {kind} has nothing to edit."
    pub const YAML_ELSEWHERE: &str = "sizing.yaml_elsewhere";
    /// "Copy the YAML".
    pub const COPY: &str = "sizing.copy";
    /// "Edit…"
    pub const EDIT: &str = "sizing.edit";
    /// What is not on the page.
    pub const LIMIT_KINDS: &str = "sizing.limits.kinds";
    /// "A limit is never lowered: it reserves nothing."
    pub const LIMIT_LIMITS: &str = "sizing.limits.limits";
    /// "Tabs of Right-sizing".
    pub const SHORTCUT_TABS: &str = "sizing.shortcut.tabs";
    /// "Copy the YAML of the unfolded row".
    pub const SHORTCUT_COPY: &str = "sizing.shortcut.copy";
    /// "Read the 7 days again".
    pub const SHORTCUT_REFRESH: &str = "sizing.shortcut.refresh";
}

/// Every key of [`keys`] (counted keys without their suffix).
pub const ALL_KEYS: &[&str] = &[
    keys::TITLE,
    keys::TABS,
    keys::TAB_ALL,
    keys::TAB_RAISE,
    keys::TAB_LOWER,
    keys::READ_AT,
    keys::READING,
    keys::READING_GROUPS,
    keys::REFRESH,
    keys::AMOUNTS,
    keys::LEDE_BOTH,
    keys::LEDE_SPARE,
    keys::LEDE_RAISE,
    keys::LEDE_NONE,
    keys::LEDE_NOTHING,
    keys::LEDE_UNREAD,
    keys::SHARE_BOTH,
    keys::SHARE_CPU,
    keys::SHARE_MEMORY,
    keys::COL_WORKLOAD,
    keys::COL_CPU,
    keys::COL_MEMORY,
    keys::COL_WHY,
    keys::COL_SPARE,
    keys::PER_NODE,
    keys::NONE_CPU,
    keys::NONE_MEMORY,
    keys::WHY_KILLED,
    keys::WHY_MEMORY_LIMIT,
    keys::WHY_MEMORY_OVER,
    keys::WHY_NO_REQUEST,
    keys::WHY_NO_MEMORY,
    keys::WHY_NO_CPU,
    keys::WHY_CPU_LIMIT,
    keys::WHY_CPU_OVER,
    keys::FOLD_FINE,
    keys::FOLD_FINE_TEXT,
    keys::FOLD_UNSEEN,
    keys::FOLD_UNSEEN_TEXT,
    keys::FOLD_VERTICAL,
    keys::FOLD_VERTICAL_TEXT,
    keys::SEEN_DAYS,
    keys::SEEN_LESS,
    keys::SEEN_NEVER,
    keys::NO_RAISE,
    keys::NO_LOWER,
    keys::EMPTY_TITLE,
    keys::EMPTY_NOTE,
    keys::EMPTY_ACTION,
    keys::SOURCE_TITLE,
    keys::INCOMPLETE,
    keys::GAP_SCALER,
    keys::MORE_ROWS,
    keys::FAILED_QUERY,
    keys::FAILED_LARGE,
    keys::RETRY,
    keys::UNREAD,
    keys::READ_MORE,
    keys::CONTAINER,
    keys::USED,
    keys::PROPOSED,
    keys::SAME,
    keys::ADDED,
    keys::NOTE_KILLED,
    keys::NOTE_KILLED_LIMIT,
    keys::NOTE_KILLED_NODE,
    keys::NOTE_SCALER,
    keys::NOTE_SCALER_MOVES,
    keys::NOTE_SCALER_STAYS,
    keys::NOTE_SCALER_BLIND,
    keys::NOTE_ADDED,
    keys::NOTE_ADDED_TEXT,
    keys::NOTE_CLASS,
    keys::NOTE_CLASS_TEXT,
    keys::NOTE_PARTIAL,
    keys::NOTE_UNSEEN,
    keys::NOTE_NEVER,
    keys::NOTE_VERTICAL,
    keys::NOTE_RULE,
    keys::NOTE_ARGO,
    keys::YAML,
    keys::YAML_READING,
    keys::YAML_FORBIDDEN,
    keys::YAML_GONE,
    keys::YAML_FAILED,
    keys::YAML_ELSEWHERE,
    keys::COPY,
    keys::EDIT,
    keys::LIMIT_KINDS,
    keys::LIMIT_LIMITS,
    keys::SHORTCUT_TABS,
    keys::SHORTCUT_COPY,
    keys::SHORTCUT_REFRESH,
];
