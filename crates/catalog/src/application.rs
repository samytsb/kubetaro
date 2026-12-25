//! The texts of the depth of an Argo CD Application: the tabs of what it deploys and of what
//! it deployed, their short form in its Overview, and the popup that takes it back to a
//! version. The names of the columns that every list has, and the words a rollback shares
//! with the one of a Deployment, are where they were ([`crate::keys`], [`crate::rollout`]).

/// The keys, each with its English text.
pub mod keys {
    /// "All": the first choice of the bar of the resources.
    pub const ALL: &str = "application.all";
    /// "To look at": those that drift, fail or move.
    pub const WATCH: &str = "application.watch";
    /// "Filter: name, kind, status…".
    pub const FILTER: &str = "application.filter";
    /// "Compared {age} ago".
    pub const COMPARED: &str = "application.compared";
    /// "Kind": the column of the Kubernetes kind.
    pub const KIND: &str = "application.column.kind";
    /// "Sync".
    pub const SYNC: &str = "application.column.sync";
    /// "Health": what Argo CD says of a resource.
    pub const HEALTH: &str = "application.column.health";
    /// "Message".
    pub const MESSAGE: &str = "application.column.message";
    /// "Missing from the cluster": in the place of the message Argo CD does not give.
    pub const MISSING: &str = "application.missing";
    /// "No longer in the source".
    pub const DROPPED: &str = "application.dropped";
    /// "Hook: runs during a sync".
    pub const HOOK: &str = "application.hook";
    /// "Argo CD does not write the health of each resource in the Application."
    pub const HEALTH_ELSEWHERE: &str = "application.health_elsewhere";
    /// What the list shows then, on the open cluster.
    pub const HEALTH_SEEN: &str = "application.health_seen";
    /// What a dash means then, on another cluster.
    pub const HEALTH_UNKNOWN: &str = "application.health_unknown";
    /// "Deployed to another cluster, {cluster}."
    pub const OTHER_CLUSTER: &str = "application.other_cluster";
    /// Why its objects do not open.
    pub const OTHER_CLUSTER_WHY: &str = "application.other_cluster_why";
    /// What the list holds, and what it does not.
    pub const DECLARED: &str = "application.declared";
    /// "{count} more are not shown" (counted).
    pub const NOT_SHOWN: &str = "application.not_shown";
    /// Argo CD lists no resource.
    pub const NO_RESOURCES: &str = "application.no_resources";
    /// No resource matches the filter.
    pub const NO_MATCH: &str = "application.no_match";
    /// Nothing drifts, as far as Argo CD says.
    pub const NOTHING_TO_WATCH: &str = "application.nothing_to_watch";

    /// "No.": the number of a version.
    pub const NUMBER: &str = "application.column.number";
    /// "Revision".
    pub const REVISION: &str = "application.column.revision";
    /// "Deployed".
    pub const DEPLOYED: &str = "application.column.deployed";
    /// "Started by".
    pub const BY: &str = "application.column.by";
    /// "Duration".
    pub const TOOK: &str = "application.column.took";
    /// "Automatic": Argo CD started it by itself.
    pub const AUTOMATIC: &str = "application.automatic";
    /// "in place": the last version.
    pub const IN_PLACE: &str = "application.in_place";
    /// "Version {version}".
    pub const VERSION: &str = "application.version";
    /// "Deployed on {date}, {age} ago".
    pub const DEPLOYED_ON: &str = "application.deployed_on";
    /// "Repository".
    pub const REPOSITORY: &str = "application.repository";
    /// "Path".
    pub const PATH: &str = "application.path";
    /// "Chart".
    pub const CHART: &str = "application.chart";
    /// "Asked for": the branch, the tag or the chart version of the spec.
    pub const ASKED: &str = "application.asked";
    /// "Settings".
    pub const SETTINGS: &str = "application.settings";
    /// "{tool} parameters kept, not shown".
    pub const SETTINGS_KEPT: &str = "application.settings_kept";
    /// "Source {number}": the title of each source, when there are several.
    pub const SOURCE_NUMBER: &str = "application.source_number";
    /// "A confirmation first says what will happen."
    pub const BACK_NOTE: &str = "application.back_note";
    /// Why the button is off: Argo CD syncs it by itself.
    pub const BACK_AUTO: &str = "application.back_auto";
    /// The version in place has no button.
    pub const BACK_CURRENT: &str = "application.back_current";
    /// Argo CD kept no source with the version.
    pub const BACK_NO_SOURCE: &str = "application.back_no_source";
    /// "Automatic sync is on."
    pub const AUTO: &str = "application.auto";
    /// What that means for a rollback, and what to do.
    pub const AUTO_WHY: &str = "application.auto_why";
    /// What the history holds (`{count}`), and what it does not.
    pub const KEPT: &str = "application.kept";
    /// The history is empty.
    pub const NO_VERSIONS: &str = "application.no_versions";

    /// "Resources to look at": in the Overview.
    pub const WATCH_TITLE: &str = "application.watch_title";
    /// "All ({count})": opens the tab.
    pub const ALL_LINK: &str = "application.all_link";
    /// "Last versions".
    pub const LAST_VERSIONS: &str = "application.last_versions";
    /// "History ({count})": opens the tab.
    pub const HISTORY_LINK: &str = "application.history_link";

    /// "Argo CD Application": the title of its keys in the shortcuts sheet.
    pub const SHORTCUTS: &str = "application.shortcuts";

    /// "Roll back and prune": the button of the popup, with the prune.
    pub const SUBMIT_PRUNE: &str = "application.submit_prune";
    /// What the rollback does.
    pub const EFFECT: &str = "application.effect";
    /// That the source does not change.
    pub const EFFECT_SOURCE: &str = "application.effect_source";
    /// "Also delete what is not in this version (prune)": the box to tick.
    pub const PRUNE: &str = "application.prune";
    /// What stays, without the prune.
    pub const PRUNE_KEPT: &str = "application.prune_kept";
    /// What goes, with the prune, and that nobody can list it.
    pub const PRUNED: &str = "application.pruned";
}

/// Every key of these texts (the counted ones without `.one` and `.other`).
pub const ALL_KEYS: &[&str] = &[
    keys::ALL,
    keys::WATCH,
    keys::FILTER,
    keys::COMPARED,
    keys::KIND,
    keys::SYNC,
    keys::HEALTH,
    keys::MESSAGE,
    keys::MISSING,
    keys::DROPPED,
    keys::HOOK,
    keys::HEALTH_ELSEWHERE,
    keys::HEALTH_SEEN,
    keys::HEALTH_UNKNOWN,
    keys::OTHER_CLUSTER,
    keys::OTHER_CLUSTER_WHY,
    keys::DECLARED,
    keys::NOT_SHOWN,
    keys::NO_RESOURCES,
    keys::NO_MATCH,
    keys::NOTHING_TO_WATCH,
    keys::NUMBER,
    keys::REVISION,
    keys::DEPLOYED,
    keys::BY,
    keys::TOOK,
    keys::AUTOMATIC,
    keys::IN_PLACE,
    keys::VERSION,
    keys::DEPLOYED_ON,
    keys::REPOSITORY,
    keys::PATH,
    keys::CHART,
    keys::ASKED,
    keys::SETTINGS,
    keys::SETTINGS_KEPT,
    keys::SOURCE_NUMBER,
    keys::BACK_NOTE,
    keys::BACK_AUTO,
    keys::BACK_CURRENT,
    keys::BACK_NO_SOURCE,
    keys::AUTO,
    keys::AUTO_WHY,
    keys::KEPT,
    keys::NO_VERSIONS,
    keys::WATCH_TITLE,
    keys::ALL_LINK,
    keys::LAST_VERSIONS,
    keys::HISTORY_LINK,
    keys::SHORTCUTS,
    keys::SUBMIT_PRUNE,
    keys::EFFECT,
    keys::EFFECT_SOURCE,
    keys::PRUNE,
    keys::PRUNE_KEPT,
    keys::PRUNED,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, Locale};

    #[test]
    fn every_key_has_a_text_in_every_locale() {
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
}
