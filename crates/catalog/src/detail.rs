//! The strings of the detail drawer (Triage, frame A3) and of its Logs tab (frame A6):
//! the top of the drawer, the meta line of the header, the cause banner, the related
//! column, the properties, the latest events, the "⋯" menu, and the logs toolbar
//! (levels, runs, wrap, paused, the new-lines pill, the download).
//!
//! Their texts are in the locale files ([`crate::tables`]): a UI asks
//! [`crate::Catalog::text`] for these keys like for any other. Kubernetes words (kinds,
//! states such as `CrashLoopBackOff`) and the level words of a log line (`ERROR`,
//! `WARN`) never come from here: they are shown as the cluster or the app writes them.

/// Keys of the detail drawer and its Logs tab, so that the UI never spells a key by
/// hand.
pub mod keys {
    /// "Show the {list} of {namespace}": the title of the namespace in the eyebrow of the
    /// drawer.
    pub const CRUMB_NAMESPACE: &str = "detail.crumb.namespace";
    /// "Full width": the "⤢" button of the drawer (`z`).
    pub const DRAWER_WIDE: &str = "detail.drawer.wide";
    /// "Back beside the list": the "⤢" button of a wide drawer (`z`).
    pub const DRAWER_NARROW: &str = "detail.drawer.narrow";
    /// "Close details": the close button of the drawer (Escape).
    pub const DRAWER_CLOSE: &str = "detail.drawer.close";
    /// "Drag to resize the details": the left edge of the drawer.
    pub const DRAWER_RESIZE: &str = "detail.drawer.resize";
    /// "More actions": the "⋯" button of the drawer and of the "Why?".
    pub const MORE: &str = "detail.more";
    /// "Properties": the section of the fields of the object.
    pub const PROPERTIES: &str = "detail.properties";
    /// "Ready": the label of the readiness of a Certificate.
    pub const FIELD_READY: &str = "detail.field.ready";
    /// "Last sync": the label of the last sync of an object.
    pub const FIELD_LAST_SYNC: &str = "detail.field.last_sync";
    /// "Open {object}": the title of a linked object name (a raw message, Related).
    pub const LINK_TITLE: &str = "detail.link_title";
    /// "{kind} in {namespace}": the first item of the meta line.
    pub const META_IN: &str = "detail.meta.in";
    /// "Created {age} ago": the last item of the meta line.
    pub const META_CREATED: &str = "detail.meta.created";
    /// "{count} keys": the meta line of a Secret or a ConfigMap (counted).
    pub const META_KEYS: &str = "detail.meta.keys";
    /// "Related": the first section of the right column.
    pub const RELATED: &str = "detail.related";
    /// "No related objects known": an empty related section.
    pub const RELATED_NONE: &str = "detail.related_none";
    /// "{count} more": the last line of a long related list (counted).
    pub const RELATED_MORE: &str = "detail.related_more";
    /// "Sync": the section of the key fields of an ExternalSecret.
    pub const SYNC: &str = "detail.sync";
    /// "Latest events": the section of the three newest Events.
    pub const LATEST_EVENTS: &str = "detail.latest_events";
    /// "All {count}": the link to the Events tab.
    pub const ALL_EVENTS: &str = "detail.all_events";
    /// "See the chain": the link of the cause banner (`w`, the Why tab).
    pub const SEE_CHAIN: &str = "detail.see_chain";
    /// "this {kind}": the end of the chain line of the cause banner.
    pub const CHAIN_THIS: &str = "detail.chain_this";
    /// "this {kind}" before a vowel ("cet ExternalSecret" in French).
    pub const CHAIN_THIS_ELIDED: &str = "detail.chain_this_elided";
    /// "Failing": the accessible name of the red dot of the Why tab.
    pub const WHY_FAILING: &str = "detail.why_failing";
    /// "Copy name": an item of the "⋯" menu.
    pub const MENU_COPY_NAME: &str = "detail.menu.copy_name";

    /// "Pod": the accessible name of the Pod selector of the logs of a workload.
    pub const LOGS_POD: &str = "logs.pod";
    /// "All Pods ({count})": every Pod of the workload.
    pub const LOGS_ALL_PODS: &str = "logs.all_pods";
    /// "{read} of {total} Pods read, {limit} streams at most": the limit is reached.
    pub const LOGS_PODS_LIMIT: &str = "logs.pods_limit";
    /// "{count} new Pods": they joined the view (counted; `{pod}` names a single one).
    pub const LOGS_PODS_JOINED: &str = "logs.pods_joined";
    /// "{count} Pods gone, their lines stay" (counted; `{pod}` names a single one).
    pub const LOGS_PODS_LEFT: &str = "logs.pods_left";
    /// "{count} Pods haven't started yet" (counted).
    pub const LOGS_PODS_WAITING: &str = "logs.pods_waiting";
    /// "{count} Pods cut off": their stream was cut (counted).
    pub const LOGS_PODS_CUT: &str = "logs.pods_cut";
    /// "{count} Pods can't be read" (counted).
    pub const LOGS_PODS_UNREADABLE: &str = "logs.pods_unreadable";
    /// "Run": the accessible name of the Current / Previous run control.
    pub const LOGS_RUN: &str = "logs.run";
    /// "Current": the run of the container that runs now.
    pub const LOGS_CURRENT: &str = "logs.current";
    /// "No previous run: {container} has not restarted": why "Previous run" is off.
    pub const LOGS_NO_PREVIOUS: &str = "logs.no_previous";
    /// "Levels": the accessible name of the level control.
    pub const LOGS_LEVELS: &str = "logs.levels";
    /// "All": every line.
    pub const LOGS_LEVEL_ALL: &str = "logs.level.all";
    /// "Error": the lines of level error.
    pub const LOGS_LEVEL_ERROR: &str = "logs.level.error";
    /// "Warn": the lines of level warning.
    pub const LOGS_LEVEL_WARN: &str = "logs.level.warn";
    /// "Info": the lines of level info.
    pub const LOGS_LEVEL_INFO: &str = "logs.level.info";
    /// "{count} lines": the exact count of a level whose button shows it in short
    /// ("1.4k"), in its tooltip (counted).
    pub const LOGS_LEVEL_LINES: &str = "logs.level_lines";
    /// "Wrap": long lines wrap instead of scrolling sideways.
    pub const LOGS_WRAP: &str = "logs.wrap";
    /// "Paused": the state button of the stream.
    pub const LOGS_PAUSED: &str = "logs.paused";
    /// "{count} new lines · resume": the pill while the view does not follow (counted).
    pub const LOGS_NEW_LINES: &str = "logs.new_lines";
    /// "{position} / {count}": the place of the current match among the matches.
    pub const LOGS_MATCH_POSITION: &str = "logs.match_position";
    /// "Download the lines": the title of the download button.
    pub const LOGS_DOWNLOAD: &str = "logs.download";
    /// "No Downloads folder to save to": why the download button is off.
    pub const LOGS_DOWNLOAD_UNAVAILABLE: &str = "logs.download_unavailable";
    /// "Saved to {path}": the toast of a download.
    pub const LOGS_DOWNLOADED: &str = "logs.downloaded";
    /// "Could not save the lines: {reason}": the toast of a failed download.
    pub const LOGS_DOWNLOAD_FAILED: &str = "logs.download_failed";
    /// "Show in Finder": the button of the download toast.
    pub const LOGS_SHOW_IN_FINDER: &str = "logs.show_in_finder";

    /// "Errors only": a line of the shortcuts sheet (`⇧E` in the logs).
    pub const SHORTCUTS_ERRORS_ONLY: &str = "shortcuts.errors_only";
}

/// Every key of [`keys`] (counted keys without their `.one` / `.other` suffix).
pub const ALL_KEYS: &[&str] = &[
    keys::CRUMB_NAMESPACE,
    keys::DRAWER_WIDE,
    keys::DRAWER_NARROW,
    keys::DRAWER_CLOSE,
    keys::DRAWER_RESIZE,
    keys::MORE,
    keys::PROPERTIES,
    keys::FIELD_READY,
    keys::FIELD_LAST_SYNC,
    keys::LINK_TITLE,
    keys::META_IN,
    keys::META_CREATED,
    keys::META_KEYS,
    keys::RELATED,
    keys::RELATED_NONE,
    keys::RELATED_MORE,
    keys::SYNC,
    keys::LATEST_EVENTS,
    keys::ALL_EVENTS,
    keys::SEE_CHAIN,
    keys::CHAIN_THIS,
    keys::CHAIN_THIS_ELIDED,
    keys::WHY_FAILING,
    keys::MENU_COPY_NAME,
    keys::LOGS_POD,
    keys::LOGS_ALL_PODS,
    keys::LOGS_PODS_LIMIT,
    keys::LOGS_PODS_JOINED,
    keys::LOGS_PODS_LEFT,
    keys::LOGS_PODS_WAITING,
    keys::LOGS_PODS_CUT,
    keys::LOGS_PODS_UNREADABLE,
    keys::LOGS_RUN,
    keys::LOGS_CURRENT,
    keys::LOGS_NO_PREVIOUS,
    keys::LOGS_LEVELS,
    keys::LOGS_LEVEL_ALL,
    keys::LOGS_LEVEL_ERROR,
    keys::LOGS_LEVEL_WARN,
    keys::LOGS_LEVEL_INFO,
    keys::LOGS_LEVEL_LINES,
    keys::LOGS_WRAP,
    keys::LOGS_PAUSED,
    keys::LOGS_NEW_LINES,
    keys::LOGS_MATCH_POSITION,
    keys::LOGS_DOWNLOAD,
    keys::LOGS_DOWNLOAD_UNAVAILABLE,
    keys::LOGS_DOWNLOADED,
    keys::LOGS_DOWNLOAD_FAILED,
    keys::LOGS_SHOW_IN_FINDER,
    keys::SHORTCUTS_ERRORS_ONLY,
];
