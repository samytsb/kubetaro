//! The words of the Overview and of the frame: the headline, the charts, the light, the
//! folded sidebar, and what is said when a right or a limit leaves the Nodes incomplete
//! (`docs/behaviour.md`, O1 to O10).
//!
//! Their texts are in the locale files ([`crate::tables`]): a UI asks
//! [`crate::Catalog::text`] for these keys like for any other. Kinds and states stay in
//! English in every locale ("sans Node", "3 Pending"): the page shows them as the cluster
//! writes them. The names of the statuses, of the ranges and of the states of a Node are
//! those of [`crate::overview`]: they are not written twice.

/// Keys of the Overview and of the frame, so that the UI never spells a key by hand.
pub mod keys {
    // The frame.

    /// "Back to live": the button of the pill while a moment is pinned (O5).
    pub const BACK_TO_LIVE: &str = "room.back_to_live";
    /// "Fold the sidebar": the first button of the top bar, the sidebar open (O9).
    pub const FOLD: &str = "room.fold";
    /// "Switch to light mode": what the button does in the dark mode (O7).
    pub const LIGHT_TO_DAY: &str = "room.light_to_day";
    /// "Switch to dark mode": what the button does in the light mode (O7).
    pub const LIGHT_TO_NIGHT: &str = "room.light_to_night";
    /// "{name}: {count}": an entry of the folded sidebar with a plain count.
    pub const RAIL_COUNT: &str = "room.rail_count";
    /// "{name}: {count} failing": an entry of the folded sidebar with a red dot.
    pub const RAIL_FAILING: &str = "room.rail_failing";
    /// "{name}: {count} to watch": an entry of the folded sidebar with an amber dot.
    pub const RAIL_WATCH: &str = "room.rail_watch";
    /// "Skip to the content": the first stop of Tab in the window.
    pub const SKIP: &str = "room.skip";
    /// "State at {time}": the pill while the Overview shows a past moment (O5).
    pub const STATE_AT: &str = "room.state_at";
    /// "Unfold the sidebar": the first button of the top bar, the sidebar folded (O9).
    pub const UNFOLD: &str = "room.unfold";

    // The headline.

    /// "Checked at {time}": over the title when all is well.
    pub const CALM_AT: &str = "room.calm_at";
    /// "{pods} on {nodes} Nodes, none failing.": under the title when all is well. `pods` is a
    /// text of `table.pod_count`, here and below.
    pub const CALM_SUB: &str = "room.calm_sub";
    /// "{pods}, none failing.": the same, when the Nodes are not readable.
    pub const CALM_SUB_PODS: &str = "room.calm_sub_pods";
    /// "{pods} in {count} visible namespaces, none failing." (counted): the same, when the
    /// account reads some namespaces only.
    pub const CALM_SUB_SEEN: &str = "room.calm_sub_seen";
    /// "All is well": no open issue and no failing Pod.
    pub const CALM_TITLE: &str = "room.calm_title";
    /// "{count} failing Pods" (counted): a button of the headline, and its title before
    /// an issue names the failure.
    pub const FAILING_PODS: &str = "room.failing_pods";
    /// "The Nodes and the namespaces show only the Pods still failing now.": at a moment of
    /// the past, in the place of the buttons of the headline (O5).
    pub const ONLY_NOW: &str = "room.only_now";
    /// "{time} is before the history of this app.": a moment before the first period of
    /// the history (O5).
    pub const PAST_BEFORE: &str = "room.past_before";
    /// "Nothing was counted at {time}: app closed, or a list being read again.": a period
    /// without a count (O5).
    pub const PAST_CLOSED: &str = "room.past_closed";
    /// "See the Events": a button of the headline when all is well.
    pub const SEE_EVENTS: &str = "room.see_events";
    /// "See the Pods": a button of the headline when all is well.
    pub const SEE_PODS: &str = "room.see_pods";
    /// "Seen since {time}, {age}": over the title, when the start is only the first time
    /// the app saw it.
    pub const SEEN_SINCE: &str = "room.seen_since";
    /// "Since {time}, {age}": over the title.
    pub const SINCE: &str = "room.since";
    /// "Neither the Nodes nor the Pods could be read": the headline when neither could, never
    /// "All is well" (O1).
    pub const UNREAD: &str = "room.unread";
    /// "The cluster did not give its Pods: its state is not known.": under one of the two
    /// titles, when their list failed for another reason than a missing right.
    pub const UNREAD_FAILED: &str = "room.unread_failed";
    /// "The Pods could not be read": the headline when only the Pods could not, and what
    /// stands in the place of a chart of the Pods.
    pub const UNREAD_PODS: &str = "room.unread_pods";
    /// "Not allowed to list Pods: the state of this cluster is not known.": under one of the
    /// two titles, with the check to run.
    pub const UNREAD_WHY: &str = "room.unread_why";
    /// "Reading the cluster…": the headline until the first Pods are read.
    pub const WAITING: &str = "room.waiting";
    /// "Why?": the first button of the headline.
    pub const WHY: &str = "room.why";

    // The charts.

    /// "Not Running by namespace": the title of a chart.
    pub const BY_NAMESPACE: &str = "room.by_namespace";
    /// "Where they are": the title of a chart: the Nodes by zone.
    pub const CABINETS: &str = "room.cabinets";
    /// "Failing": a column of a chart shown as a table.
    pub const COL_FAILING: &str = "room.col_failing";
    /// "Time": a column of a chart shown as a table.
    pub const COL_TIME: &str = "room.col_time";
    /// "Zone": a column of a chart shown as a table.
    pub const COL_ZONE: &str = "room.col_zone";
    /// "{count} failed syncs" (counted): at the end of the lane of the syncs.
    pub const FAILED_SYNCS: &str = "room.failed_syncs";
    /// "Free room": the title of a chart: what no Pod has asked for.
    pub const FREE: &str = "room.free";
    /// "{value} cores free" (counted): a figure of the free room.
    pub const FREE_CPU: &str = "room.free_cpu";
    /// "{value} of memory free": a figure of the free room.
    pub const FREE_MEMORY: &str = "room.free_memory";
    /// "{value} Pod places free" (counted): a figure of the free room.
    pub const FREE_PODS: &str = "room.free_pods";
    /// "Nodes not ready or cordoned": a lane of the lead chart.
    pub const LANE_NODES: &str = "room.lane_nodes";
    /// "Restarts": a lane of the lead chart.
    pub const LANE_RESTARTS: &str = "room.lane_restarts";
    /// "ExternalSecret syncs": a lane of the lead chart.
    pub const LANE_SYNCS: &str = "room.lane_syncs";
    /// "Warning Events": a lane of the lead chart.
    pub const LANE_WARNINGS: &str = "room.lane_warnings";
    /// "Pods not Running": the title of the lead chart.
    pub const LEAD: &str = "room.lead";
    /// "{count} Pods ask for nothing" (counted): under the free room: those Pods are in
    /// no figure of it.
    pub const NO_REQUEST: &str = "room.no_request";
    /// Counted: "{count} of {total} Nodes ready", over the cabinets.
    pub const NODES_READY: &str = "room.nodes_ready";
    /// "No Pod waiting or failing": the namespaces chart without a row.
    pub const NONE_WAITING: &str = "room.none_waiting";
    /// "{count} Pods not Running" (counted): the number of the lead chart, in a sentence.
    pub const NOT_RUNNING: &str = "room.not_running";
    /// "now": the right end of the time axis.
    pub const NOW: &str = "room.now";
    /// "requested": the legend of the meters of the free room (requests, not use).
    pub const REQUESTED: &str = "room.requested";
    /// "used": the mark of what is used in the free room, and a column of its table.
    pub const USED: &str = "room.used";
    /// "{count} Services" (counted): the last line of the charts.
    pub const SERVICES: &str = "room.services";
    /// "{count} without endpoints" (counted): after the Services, on the last line.
    pub const SERVICES_WITHOUT: &str = "room.services_without";
    /// "since {time}": after a count of a whole period, never "last hour".
    pub const SINCE_BUCKET: &str = "room.since_bucket";
    /// "As a table": the button that shows a chart as a table (`T`).
    pub const TABLE: &str = "room.table";
    /// "Close the table": the same button, the table open.
    pub const TABLE_CLOSE: &str = "room.table_close";
    /// "{count} volume claims bound" (counted): the last line of the charts.
    pub const VOLUMES_BOUND: &str = "room.volumes_bound";
    /// "{count} waiting" (counted): after the bound claims, on the last line.
    pub const VOLUMES_PENDING: &str = "room.volumes_pending";

    // The list of the problems.

    /// Counted: the open issues, the title of the list at the right of the lead chart (O1).
    pub const PROBLEMS: &str = "room.problems";
    /// "See all {count} issues": under the first five.
    pub const SEE_PROBLEMS: &str = "room.see_problems";
    /// Counted: the issues that had begun at a moment of the past and are still open (O5).
    pub const STILL_OPEN: &str = "room.still_open";
    /// "Pods are failing, and no issue names the cause yet.": in the place of the list.
    pub const UNNAMED_FAILURES: &str = "room.unnamed_failures";
    /// "Ended in the last hour": over what the history holds, when nothing is open.
    pub const ENDED_HOUR: &str = "room.ended_hour";
    /// "Ended in the last 24 hours": the same over a day.
    pub const ENDED_DAY: &str = "room.ended_day";
    /// "Ended in the last 7 days": the same over a week.
    pub const ENDED_WEEK: &str = "room.ended_week";
    /// "No failure or wait that ended was counted in this period.": a Pod can still wait.
    pub const NONE_ENDED: &str = "room.none_ended";

    // Around a figure.

    /// ", and {count} waiting" (counted): after the title of the lead chart.
    pub const AND_WAITING: &str = "room.and_waiting";
    /// "nothing counted": over a hole of the charts.
    pub const APP_CLOSED: &str = "room.app_closed";
    /// "{value} cores" (counted): a figure of the free room.
    pub const CORES: &str = "room.cores";
    /// "Succeeded": a column of the lead chart as a table.
    pub const COL_SUCCEEDED: &str = "room.col_succeeded";
    /// Column of a table: the syncs of a period that failed.
    pub const COL_SYNCS_FAILED: &str = "room.col_syncs_failed";
    /// "Unavailable Nodes": what is left on them, a column of the free room as a table.
    pub const COL_CLOSED: &str = "room.col_closed";
    /// "{value} on unavailable Nodes": what is left there, that no Pod can take.
    pub const FREE_CLOSED: &str = "room.free_closed";
    /// "Total": a column of a chart shown as a table.
    pub const COL_TOTAL: &str = "room.col_total";
    /// "Unknown": a column of the lead chart as a table.
    pub const COL_UNKNOWN: &str = "room.col_unknown";
    /// "CPU": a line of the free room.
    pub const CPU: &str = "room.cpu";
    /// "free" (counted): after a figure of the free room.
    pub const FREE_WORD: &str = "room.free_word";
    /// "Memory": a line of the free room.
    pub const MEMORY: &str = "room.memory";
    /// "{count} namespaces" (counted): the title of the chart of a calm cluster.
    pub const NAMESPACES: &str = "room.namespaces";
    /// "none failing": the sign of a zone at a moment when nothing that fails now had
    /// started.
    pub const NONE_FAILING: &str = "room.none_failing";
    /// "{count} others" (counted): the namespaces that have no line of their own.
    pub const OTHER_NAMES: &str = "room.other_names";
    /// "{count} restarts" (counted): a period of a lane, in a sentence.
    pub const RESTARTS: &str = "room.restarts";
    /// "{count} Pods Running" (counted): the lead chart of a calm cluster, in a sentence.
    pub const RUNNING_PODS: &str = "room.running_pods";
    /// "{name}: {count} not Running": a namespace, in a sentence.
    pub const SAY_NAMESPACE: &str = "room.say_namespace";
    /// "{count} still" (counted): at a moment, what fails now and had started.
    pub const STILL: &str = "room.still";
    /// "{count} successful syncs" (counted): a period of a lane, in a sentence. Those that failed
    /// have [`FAILED_SYNCS`].
    pub const SYNCS: &str = "room.syncs";
    /// "{count} Nodes not ready or cordoned" (counted): a lane, in a sentence.
    pub const UNAVAILABLE_NODES: &str = "room.unavailable_nodes";
    /// "{count} Warning Events" (counted): a period of a lane, in a sentence.
    pub const WARNINGS: &str = "room.warnings";

    // Rights and limits.

    /// "This cluster has no Node.": in the place of the cabinets (O3).
    pub const NO_NODES: &str = "room.no_nodes";
    /// "Nodes not read ({reason}). Only the Nodes that run your Pods are shown.": the
    /// reading of the Nodes failed (O3).
    pub const NODES_FAILED: &str = "room.nodes_failed";
    /// "Offline: only the Nodes of the Pods in the cache are shown." (O3).
    pub const NODES_OFFLINE: &str = "room.nodes_offline";
    /// "Not allowed to list Nodes. Only the {count} Nodes that run your Pods are shown: zones,
    /// free room and empty Nodes are not known." (counted): the account may not list the
    /// Nodes (O3).
    pub const NODES_REFUSED: &str = "room.nodes_refused";
    /// "Not allowed to list Nodes, and no Pod is visible to you: there is no Node to show.":
    /// the same, with no Pod that names a Node (O3).
    pub const NODES_REFUSED_NONE: &str = "room.nodes_refused_none";
    /// "Only the Pods of {count} namespaces are visible to you: free places are not
    /// shown." (counted): the account reads some namespaces only (O3).
    pub const PODS_PARTIAL: &str = "room.pods_partial";
    /// "{count} Nodes: above {limit}, the cabinets are not drawn." (O3).
    pub const TOO_MANY: &str = "room.too_many";
    /// "Only the first {count} Nodes are read.": the limit of one reading (O3).
    pub const TRUNCATED: &str = "room.truncated";
    /// "{count} new Nodes, not placed yet" (counted): their zone is not read yet (O2).
    pub const UNPLACED: &str = "room.unplaced";

    // What is marked in the charts.

    /// "no zone": the name of a group of Nodes without a zone label.
    pub const NO_ZONE: &str = "room.no_zone";
    /// Counted: the Nodes of a zone, when nothing fails.
    pub const NODE_COUNT: &str = "room.node_count";
    /// Counted: at a moment of the past, the Pods of that time that still fail or wait.
    pub const STILL_NOT_RUNNING: &str = "room.still_not_running";
    /// Counted: what one line of the curve of a calm cluster stands for.
    pub const THREAD_UNIT: &str = "room.thread_unit";
    /// "{count} Pending": the Pods without a Node, counted in a chart.
    pub const PENDING_COUNT: &str = "room.pending_count";
    /// "Pinned. Escape releases it.": after a click on a mark (O4).
    pub const PINNED: &str = "room.pinned";
    /// "{time}: {count} not Running": the mark of the lead chart, read out.
    pub const SAY_MOMENT: &str = "room.say_moment";
    /// "{name}: {pods}, {failing} failing": a Node pointed at, read out.
    pub const SAY_NODE: &str = "room.say_node";
    /// "{name}: {nodes}, {failing}": a cabinet pointed at, read out, with the texts of
    /// [`NODE_COUNT`] and of [`FAILING_PODS`].
    pub const SAY_ZONE: &str = "room.say_zone";

    // The shortcuts sheet.

    /// "Fold or unfold the sidebar": `b` in the shortcuts sheet.
    pub const KEYS_FOLD: &str = "room.keys_fold";
    /// "Main issue": `w` in the shortcuts sheet.
    pub const KEYS_ISSUE: &str = "room.keys_issue";
    /// "Move the mark inside a chart": `h` `l` in the shortcuts sheet.
    pub const KEYS_MARKS: &str = "room.keys_marks";
    /// "Open what is marked": Enter in the shortcuts sheet.
    pub const KEYS_OPEN: &str = "room.keys_open";
    /// "Pin the mark": Space in the shortcuts sheet.
    pub const KEYS_PIN: &str = "room.keys_pin";
    /// "Release, step by step": Esc in the shortcuts sheet.
    pub const KEYS_RELEASE: &str = "room.keys_release";
    /// "Next or previous chart": `j` `k` in the shortcuts sheet.
    pub const KEYS_STOPS: &str = "room.keys_stops";
    /// "The chart as a table": `T` in the shortcuts sheet.
    pub const KEYS_TABLE: &str = "room.keys_table";
}

/// Every key of [`keys`] (counted keys without their `.one` / `.other` suffix).
pub const ALL_KEYS: &[&str] = &[
    keys::BACK_TO_LIVE,
    keys::FOLD,
    keys::LIGHT_TO_DAY,
    keys::LIGHT_TO_NIGHT,
    keys::RAIL_COUNT,
    keys::RAIL_FAILING,
    keys::RAIL_WATCH,
    keys::SKIP,
    keys::STATE_AT,
    keys::UNFOLD,
    keys::CALM_AT,
    keys::CALM_SUB,
    keys::CALM_SUB_PODS,
    keys::CALM_SUB_SEEN,
    keys::CALM_TITLE,
    keys::FAILING_PODS,
    keys::ONLY_NOW,
    keys::PAST_BEFORE,
    keys::PAST_CLOSED,
    keys::SEE_EVENTS,
    keys::SEE_PODS,
    keys::SEEN_SINCE,
    keys::SINCE,
    keys::UNREAD,
    keys::UNREAD_FAILED,
    keys::UNREAD_PODS,
    keys::UNREAD_WHY,
    keys::WAITING,
    keys::WHY,
    keys::BY_NAMESPACE,
    keys::CABINETS,
    keys::COL_FAILING,
    keys::COL_TIME,
    keys::COL_ZONE,
    keys::FAILED_SYNCS,
    keys::FREE,
    keys::FREE_CPU,
    keys::FREE_MEMORY,
    keys::FREE_PODS,
    keys::LANE_NODES,
    keys::LANE_RESTARTS,
    keys::LANE_SYNCS,
    keys::LANE_WARNINGS,
    keys::LEAD,
    keys::NO_REQUEST,
    keys::NODES_READY,
    keys::NONE_WAITING,
    keys::NOT_RUNNING,
    keys::NOW,
    keys::REQUESTED,
    keys::USED,
    keys::SERVICES,
    keys::SERVICES_WITHOUT,
    keys::SINCE_BUCKET,
    keys::TABLE,
    keys::TABLE_CLOSE,
    keys::VOLUMES_BOUND,
    keys::VOLUMES_PENDING,
    keys::PROBLEMS,
    keys::SEE_PROBLEMS,
    keys::STILL_OPEN,
    keys::UNNAMED_FAILURES,
    keys::ENDED_HOUR,
    keys::ENDED_DAY,
    keys::ENDED_WEEK,
    keys::NONE_ENDED,
    keys::AND_WAITING,
    keys::APP_CLOSED,
    keys::COL_CLOSED,
    keys::COL_SUCCEEDED,
    keys::COL_SYNCS_FAILED,
    keys::COL_TOTAL,
    keys::COL_UNKNOWN,
    keys::CORES,
    keys::FREE_CLOSED,
    keys::CPU,
    keys::FREE_WORD,
    keys::MEMORY,
    keys::NAMESPACES,
    keys::NONE_FAILING,
    keys::OTHER_NAMES,
    keys::RESTARTS,
    keys::RUNNING_PODS,
    keys::SAY_NAMESPACE,
    keys::STILL,
    keys::SYNCS,
    keys::UNAVAILABLE_NODES,
    keys::WARNINGS,
    keys::NO_NODES,
    keys::NODES_FAILED,
    keys::NODES_OFFLINE,
    keys::NODES_REFUSED,
    keys::NODES_REFUSED_NONE,
    keys::PODS_PARTIAL,
    keys::TOO_MANY,
    keys::TRUNCATED,
    keys::UNPLACED,
    keys::NO_ZONE,
    keys::NODE_COUNT,
    keys::STILL_NOT_RUNNING,
    keys::THREAD_UNIT,
    keys::PENDING_COUNT,
    keys::PINNED,
    keys::SAY_MOMENT,
    keys::SAY_NODE,
    keys::SAY_ZONE,
    keys::KEYS_FOLD,
    keys::KEYS_ISSUE,
    keys::KEYS_MARKS,
    keys::KEYS_OPEN,
    keys::KEYS_PIN,
    keys::KEYS_RELEASE,
    keys::KEYS_STOPS,
    keys::KEYS_TABLE,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, Locale};

    #[test]
    fn every_room_key_has_a_text_in_every_locale() {
        for locale in Locale::ALL {
            let catalog = Catalog::french_utc().with_locale(locale);
            for key in ALL_KEYS {
                let text = if crate::strings::is_counted(key) {
                    catalog.text_count(key, 2, &[])
                } else {
                    catalog.text(key)
                };
                assert!(!text.is_empty() && text != *key, "{locale} {key}");
            }
        }
    }

    /// The lane counts the syncs that went well, as their history does: "0 syncs" would say
    /// that none was tried.
    #[test]
    fn the_syncs_of_the_lane_have_the_words_of_the_history() {
        for locale in Locale::ALL {
            let catalog = Catalog::french_utc().with_locale(locale);
            for count in 0..3 {
                assert_eq!(
                    catalog.text_count(keys::SYNCS, count, &[]),
                    catalog.text_count(crate::keys::HISTORY_SYNCS, count, &[]),
                    "{locale}"
                );
            }
        }
    }

    #[test]
    fn a_count_and_its_words_agree() {
        let catalog = Catalog::french_utc();
        assert_eq!(
            catalog.text_count(keys::NOT_RUNNING, 1, &[]),
            "1 Pod hors Running"
        );
        assert_eq!(
            catalog.text_count(keys::NOT_RUNNING, 1_240, &[]),
            "1\u{a0}240 Pods hors Running"
        );
        // The no-break space before the colon comes from the catalog, not from fr.json.
        assert_eq!(
            catalog.text_with(keys::SAY_MOMENT, &[("time", "06:20"), ("count", "280")]),
            "06:20\u{a0}: 280 hors Running"
        );
    }
}
