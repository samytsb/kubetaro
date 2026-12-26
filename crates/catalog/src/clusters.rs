//! The texts of the page "All my clusters" (Z1 to Z12 of `docs/behaviour.md`).

/// The keys, each with its English text.
pub mod keys {
    // ---- the page ----
    /// "All my clusters".
    pub const TITLE: &str = "clusters.title";
    /// "Choose the clusters".
    pub const CHOOSE: &str = "clusters.choose";
    /// "Read them all".
    pub const READ_ALL: &str = "clusters.read_all";
    /// "Stop".
    pub const STOP: &str = "clusters.stop";
    /// "Nothing is read before your click".
    pub const WHEN_NEVER: &str = "clusters.when.never";
    /// "Read at {time}".
    pub const WHEN_AT: &str = "clusters.when.at";
    /// "Read between {from} and {to}".
    pub const WHEN_BETWEEN: &str = "clusters.when.between";
    /// "Clusters read: {done} of {total}".
    pub const WHEN_PROGRESS: &str = "clusters.when.progress";

    // ---- the sentence ----
    /// "{count} clusters" (counted).
    pub const CLUSTERS: &str = "clusters.clusters";
    /// "{count} critical problems on {clusters}" (counted).
    pub const LEDE_CRITICAL: &str = "clusters.lede.critical";
    /// "At least {text}".
    pub const LEDE_AT_LEAST: &str = "clusters.lede.at_least";
    /// "Nothing critical, {count} problems to look at on {clusters}" (counted).
    pub const LEDE_ATTENTION: &str = "clusters.lede.attention";
    /// "Nothing critical in what was read, {count} problems to look at on {clusters}" (counted).
    pub const LEDE_ATTENTION_PART: &str = "clusters.lede.attention_part";
    /// "Nothing to report on {clusters}".
    pub const LEDE_QUIET: &str = "clusters.lede.quiet";
    /// "No problem in what was read".
    pub const LEDE_QUIET_PART: &str = "clusters.lede.quiet_part";
    /// "{count} clusters have not been read yet" (counted).
    pub const LEDE_NEVER: &str = "clusters.lede.never";
    /// "No cluster could be read".
    pub const LEDE_NONE: &str = "clusters.lede.none";
    /// "Every reading is old".
    pub const LEDE_OLD: &str = "clusters.lede.old";
    /// "Reading in progress".
    pub const LEDE_READING: &str = "clusters.lede.reading";
    /// "{text}, reading in progress".
    pub const LEDE_STILL: &str = "clusters.lede.still";
    /// "“Read them all” connects to each one, reads it once, then closes the connection.".
    pub const SUB_READ_ALL: &str = "clusters.sub.read_all";
    /// "The open cluster is already up to date.".
    pub const SUB_LIVE: &str = "clusters.sub.live";
    /// "One connection at a time asks for your approval or your browser. The other clusters wait
    /// for their turn.".
    pub const SUB_ONE_AT_A_TIME: &str = "clusters.sub.one_at_a_time";
    /// "Each connection closes as soon as its cluster is read.".
    pub const SUB_CLOSED: &str = "clusters.sub.closed";
    /// "{count} clusters have nothing to report" (counted).
    pub const SUB_QUIET: &str = "clusters.sub.quiet";
    /// "{count} were read in part" (counted).
    pub const SUB_HALF: &str = "clusters.sub.half";
    /// "{count} could not be read" (counted).
    pub const SUB_FAILED: &str = "clusters.sub.failed";
    /// "{count} have not been read yet" (counted).
    pub const SUB_NEVER: &str = "clusters.sub.never";
    /// "{count} readings are more than 30 minutes old" (counted).
    pub const SUB_OLD: &str = "clusters.sub.old";
    /// "{first} and {last}".
    pub const AND: &str = "clusters.and";

    // ---- a cluster ----
    /// "{count} Nodes" (counted).
    pub const NODES: &str = "clusters.nodes";
    /// "{count} of {total} Nodes not ready" (counted).
    pub const NODES_BAD: &str = "clusters.nodes_bad";
    /// "Nodes not read".
    pub const NODES_UNKNOWN: &str = "clusters.nodes_unknown";
    /// "{count} critical" (counted).
    pub const CRITICAL: &str = "clusters.critical";
    /// "{count} to look at" (counted).
    pub const ATTENTION: &str = "clusters.attention";
    /// "and {count} others" (counted).
    pub const MORE: &str = "clusters.more";
    /// "Nothing to report".
    pub const QUIET: &str = "clusters.quiet";
    /// "No problem in what was read".
    pub const QUIET_PART: &str = "clusters.quiet_part";
    /// "Nothing could be read".
    pub const BLANK: &str = "clusters.blank";
    /// "Read in part.".
    pub const HALF: &str = "clusters.half";
    /// "{user} may not list: {parts}.".
    pub const GAP_FORBIDDEN: &str = "clusters.gap.forbidden";
    /// "Your account may not list: {parts}.".
    pub const GAP_FORBIDDEN_YOU: &str = "clusters.gap.forbidden_you";
    /// "Read in {namespaces} only: {parts}.".
    pub const GAP_WITHIN: &str = "clusters.gap.within";
    /// "No answer in time for: {parts}.".
    pub const GAP_TIMEOUT: &str = "clusters.gap.timeout";
    /// "Too many objects to read them all: {parts}.".
    pub const GAP_TOO_MUCH: &str = "clusters.gap.too_much";
    /// "Could not be read: {parts}.".
    pub const GAP_FAILED: &str = "clusters.gap.failed";
    /// "Not read yet".
    pub const NEVER: &str = "clusters.never";
    /// "Waits for its turn".
    pub const WAITING: &str = "clusters.waiting";
    /// "Waits for its turn: this cluster signs in with a plugin too".
    pub const WAITING_SIGN_IN: &str = "clusters.waiting_sign_in";
    /// "Waits for your approval to run {plugin}.".
    pub const ASKS: &str = "clusters.asks";
    /// "Reading in progress".
    pub const READING: &str = "clusters.reading";
    /// "Skip this cluster".
    pub const SKIP: &str = "clusters.skip";
    /// "Last reading at {time}: {text}".
    pub const LAST: &str = "clusters.last";
    /// "nothing to report".
    pub const LAST_QUIET: &str = "clusters.last_quiet";
    /// "no problem in what was read".
    pub const LAST_PART: &str = "clusters.last_part";
    /// "Live".
    pub const LIVE: &str = "clusters.live";
    /// "Read at {time}".
    pub const READ_AT: &str = "clusters.read_at";
    /// "Tried at {time}".
    pub const TRIED_AT: &str = "clusters.tried_at";
    /// "Read {count} min ago".
    pub const AGO_MINUTES: &str = "clusters.ago.minutes";
    /// "Read {count} h ago".
    pub const AGO_HOURS: &str = "clusters.ago.hours";
    /// "Read {count} d ago".
    pub const AGO_DAYS: &str = "clusters.ago.days";
    /// "This context is no longer in the kubeconfig.".
    pub const GONE: &str = "clusters.gone";
    /// "Open".
    pub const OPEN: &str = "clusters.open";
    /// "Open {cluster} on its problems".
    pub const OPEN_TITLE: &str = "clusters.open_title";
    /// "Open {cluster} on this problem".
    pub const OPEN_PROBLEM: &str = "clusters.open_problem";
    /// "Read".
    pub const READ: &str = "clusters.read";
    /// "Read again".
    pub const AGAIN: &str = "clusters.again";
    /// "Remove".
    pub const REMOVE: &str = "clusters.remove";
    /// "{count} other clusters wait for their turn to sign in." (counted).
    pub const APPROVAL_OTHERS: &str = "clusters.approval_others";

    // ---- the choice ----
    /// "Which clusters should be on this page?".
    pub const PICK_TITLE: &str = "clusters.pick.title";
    /// "Kubetaro connects to a cluster only when you ask it to read it. Choosing contacts
    /// nothing.".
    pub const PICK_TEXT: &str = "clusters.pick.text";
    /// "Filter the contexts".
    pub const PICK_FIND: &str = "clusters.pick.find";
    /// "Tick all".
    pub const PICK_ALL: &str = "clusters.pick.all";
    /// "Untick all".
    pub const PICK_NONE: &str = "clusters.pick.none";
    /// "No context has this name.".
    pub const PICK_NO_MATCH: &str = "clusters.pick.no_match";
    /// "There is no context in the kubeconfig.".
    pub const PICK_EMPTY: &str = "clusters.pick.empty";
    /// "Put {count} clusters on the page" (counted).
    pub const PICK_DONE: &str = "clusters.pick.done";
    /// "Empty the page".
    pub const PICK_CLEAR: &str = "clusters.pick.clear";
    /// "{count} contexts in the kubeconfig" (counted).
    pub const PICK_COUNT: &str = "clusters.pick.count";
    /// "their problems on one page".
    pub const WALL_HINT: &str = "clusters.wall.hint";
}

/// Every key of [`keys`].
pub const ALL_KEYS: &[&str] = &[
    keys::TITLE,
    keys::CHOOSE,
    keys::READ_ALL,
    keys::STOP,
    keys::WHEN_NEVER,
    keys::WHEN_AT,
    keys::WHEN_BETWEEN,
    keys::WHEN_PROGRESS,
    keys::CLUSTERS,
    keys::LEDE_CRITICAL,
    keys::LEDE_AT_LEAST,
    keys::LEDE_ATTENTION,
    keys::LEDE_ATTENTION_PART,
    keys::LEDE_QUIET,
    keys::LEDE_QUIET_PART,
    keys::LEDE_NEVER,
    keys::LEDE_NONE,
    keys::LEDE_OLD,
    keys::LEDE_READING,
    keys::LEDE_STILL,
    keys::SUB_READ_ALL,
    keys::SUB_LIVE,
    keys::SUB_ONE_AT_A_TIME,
    keys::SUB_CLOSED,
    keys::SUB_QUIET,
    keys::SUB_HALF,
    keys::SUB_FAILED,
    keys::SUB_NEVER,
    keys::SUB_OLD,
    keys::AND,
    keys::NODES,
    keys::NODES_BAD,
    keys::NODES_UNKNOWN,
    keys::CRITICAL,
    keys::ATTENTION,
    keys::MORE,
    keys::QUIET,
    keys::QUIET_PART,
    keys::BLANK,
    keys::HALF,
    keys::GAP_FORBIDDEN,
    keys::GAP_FORBIDDEN_YOU,
    keys::GAP_WITHIN,
    keys::GAP_TIMEOUT,
    keys::GAP_TOO_MUCH,
    keys::GAP_FAILED,
    keys::NEVER,
    keys::WAITING,
    keys::WAITING_SIGN_IN,
    keys::ASKS,
    keys::READING,
    keys::SKIP,
    keys::LAST,
    keys::LAST_QUIET,
    keys::LAST_PART,
    keys::LIVE,
    keys::READ_AT,
    keys::TRIED_AT,
    keys::AGO_MINUTES,
    keys::AGO_HOURS,
    keys::AGO_DAYS,
    keys::GONE,
    keys::OPEN,
    keys::OPEN_TITLE,
    keys::OPEN_PROBLEM,
    keys::READ,
    keys::AGAIN,
    keys::REMOVE,
    keys::APPROVAL_OTHERS,
    keys::PICK_TITLE,
    keys::PICK_TEXT,
    keys::PICK_FIND,
    keys::PICK_ALL,
    keys::PICK_NONE,
    keys::PICK_NO_MATCH,
    keys::PICK_EMPTY,
    keys::PICK_DONE,
    keys::PICK_CLEAR,
    keys::PICK_COUNT,
    keys::WALL_HINT,
];
