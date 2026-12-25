//! The strings of a change of a Helm release, its upgrade and its roll back: the editor of the
//! values and of the chart, what changes, the popup, how it runs and how it ended, and why it
//! cannot.

/// Keys of these screens, so that the UI never spells a key by hand.
pub mod keys {
    /// "Upgrade…".
    pub const UPGRADE: &str = "release_change.upgrade";
    /// "To upgrade this release or roll it back, install helm on this computer."
    pub const NO_HELM: &str = "release_change.no_helm";
    /// "Prepare revision {revision}".
    pub const EDIT_TITLE: &str = "release_change.edit.title";
    /// "Nothing is sent to the cluster before you confirm."
    pub const EDIT_NOTE: &str = "release_change.edit.note";
    /// "Reading the release…".
    pub const READING: &str = "release_change.reading";
    /// "See what changes".
    pub const CHECK: &str = "release_change.check";
    /// "Simulating with helm…".
    pub const CHECKING: &str = "release_change.checking";
    /// "Last check…".
    pub const SENDING: &str = "release_change.sending";
    /// "Values".
    pub const VALUES: &str = "release_change.values";
    /// "they replace all those of revision {revision}".
    pub const VALUES_NOTE: &str = "release_change.values.note";
    /// "{count} lines changed" (counted).
    pub const VALUES_LINES: &str = "release_change.values.lines";
    /// "Restore".
    pub const VALUES_RESTORE: &str = "release_change.values.restore";
    /// "No value changes".
    pub const VALUES_NONE: &str = "release_change.values.none";
    /// "Keep {chart} {version}".
    pub const CHART_KEPT: &str = "release_change.chart.kept";
    /// "The same chart, with your new values".
    pub const CHART_KEPT_NOTE: &str = "release_change.chart.kept_note";
    /// "Not possible: this chart depends on {names}, and Helm does not keep them in the
    /// release. Take {version} from a repository."
    pub const CHART_DEPENDS: &str = "release_change.chart.depends";
    /// "Not possible: the release does not hold this chart whole. Take {version} from a
    /// repository."
    pub const CHART_UNREADABLE: &str = "release_change.chart.unreadable";
    /// "Another version".
    pub const CHART_REPOSITORY: &str = "release_change.chart.repository";
    /// "In the repositories helm already knows".
    pub const CHART_REPOSITORY_NOTE: &str = "release_change.chart.repository_note";
    /// "An address".
    pub const CHART_ADDRESS: &str = "release_change.chart.address";
    /// "oci:// or the URL of a repository".
    pub const CHART_ADDRESS_NOTE: &str = "release_change.chart.address_note";
    /// "A file of this computer".
    pub const CHART_LOCAL: &str = "release_change.chart.local";
    /// "A folder or a .tgz".
    pub const CHART_LOCAL_NOTE: &str = "release_change.chart.local_note";
    /// "Reading the versions…".
    pub const VERSIONS_READING: &str = "release_change.versions.reading";
    /// "No repository helm knows has {chart}".
    pub const VERSIONS_NONE: &str = "release_change.versions.none";
    /// "latest".
    pub const VERSIONS_LATEST: &str = "release_change.versions.latest";
    /// "in place".
    pub const VERSIONS_CURRENT: &str = "release_change.versions.current";
    /// "app {version}".
    pub const VERSIONS_APP: &str = "release_change.versions.app";
    /// "List helm keeps on this computer."
    pub const VERSIONS_INDEX: &str = "release_change.versions.index";
    /// "Update".
    pub const VERSIONS_UPDATE: &str = "release_change.versions.update";
    /// "Address".
    pub const ADDRESS_REFERENCE: &str = "release_change.address.reference";
    /// "Version".
    pub const ADDRESS_VERSION: &str = "release_change.address.version";
    /// "Choose a folder…".
    pub const LOCAL_FOLDER: &str = "release_change.local.folder";
    /// "Choose a .tgz…".
    pub const LOCAL_ARCHIVE: &str = "release_change.local.archive";
    /// "What changes with revision {revision}".
    pub const REVIEW_TITLE: &str = "release_change.review.title";
    /// "Computed by helm without changing anything in the cluster."
    pub const REVIEW_NOTE: &str = "release_change.review.note";
    /// "Edit".
    pub const REVIEW_BACK: &str = "release_change.review.back";
    /// "No object changes".
    pub const OBJECTS_NONE: &str = "release_change.objects.none";
    /// "{count} changed" (counted).
    pub const OBJECTS_CHANGED: &str = "release_change.objects.changed";
    /// "{count} added" (counted).
    pub const OBJECTS_ADDED: &str = "release_change.objects.added";
    /// "{count} deleted" (counted).
    pub const OBJECTS_REMOVED: &str = "release_change.objects.removed";
    /// "{count} other objects do not change." (counted).
    pub const OBJECTS_SAME: &str = "release_change.objects.same";
    /// "changed".
    pub const OBJECT_CHANGED: &str = "release_change.object.changed";
    /// "added".
    pub const OBJECT_ADDED: &str = "release_change.object.added";
    /// "deleted".
    pub const OBJECT_REMOVED: &str = "release_change.object.removed";
    /// "{count} fields" (counted).
    pub const FIELDS: &str = "release_change.fields";
    /// "{count} masked values" (counted).
    pub const FIELDS_MASKED: &str = "release_change.fields.masked";
    /// "different text".
    pub const FIELDS_UNREAD: &str = "release_change.fields.unread";
    /// "Version".
    pub const CHART_VERSION: &str = "release_change.chart.version";
    /// "Application".
    pub const CHART_APPLICATION: &str = "release_change.chart.application";
    /// "Run by the chart".
    pub const HOOKS: &str = "release_change.hooks";
    /// "before the upgrade".
    pub const HOOKS_BEFORE_UPGRADE: &str = "release_change.hooks.before_upgrade";
    /// "after the upgrade".
    pub const HOOKS_AFTER_UPGRADE: &str = "release_change.hooks.after_upgrade";
    /// "before the roll back".
    pub const HOOKS_BEFORE_ROLLBACK: &str = "release_change.hooks.before_rollback";
    /// "after the roll back".
    pub const HOOKS_AFTER_ROLLBACK: &str = "release_change.hooks.after_rollback";
    /// "Flux deploys this release: it will put its own version back. Make the change in Git
    /// instead."
    pub const FLUX: &str = "release_change.flux";
    /// "Roll back to revision {revision}".
    pub const ROLLBACK_TITLE: &str = "release_change.rollback.title";
    /// "Helm puts the chart, the values and the objects of that revision back, as revision
    /// {revision}."
    pub const ROLLBACK_NOTE: &str = "release_change.rollback.note";
    /// "Roll back to revision {revision}…".
    pub const ROLLBACK_ASK: &str = "release_change.rollback.ask";
    /// "To which revision?"
    pub const ROLLBACK_WHICH: &str = "release_change.rollback.which";
    /// "Comparing the two revisions…".
    pub const ROLLBACK_COMPARING: &str = "release_change.rollback.comparing";
    /// "This release has no older revision to go back to."
    pub const ROLLBACK_ONLY: &str = "release_change.rollback.only";
    /// "Upgrade release {name}".
    pub const POPUP_UPGRADE: &str = "release_change.popup.upgrade";
    /// "Roll release {name} back to revision {revision}".
    pub const POPUP_ROLLBACK: &str = "release_change.popup.rollback";
    /// "Before, the chart runs: {names}."
    pub const POPUP_BEFORE: &str = "release_change.popup.before";
    /// "After, the chart runs: {names}."
    pub const POPUP_AFTER: &str = "release_change.popup.after";
    /// "Go back to revision {revision} if the upgrade fails".
    pub const POPUP_REVERT: &str = "release_change.popup.revert";
    /// "Upgrade".
    pub const POPUP_SUBMIT_UPGRADE: &str = "release_change.popup.submit_upgrade";
    /// "Roll back".
    pub const POPUP_SUBMIT_ROLLBACK: &str = "release_change.popup.submit_rollback";
    /// "Upgrade to revision {revision}".
    pub const RUN_UPGRADE: &str = "release_change.run.upgrade";
    /// "Roll back to revision {to}".
    pub const RUN_ROLLBACK: &str = "release_change.run.rollback";
    /// "Running for {time}. You can leave this page: a message will say how it ends."
    pub const RUN_NOTE: &str = "release_change.run.note";
    /// "Stop…".
    pub const RUN_STOP: &str = "release_change.run.stop";
    /// "Helm will mark revision {revision} as failed. The objects it already changed stay
    /// changed."
    pub const RUN_STOP_NOTE: &str = "release_change.run.stop_note";
    /// "Stop".
    pub const RUN_STOP_YES: &str = "release_change.run.stop_yes";
    /// "Let it run".
    pub const RUN_STOP_NO: &str = "release_change.run.stop_no";
    /// "Stopping: helm is finishing…".
    pub const RUN_STOPPING: &str = "release_change.run.stopping";
    /// "The upgrade to revision {revision} failed".
    pub const END_UPGRADE_FAILED: &str = "release_change.end.upgrade_failed";
    /// "The roll back to revision {to} failed".
    pub const END_ROLLBACK_FAILED: &str = "release_change.end.rollback_failed";
    /// "The upgrade to revision {revision} was stopped".
    pub const END_STOPPED: &str = "release_change.end.stopped";
    /// "helm put revision {from} back."
    pub const END_REVERTED: &str = "release_change.end.reverted";
    /// "The objects it had already changed stay changed."
    pub const END_HALF: &str = "release_change.end.half";
    /// "What helm answered:".
    pub const END_SAID: &str = "release_change.end.said";
    /// "{name} is at revision {revision}".
    pub const TOAST_UPGRADED: &str = "release_change.toast.upgraded";
    /// "{name} is back to revision {to}, as revision {revision}".
    pub const TOAST_ROLLED_BACK: &str = "release_change.toast.rolled_back";
    /// "The change of {name} failed: open the release to see why".
    pub const TOAST_FAILED: &str = "release_change.toast.failed";
    /// "The upgrade of {name} was stopped".
    pub const TOAST_STOPPED: &str = "release_change.toast.stopped";
    /// "helm is not on this computer".
    pub const PROBLEM_NO_HELM: &str = "release_change.problem.no_helm";
    /// "helm {version} cannot simulate an upgrade: it takes 3.13 or newer".
    pub const PROBLEM_OLD_HELM: &str = "release_change.problem.old_helm";
    /// "helm did not start, or did not say its version".
    pub const PROBLEM_UNUSABLE: &str = "release_change.problem.unusable";
    /// "helm did not answer in time".
    pub const PROBLEM_TIMED_OUT: &str = "release_change.problem.timed_out";
    /// "The app is not connected to the cluster".
    pub const PROBLEM_OFFLINE: &str = "release_change.problem.offline";
    /// "This context now leads to another cluster or another account: open it again".
    pub const PROBLEM_CONTEXT_MOVED: &str = "release_change.problem.context_moved";
    /// "helm would read a name of this release as one of its options".
    pub const PROBLEM_BAD_NAME: &str = "release_change.problem.bad_name";
    /// "The release has a newer revision than this one: nothing was sent".
    pub const PROBLEM_CHANGED: &str = "release_change.problem.changed";
    /// "Another operation runs on this release: nothing was sent".
    pub const PROBLEM_PENDING: &str = "release_change.problem.pending";
    /// "The values hold a second YAML document, at line {line}: Helm would ignore it".
    pub const PROBLEM_SECOND_DOCUMENT: &str = "release_change.problem.second_document";
    /// "These values are too long: Helm keeps no release over 1 MiB".
    pub const PROBLEM_VALUES_TOO_LARGE: &str = "release_change.problem.values_too_large";
    /// "This chart depends on {names}, and does not hold them".
    pub const PROBLEM_INCOMPLETE: &str = "release_change.problem.incomplete";
    /// "Choose a chart: a version, an address or a file".
    pub const PROBLEM_BAD_CHART: &str = "release_change.problem.bad_chart";
    /// "This address holds a password, which other programs could read. Log helm in to that
    /// repository instead."
    pub const PROBLEM_PASSWORD_IN_ADDRESS: &str = "release_change.problem.password_in_address";
    /// "The chart could not be written in the private folder of the app".
    pub const PROBLEM_DISK: &str = "release_change.problem.disk";
    /// "helm refused".
    pub const PROBLEM_SAID: &str = "release_change.problem.said";
    /// "helm failed without saying why".
    pub const PROBLEM_SILENT: &str = "release_change.problem.silent";
    /// "The app cannot read what helm answered".
    pub const PROBLEM_BAD_ANSWER: &str = "release_change.problem.bad_answer";
    /// "helm is changing a release. If you quit, the app asks it to stop and waits for a few
    /// seconds: the release may stay half changed."
    pub const QUIT_NOTE: &str = "release_change.quit_note";
    /// "helm is changing a release here. It goes on to its end, but the app will no longer say
    /// how it ends."
    pub const SWITCH_NOTE: &str = "release_change.switch_note";
}

/// Every key of this file (a counted one without its suffix).
pub const ALL_KEYS: &[&str] = &[
    keys::UPGRADE,
    keys::NO_HELM,
    keys::EDIT_TITLE,
    keys::EDIT_NOTE,
    keys::READING,
    keys::CHECK,
    keys::CHECKING,
    keys::SENDING,
    keys::VALUES,
    keys::VALUES_NOTE,
    keys::VALUES_LINES,
    keys::VALUES_RESTORE,
    keys::VALUES_NONE,
    keys::CHART_KEPT,
    keys::CHART_KEPT_NOTE,
    keys::CHART_DEPENDS,
    keys::CHART_UNREADABLE,
    keys::CHART_REPOSITORY,
    keys::CHART_REPOSITORY_NOTE,
    keys::CHART_ADDRESS,
    keys::CHART_ADDRESS_NOTE,
    keys::CHART_LOCAL,
    keys::CHART_LOCAL_NOTE,
    keys::VERSIONS_READING,
    keys::VERSIONS_NONE,
    keys::VERSIONS_LATEST,
    keys::VERSIONS_CURRENT,
    keys::VERSIONS_APP,
    keys::VERSIONS_INDEX,
    keys::VERSIONS_UPDATE,
    keys::ADDRESS_REFERENCE,
    keys::ADDRESS_VERSION,
    keys::LOCAL_FOLDER,
    keys::LOCAL_ARCHIVE,
    keys::REVIEW_TITLE,
    keys::REVIEW_NOTE,
    keys::REVIEW_BACK,
    keys::OBJECTS_NONE,
    keys::OBJECTS_CHANGED,
    keys::OBJECTS_ADDED,
    keys::OBJECTS_REMOVED,
    keys::OBJECTS_SAME,
    keys::OBJECT_CHANGED,
    keys::OBJECT_ADDED,
    keys::OBJECT_REMOVED,
    keys::FIELDS,
    keys::FIELDS_MASKED,
    keys::FIELDS_UNREAD,
    keys::CHART_VERSION,
    keys::CHART_APPLICATION,
    keys::HOOKS,
    keys::HOOKS_BEFORE_UPGRADE,
    keys::HOOKS_AFTER_UPGRADE,
    keys::HOOKS_BEFORE_ROLLBACK,
    keys::HOOKS_AFTER_ROLLBACK,
    keys::FLUX,
    keys::ROLLBACK_TITLE,
    keys::ROLLBACK_NOTE,
    keys::ROLLBACK_ASK,
    keys::ROLLBACK_WHICH,
    keys::ROLLBACK_COMPARING,
    keys::ROLLBACK_ONLY,
    keys::POPUP_UPGRADE,
    keys::POPUP_ROLLBACK,
    keys::POPUP_BEFORE,
    keys::POPUP_AFTER,
    keys::POPUP_REVERT,
    keys::POPUP_SUBMIT_UPGRADE,
    keys::POPUP_SUBMIT_ROLLBACK,
    keys::RUN_UPGRADE,
    keys::RUN_ROLLBACK,
    keys::RUN_NOTE,
    keys::RUN_STOP,
    keys::RUN_STOP_NOTE,
    keys::RUN_STOP_YES,
    keys::RUN_STOP_NO,
    keys::RUN_STOPPING,
    keys::END_UPGRADE_FAILED,
    keys::END_ROLLBACK_FAILED,
    keys::END_STOPPED,
    keys::END_REVERTED,
    keys::END_HALF,
    keys::END_SAID,
    keys::TOAST_UPGRADED,
    keys::TOAST_ROLLED_BACK,
    keys::TOAST_FAILED,
    keys::TOAST_STOPPED,
    keys::PROBLEM_NO_HELM,
    keys::PROBLEM_OLD_HELM,
    keys::PROBLEM_UNUSABLE,
    keys::PROBLEM_TIMED_OUT,
    keys::PROBLEM_OFFLINE,
    keys::PROBLEM_CONTEXT_MOVED,
    keys::PROBLEM_BAD_NAME,
    keys::PROBLEM_CHANGED,
    keys::PROBLEM_PENDING,
    keys::PROBLEM_SECOND_DOCUMENT,
    keys::PROBLEM_VALUES_TOO_LARGE,
    keys::PROBLEM_INCOMPLETE,
    keys::PROBLEM_BAD_CHART,
    keys::PROBLEM_PASSWORD_IN_ADDRESS,
    keys::PROBLEM_DISK,
    keys::PROBLEM_SAID,
    keys::PROBLEM_SILENT,
    keys::PROBLEM_BAD_ANSWER,
    keys::QUIT_NOTE,
    keys::SWITCH_NOTE,
];
