//! The strings of the Issues screen (Triage, frame A1): its tabs, the
//! group headers, the title sentence of each reason, the "N affected" chip and the short
//! breakdown of the pane, the times of an issue, the healthy strip, the empty states,
//! "Check the permission", and the names of the sources it reads.
//!
//! Kubernetes words (kinds such as `SecretStore`, states such as `Degraded`, the kubelet
//! reason of a Pod) are never translated: they come in the placeholders as the cluster
//! writes them. Product names (Vault, Argo CD) are the same in every language. The
//! sentences of the chain rules (a merged issue whose cause is a Secret) are the codes'
//! own ([`crate::Catalog::message`]): one sentence per cause everywhere.

/// Keys of the Issues screen, so that the UI never spells a key by hand.
pub mod keys {
    /// "Issues": the sidebar entry, the main bar title, "Go to Issues".
    pub const TITLE: &str = "issues.title";
    /// "Issue views": the accessible name of the tabs of the main bar.
    pub const TABS: &str = "issues.tabs";
    /// "Open": Critical and Needs attention.
    pub const TAB_OPEN: &str = "issues.tab.open";
    /// "Watching".
    pub const TAB_WATCHING: &str = "issues.tab.watching";
    /// "Resolved today".
    pub const TAB_RESOLVED: &str = "issues.tab.resolved";
    /// "Issue": the accessible name of the issue pane.
    pub const PANE: &str = "issues.pane";
    /// "Watching": the eyebrow of a watched issue.
    pub const WATCHING: &str = "issues.watching";
    /// "Resolved": the eyebrow of a resolved issue.
    pub const RESOLVED: &str = "issues.resolved";
    /// "{count} affected" (counted): the chip of a row.
    pub const AFFECTED: &str = "issues.affected";
    /// "and {count} more" (counted): the issues the list does not hold.
    pub const MORE: &str = "issues.more";
    /// "cleared at {time}".
    pub const CLEARED_AT: &str = "issues.cleared_at";
    /// "lasted {duration}".
    pub const LASTED: &str = "issues.lasted";
    /// "seen since {time}": a start the cluster does not date (the app saw it first).
    pub const SEEN_SINCE: &str = "issues.seen_since";
    /// "Open, Watching, Resolved today": the tab keys in the shortcuts sheet.
    pub const SHORTCUT_TABS: &str = "issues.shortcut.tabs";
    /// "Fold or unfold a group": ← and → in the shortcuts sheet.
    pub const SHORTCUT_FOLD: &str = "issues.shortcut.fold";
    /// "not on Issues": the tag of a list key the Issues screen does not have.
    pub const SHORTCUT_NOT_ON_ISSUES: &str = "issues.shortcut.not_on_issues";
    /// "Filter by name, namespace, cause…": the placeholder of the search field of the
    /// Issues screen.
    pub const FILTER_PLACEHOLDER: &str = "issues.filter_placeholder";
    /// "Only the {count} issues received were filtered: others may be missing"
    /// (counted): a namespace or a search narrows a tab the host cut (its "and n more",
    /// or an issue naming only a sample of its affected objects).
    pub const FILTERED_CUT: &str = "issues.filtered_cut";

    /// "{provider} denies the {name} {kind}".
    pub const TITLE_STORE_DENIED: &str = "issues.title.store_denied";
    /// "The {name} {kind} is not ready".
    pub const TITLE_STORE_NOT_READY: &str = "issues.title.store_not_ready";
    /// "{name} cannot sync".
    pub const TITLE_SYNC_FAILING: &str = "issues.title.sync_failing";
    /// "{name} is late to sync".
    pub const TITLE_SYNC_LATE: &str = "issues.title.sync_late";
    /// "{name} is crash-looping".
    pub const TITLE_CRASH_LOOP: &str = "issues.title.crash_loop";
    /// "{name} cannot pull its image".
    pub const TITLE_IMAGE_PULL: &str = "issues.title.image_pull";
    /// "{name} cannot start: {reason}".
    pub const TITLE_CANNOT_START: &str = "issues.title.cannot_start";
    /// "{name} failed: {reason}" (`OOMKilled`, `Error`, `OutOfcpu`): true of one failure.
    pub const TITLE_CONTAINER_FAILED: &str = "issues.title.container_failed";
    /// "{name} was evicted".
    pub const TITLE_EVICTED: &str = "issues.title.evicted";
    /// "{name} cannot be scheduled".
    pub const TITLE_UNSCHEDULABLE: &str = "issues.title.unschedulable";
    /// "{name} has {count} unavailable replicas" (counted).
    pub const TITLE_UNAVAILABLE: &str = "issues.title.unavailable";
    /// "Node {name} is {state}".
    pub const TITLE_NODE: &str = "issues.title.node";
    /// "{name} is waiting for a volume".
    pub const TITLE_CLAIM_PENDING: &str = "issues.title.claim_pending";
    /// "{name} is {share} full".
    pub const TITLE_VOLUME_FULL: &str = "issues.title.volume_nearly_full";
    /// "{name} is nearly out of inodes ({share} used)".
    pub const TITLE_VOLUME_INODES: &str = "issues.title.volume_no_inodes";
    /// "{name} cannot renew".
    pub const TITLE_CANNOT_RENEW: &str = "issues.title.cannot_renew";
    /// "{name} cannot be issued": a Certificate that never was.
    pub const TITLE_CANNOT_ISSUE: &str = "issues.title.cannot_issue";
    /// "{name} expired".
    pub const TITLE_EXPIRED: &str = "issues.title.expired";
    /// "{name} expires in {duration}".
    pub const TITLE_EXPIRES: &str = "issues.title.expires";
    /// "{name} is Degraded".
    pub const TITLE_APP_DEGRADED: &str = "issues.title.app_degraded";
    /// "{name} is Missing".
    pub const TITLE_APP_MISSING: &str = "issues.title.app_missing";
    /// "{name} is OutOfSync".
    pub const TITLE_APP_OUT_OF_SYNC: &str = "issues.title.app_out_of_sync";
    /// "{name} is Progressing".
    pub const TITLE_APP_PROGRESSING: &str = "issues.title.app_progressing";
    /// "{name} is Suspended".
    pub const TITLE_APP_SUSPENDED: &str = "issues.title.app_suspended";
    /// "{name} is stuck in Terminating".
    pub const TITLE_STUCK_DELETION: &str = "issues.title.stuck_deletion";
    /// "{kind} {name} has a problem": a reason this build does not know.
    pub const TITLE_UNKNOWN: &str = "issues.title.unknown";

    /// "{count} {kinds} can't start" (counted): a part of the breakdown.
    pub const PART_CANNOT_START: &str = "issues.part.cannot_start";
    /// "{count} {kinds} crash-looping" (counted).
    pub const PART_CRASH_LOOP: &str = "issues.part.crash_loop";
    /// "{count} {kinds} can't pull their image" (counted).
    pub const PART_IMAGE_PULL: &str = "issues.part.image_pull";
    /// "{count} {kinds} failing" (counted).
    pub const PART_FAILING: &str = "issues.part.failing";
    /// "{count} {kinds} evicted" (counted).
    pub const PART_EVICTED: &str = "issues.part.evicted";
    /// "{count} {kinds} unscheduled" (counted).
    pub const PART_UNSCHEDULED: &str = "issues.part.unscheduled";
    /// "{count} {kinds} not syncing" (counted).
    pub const PART_NOT_SYNCING: &str = "issues.part.not_syncing";

    /// "Everything else is healthy": the heading of the strip under the list.
    pub const HEALTHY: &str = "issues.healthy";
    /// "Nothing else in what could be read": the same heading when a source is missing.
    pub const HEALTHY_PARTLY: &str = "issues.healthy_partly";
    /// "In the whole cluster": the same heading while a namespace or a search hides open
    /// problems.
    pub const WHOLE_CLUSTER: &str = "issues.whole_cluster";
    /// "{count} open" (counted): the count of the entry of the sidebar.
    pub const OPEN_COUNT: &str = "issues.open_count";
    /// "Nothing needs you right now": the Open tab without an issue.
    pub const NOTHING_OPEN: &str = "issues.nothing_open";
    /// "Nothing needs you in what could be read": the same when a source is missing.
    pub const NOTHING_OPEN_PARTLY: &str = "issues.nothing_open_partly";
    /// "Nothing to watch".
    pub const NOTHING_WATCHING: &str = "issues.nothing_watching";
    /// "Nothing resolved today".
    pub const NOTHING_RESOLVED: &str = "issues.nothing_resolved";
    /// "Reading the cluster…": the skeleton rows before the first data.
    pub const LOADING: &str = "issues.loading";
    /// "Can't read {source}: forbidden": the quiet line of a refused source.
    pub const UNREADABLE: &str = "issues.unreadable";
    /// "Can't read {source}": the same for a source whose reading failed.
    pub const UNREAD: &str = "issues.unread";
    /// "and {count} others" (counted): the sources that one line of [`UNREADABLE`] or
    /// [`UNREAD`] does not name.
    pub const AND_OTHERS: &str = "issues.and_others";
    /// "Pods running": a stat of the healthy strip.
    pub const STAT_PODS: &str = "issues.stat.pods";
    /// "Secrets synced": the synced ExternalSecrets.
    pub const STAT_SECRETS: &str = "issues.stat.secrets";
    /// "was {count}": restarts per hour 24 h ago.
    pub const STAT_WAS: &str = "issues.stat.was";
    /// "No Pod list read yet": a Pods stat without data.
    pub const STAT_NO_PODS: &str = "issues.stat.no_pods";
    /// "All events": opens the Events list.
    pub const ALL_EVENTS: &str = "issues.all_events";

    /// "Check the permission": the section of the `kubectl auth can-i` box.
    pub const PERMISSION: &str = "issues.permission";
    /// "See the full why": the row of an Argo CD or cert-manager cause that asks for its
    /// detail (`w`).
    pub const FULL_WHY: &str = "issues.full_why";

    /// "Pods": a source of the list (the quiet line of a refused one).
    pub const SOURCE_PODS: &str = "issues.source.pods";
    /// "ExternalSecrets".
    pub const SOURCE_EXTERNAL_SECRETS: &str = "issues.source.external_secrets";
    /// "SecretStores".
    pub const SOURCE_SECRET_STORES: &str = "issues.source.secret_stores";
    /// "Deployments".
    pub const SOURCE_DEPLOYMENTS: &str = "issues.source.deployments";
    /// "Nodes".
    pub const SOURCE_NODES: &str = "issues.source.nodes";
    /// "PersistentVolumeClaims".
    pub const SOURCE_CLAIMS: &str = "issues.source.claims";
    /// "Argo CD Applications".
    pub const SOURCE_APPLICATIONS: &str = "issues.source.applications";
    /// "cert-manager Certificates".
    pub const SOURCE_CERTIFICATES: &str = "issues.source.certificates";
    /// "Events": the recent events of the page.
    pub const SOURCE_EVENTS: &str = "issues.source.events";

    /// "Vault": the provider of a store, as people name it.
    pub const PROVIDER_VAULT: &str = "issues.provider.vault";
    /// "Kubernetes".
    pub const PROVIDER_KUBERNETES: &str = "issues.provider.kubernetes";
    /// "AWS".
    pub const PROVIDER_AWS: &str = "issues.provider.aws";
    /// "Google Secret Manager".
    pub const PROVIDER_GCP: &str = "issues.provider.gcpsm";
    /// "Azure Key Vault".
    pub const PROVIDER_AZURE: &str = "issues.provider.azurekv";
    /// "1Password".
    pub const PROVIDER_ONEPASSWORD: &str = "issues.provider.onepassword";
    /// "Doppler".
    pub const PROVIDER_DOPPLER: &str = "issues.provider.doppler";
    /// "Akeyless".
    pub const PROVIDER_AKEYLESS: &str = "issues.provider.akeyless";
    /// "GitLab".
    pub const PROVIDER_GITLAB: &str = "issues.provider.gitlab";
}

/// The key of the display name of an External Secrets provider (its key in the store
/// spec: `vault`, `aws`), `None` for a provider without one (the UI shows the key).
pub fn provider_key(provider: &str) -> Option<&'static str> {
    Some(match provider {
        "vault" => keys::PROVIDER_VAULT,
        "kubernetes" => keys::PROVIDER_KUBERNETES,
        "aws" => keys::PROVIDER_AWS,
        "gcpsm" => keys::PROVIDER_GCP,
        "azurekv" => keys::PROVIDER_AZURE,
        "onepassword" | "onepasswordSDK" => keys::PROVIDER_ONEPASSWORD,
        "doppler" => keys::PROVIDER_DOPPLER,
        "akeyless" => keys::PROVIDER_AKEYLESS,
        "gitlab" => keys::PROVIDER_GITLAB,
        _ => return None,
    })
}

/// Every key of this file (counted keys without their suffix).
pub const ALL_KEYS: &[&str] = &[
    keys::TITLE,
    keys::TABS,
    keys::TAB_OPEN,
    keys::TAB_WATCHING,
    keys::TAB_RESOLVED,
    keys::PANE,
    keys::WATCHING,
    keys::RESOLVED,
    keys::AFFECTED,
    keys::MORE,
    keys::CLEARED_AT,
    keys::LASTED,
    keys::SEEN_SINCE,
    keys::SHORTCUT_TABS,
    keys::SHORTCUT_FOLD,
    keys::SHORTCUT_NOT_ON_ISSUES,
    keys::FILTER_PLACEHOLDER,
    keys::FILTERED_CUT,
    keys::TITLE_STORE_DENIED,
    keys::TITLE_STORE_NOT_READY,
    keys::TITLE_SYNC_FAILING,
    keys::TITLE_SYNC_LATE,
    keys::TITLE_CRASH_LOOP,
    keys::TITLE_IMAGE_PULL,
    keys::TITLE_CANNOT_START,
    keys::TITLE_CONTAINER_FAILED,
    keys::TITLE_EVICTED,
    keys::TITLE_UNSCHEDULABLE,
    keys::TITLE_UNAVAILABLE,
    keys::TITLE_NODE,
    keys::TITLE_CLAIM_PENDING,
    keys::TITLE_VOLUME_FULL,
    keys::TITLE_VOLUME_INODES,
    keys::TITLE_CANNOT_RENEW,
    keys::TITLE_CANNOT_ISSUE,
    keys::TITLE_EXPIRED,
    keys::TITLE_EXPIRES,
    keys::TITLE_APP_DEGRADED,
    keys::TITLE_APP_MISSING,
    keys::TITLE_APP_OUT_OF_SYNC,
    keys::TITLE_APP_PROGRESSING,
    keys::TITLE_APP_SUSPENDED,
    keys::TITLE_STUCK_DELETION,
    keys::TITLE_UNKNOWN,
    keys::PART_CANNOT_START,
    keys::PART_CRASH_LOOP,
    keys::PART_IMAGE_PULL,
    keys::PART_FAILING,
    keys::PART_EVICTED,
    keys::PART_UNSCHEDULED,
    keys::PART_NOT_SYNCING,
    keys::HEALTHY,
    keys::HEALTHY_PARTLY,
    keys::WHOLE_CLUSTER,
    keys::OPEN_COUNT,
    keys::NOTHING_OPEN,
    keys::NOTHING_OPEN_PARTLY,
    keys::NOTHING_WATCHING,
    keys::NOTHING_RESOLVED,
    keys::LOADING,
    keys::UNREADABLE,
    keys::UNREAD,
    keys::AND_OTHERS,
    keys::STAT_PODS,
    keys::STAT_SECRETS,
    keys::STAT_WAS,
    keys::STAT_NO_PODS,
    keys::ALL_EVENTS,
    keys::PERMISSION,
    keys::FULL_WHY,
    keys::SOURCE_PODS,
    keys::SOURCE_EXTERNAL_SECRETS,
    keys::SOURCE_SECRET_STORES,
    keys::SOURCE_DEPLOYMENTS,
    keys::SOURCE_NODES,
    keys::SOURCE_CLAIMS,
    keys::SOURCE_APPLICATIONS,
    keys::SOURCE_CERTIFICATES,
    keys::SOURCE_EVENTS,
    keys::PROVIDER_VAULT,
    keys::PROVIDER_KUBERNETES,
    keys::PROVIDER_AWS,
    keys::PROVIDER_GCP,
    keys::PROVIDER_AZURE,
    keys::PROVIDER_ONEPASSWORD,
    keys::PROVIDER_DOPPLER,
    keys::PROVIDER_AKEYLESS,
    keys::PROVIDER_GITLAB,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, Locale};

    #[test]
    fn every_title_reads_with_its_values_in_every_language() {
        for locale in Locale::ALL {
            let catalog = Catalog::french_utc().with_locale(locale);
            let title = catalog.text_with(
                keys::TITLE_STORE_DENIED,
                &[
                    ("provider", "Vault"),
                    ("name", "vault-backend"),
                    ("kind", "SecretStore"),
                ],
            );
            assert!(
                title.contains("Vault")
                    && title.contains("vault-backend")
                    && title.contains("SecretStore"),
                "{locale}: {title}"
            );
            let replicas =
                catalog.text_count(keys::TITLE_UNAVAILABLE, 4, &[("name", "checkout-api")]);
            assert!(
                replicas.contains("checkout-api") && replicas.contains('4'),
                "{locale}: {replicas}"
            );
        }
        let english = Catalog::english_utc();
        assert_eq!(
            english.text_with(
                keys::TITLE_CANNOT_START,
                &[("name", "api"), ("reason", "CreateContainerConfigError")]
            ),
            "api cannot start: CreateContainerConfigError"
        );
        assert_eq!(
            Catalog::french_utc().text_with(keys::TITLE_CRASH_LOOP, &[("name", "checkout-api")]),
            "checkout-api redémarre en boucle"
        );
    }

    #[test]
    fn providers_have_their_names() {
        let catalog = Catalog::english_utc();
        assert_eq!(
            provider_key("vault")
                .map(|key| catalog.text(key))
                .as_deref(),
            Some("Vault")
        );
        assert_eq!(provider_key("webhook"), None);
    }
}
