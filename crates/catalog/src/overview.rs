//! The strings of the "Vue d'ensemble" dashboard: its title (the main bar), the range
//! switch, the health line, the KPI tiles,
//! the cards (Workloads, Cluster, Deployments, External Secrets, Réseau, Stockage,
//! Événements récents) and their empty and partial states.
//!
//! Their texts are in the locale files ([`crate::tables`]): a UI asks
//! [`crate::Catalog::text`] for these keys like for any other. Kubernetes words (statuses, kinds) are written
//! as kubectl writes them, never translated, but they still come from here (rule L7).
//! The range labels ("1 h", "24 h", "7 j") are kd-api keys
//! (`kd_api::catalog::overview_range_key`).

/// Keys of the dashboard, so that the UI never spells a key by hand.
pub mod keys {
    /// "Vue d'ensemble": the sidebar entry.
    pub const NAV: &str = "overview.nav";
    /// "Vue d'ensemble": the page title.
    pub const TITLE: &str = "overview.title";
    /// "Période": the accessible name of the range switch.
    pub const RANGE_LABEL: &str = "overview.range_label";
    /// "Période : touches 1, 2 et 3": the hint of the range switch.
    pub const RANGE_HINT: &str = "overview.range_hint";

    /// "Santé du cluster : {count} alertes" (counted).
    pub const HEALTH: &str = "overview.health";
    /// "Santé du cluster : aucune alerte".
    pub const HEALTH_OK: &str = "overview.health_ok";
    /// "Santé du cluster : lecture en cours…".
    pub const HEALTH_WAITING: &str = "overview.health_waiting";
    /// "{count} critiques" (counted).
    pub const HEALTH_CRITICAL: &str = "overview.health_critical";
    /// "{count} à surveiller" (counted).
    pub const HEALTH_WATCH: &str = "overview.health_watch";
    /// "{critical}, {watch}".
    pub const HEALTH_DETAIL: &str = "overview.health_detail";

    /// "Pods en échec".
    pub const KPI_FAILING_PODS: &str = "overview.kpi.failing_pods";
    /// "Redémarrages par heure".
    pub const KPI_RESTARTS: &str = "overview.kpi.restarts";
    /// "Nœuds prêts".
    pub const KPI_NODES: &str = "overview.kpi.nodes";
    /// "ExternalSecrets en échec".
    pub const KPI_ESO_FAILING: &str = "overview.kpi.eso_failing";
    /// "{count} il y a 24 h".
    pub const DAY_AGO: &str = "overview.day_ago";
    /// "sur les {minutes} dernières min": restarts of an hour not fully sampled yet.
    pub const RESTARTS_PARTIAL: &str = "overview.restarts_partial";
    /// "/ {total}".
    pub const OF_TOTAL: &str = "overview.of_total";
    /// "sur {total}".
    pub const OUT_OF: &str = "overview.out_of";
    /// "{count} indisponibles" (counted).
    pub const UNAVAILABLE: &str = "overview.unavailable";
    /// "tous prêts".
    pub const ALL_READY: &str = "overview.all_ready";
    /// "{name} depuis {time}".
    pub const NAME_SINCE: &str = "overview.name_since";
    /// "tous synchronisés".
    pub const ALL_SYNCED: &str = "overview.all_synced";
    /// "{count}+": a count that is a lower bound (the list was cut).
    pub const LOWER_BOUND: &str = "overview.lower_bound";

    /// "Lecture en cours…": a kind not read yet.
    pub const READING_PENDING: &str = "overview.reading_pending";
    /// "relevé à {time}": the time of an old reading (offline, or a slow probe).
    pub const READ_AT: &str = "overview.read_at";

    /// "Pods hors Running par statut, {range}".
    pub const WORKLOADS_SUBTITLE: &str = "overview.workloads.subtitle";
    /// "{share} % des {pods}".
    pub const RUNNING_SHARE: &str = "overview.workloads.running_share";
    /// "Running".
    pub const STATUS_RUNNING: &str = "overview.status.running";
    /// "Pending".
    pub const STATUS_PENDING: &str = "overview.status.pending";
    /// "CrashLoopBackOff".
    pub const STATUS_CRASH_LOOP: &str = "overview.status.crash_loop";
    /// "ImagePullBackOff".
    pub const STATUS_IMAGE_PULL: &str = "overview.status.image_pull";
    /// "Autres échecs".
    pub const STATUS_FAILED: &str = "overview.status.failed";
    /// "Pas de données (app fermée)": the tooltip of a period without sample.
    pub const NO_DATA: &str = "overview.no_data";
    /// "Aujourd'hui, {time}".
    pub const TODAY_AT: &str = "overview.today_at";
    /// "Hier, {time}".
    pub const YESTERDAY_AT: &str = "overview.yesterday_at";
    /// "{date}, {time}".
    pub const DAY_AT: &str = "overview.day_at";
    /// "{start} – {end}": a period of a bar.
    pub const PERIOD: &str = "overview.period";
    /// "L'historique se remplit : {duration} enregistrées" (counted on the minutes).
    pub const HISTORY_FILLING: &str = "overview.history_filling";
    /// "L'historique démarre : première minute en cours".
    pub const HISTORY_STARTING: &str = "overview.history_starting";
    /// "{count} min".
    pub const DURATION_MINUTES: &str = "overview.duration_minutes";
    /// "{hours} h".
    pub const DURATION_HOURS: &str = "overview.duration_hours";
    /// "{hours} h {minutes} min".
    pub const DURATION_HOURS_MINUTES: &str = "overview.duration_hours_minutes";

    /// "Nœuds par état".
    pub const CLUSTER_SUBTITLE: &str = "overview.cluster.subtitle";
    /// "sur {total} prêts": the caption of the ring.
    pub const NODES_CAPTION: &str = "overview.cluster.caption";
    /// "Nœuds": the title of the ring tooltip.
    pub const NODES_TIP: &str = "overview.cluster.tip";
    /// "Ready".
    pub const NODE_READY: &str = "overview.node.ready";
    /// "NotReady".
    pub const NODE_NOT_READY: &str = "overview.node.not_ready";
    /// "SchedulingDisabled".
    pub const NODE_SCHEDULING_DISABLED: &str = "overview.node.scheduling_disabled";

    /// "Deployments".
    pub const DEPLOYMENTS_TITLE: &str = "overview.deployments.title";
    /// "Réplicas indisponibles par namespace".
    pub const DEPLOYMENTS_SUBTITLE: &str = "overview.deployments.subtitle";
    /// "{deployments}, {degraded}".
    pub const DEPLOYMENTS_FOOT: &str = "overview.deployments.foot";
    /// "{count} Deployments" (counted).
    pub const DEPLOYMENT_COUNT: &str = "overview.deployments.count";
    /// "{count} dégradés" (counted).
    pub const DEGRADED_COUNT: &str = "overview.deployments.degraded";
    /// "réplicas indisponibles": a tooltip row.
    pub const REPLICAS_UNAVAILABLE: &str = "overview.deployments.replicas_unavailable";
    /// "{share} % du total": a tooltip row.
    pub const SHARE_OF_TOTAL: &str = "overview.deployments.share";
    /// "du total".
    pub const OF_ALL: &str = "overview.deployments.of_all";
    /// "Aucun réplica indisponible".
    pub const NONE_UNAVAILABLE: &str = "overview.deployments.none";
    /// "Tout voir".
    pub const SEE_ALL: &str = "overview.see_all";

    /// "Synchronisations par minute, {range}".
    pub const SYNCS_SUBTITLE_MINUTE: &str = "overview.syncs.subtitle_minute";
    /// "Synchronisations par heure, {range}".
    pub const SYNCS_SUBTITLE_HOUR: &str = "overview.syncs.subtitle_hour";
    /// "Synchronisations par 6 h, {range}".
    pub const SYNCS_SUBTITLE_SIX_HOURS: &str = "overview.syncs.subtitle_six_hours";
    /// "En échec": the legend of failed syncs.
    pub const LEGEND_FAILED: &str = "overview.syncs.legend_failed";
    /// "réussies": a tooltip row.
    pub const TIP_SUCCEEDED: &str = "overview.syncs.tip_succeeded";
    /// "en échec": a tooltip row.
    pub const TIP_FAILED: &str = "overview.syncs.tip_failed";
    /// "{name} en échec depuis {time}".
    pub const ESO_FAILING_SINCE: &str = "overview.eso.failing_since";
    /// "{name} en échec".
    pub const ESO_FAILING: &str = "overview.eso.failing";
    /// "+{count} autres" (counted).
    pub const ESO_MORE: &str = "overview.eso.more";
    /// "Tous les ExternalSecrets sont synchronisés".
    pub const ESO_ALL_SYNCED: &str = "overview.eso.all_synced";
    /// "Aucun ExternalSecret suivi sur ce cluster".
    pub const ESO_UNTRACKED: &str = "overview.eso.untracked";

    /// "Services".
    pub const SERVICES: &str = "overview.network.services";
    /// "Ingresses".
    pub const INGRESSES: &str = "overview.network.ingresses";
    /// "Endpoints prêts".
    pub const ENDPOINTS_READY: &str = "overview.network.endpoints_ready";
    /// "Endpoints".
    pub const ENDPOINTS: &str = "overview.network.endpoints";
    /// "avec une adresse prête".
    pub const ENDPOINTS_WITH_ADDRESS: &str = "overview.network.with_address";
    /// "sans adresse prête".
    pub const ENDPOINTS_WITHOUT_ADDRESS: &str = "overview.network.without_address";

    /// "{count} PersistentVolumeClaims" (counted).
    pub const PVC_COUNT: &str = "overview.storage.count";
    /// "Bound".
    pub const PVC_BOUND: &str = "overview.storage.bound";
    /// "Pending".
    pub const PVC_PENDING: &str = "overview.storage.pending";
    /// "Lost".
    pub const PVC_OTHER: &str = "overview.storage.other";
    /// "{count} claims par case" (counted): one square stands for several claims.
    pub const PVC_PER_SQUARE: &str = "overview.storage.per_square";
    /// "Aucun PersistentVolumeClaim".
    pub const PVC_NONE: &str = "overview.storage.none";

    /// "Événements récents".
    pub const EVENTS_TITLE: &str = "overview.events.title";
    /// "{count} avertissements, {window}" (counted).
    pub const EVENTS_SUBTITLE: &str = "overview.events.subtitle";
    /// "dernières {count} minutes".
    pub const WINDOW_MINUTES: &str = "overview.events.window_minutes";
    /// "dernières {count} heures".
    pub const WINDOW_HOURS: &str = "overview.events.window_hours";
    /// "derniers {count} jours".
    pub const WINDOW_DAYS: &str = "overview.events.window_days";
    /// "Aucun avertissement récent".
    pub const EVENTS_EMPTY: &str = "overview.events.empty";
    /// "×{count}".
    pub const EVENT_COUNT: &str = "overview.events.count";
    /// "à l'instant".
    pub const AGO_NOW: &str = "overview.ago_now";
    /// "il y a {count} min".
    pub const AGO_MINUTES: &str = "overview.ago_minutes";
    /// "il y a {count} h".
    pub const AGO_HOURS: &str = "overview.ago_hours";
    /// "il y a {count} j".
    pub const AGO_DAYS: &str = "overview.ago_days";
}

/// Every key of [`keys`] (counted keys without their `.one` / `.other` suffix).
pub const ALL_KEYS: &[&str] = &[
    keys::NAV,
    keys::TITLE,
    keys::RANGE_LABEL,
    keys::RANGE_HINT,
    keys::HEALTH,
    keys::HEALTH_OK,
    keys::HEALTH_WAITING,
    keys::HEALTH_CRITICAL,
    keys::HEALTH_WATCH,
    keys::HEALTH_DETAIL,
    keys::KPI_FAILING_PODS,
    keys::KPI_RESTARTS,
    keys::KPI_NODES,
    keys::KPI_ESO_FAILING,
    keys::DAY_AGO,
    keys::RESTARTS_PARTIAL,
    keys::OF_TOTAL,
    keys::OUT_OF,
    keys::UNAVAILABLE,
    keys::ALL_READY,
    keys::NAME_SINCE,
    keys::ALL_SYNCED,
    keys::LOWER_BOUND,
    keys::READING_PENDING,
    keys::READ_AT,
    keys::WORKLOADS_SUBTITLE,
    keys::RUNNING_SHARE,
    keys::STATUS_RUNNING,
    keys::STATUS_PENDING,
    keys::STATUS_CRASH_LOOP,
    keys::STATUS_IMAGE_PULL,
    keys::STATUS_FAILED,
    keys::NO_DATA,
    keys::TODAY_AT,
    keys::YESTERDAY_AT,
    keys::DAY_AT,
    keys::PERIOD,
    keys::HISTORY_FILLING,
    keys::HISTORY_STARTING,
    keys::DURATION_MINUTES,
    keys::DURATION_HOURS,
    keys::DURATION_HOURS_MINUTES,
    keys::CLUSTER_SUBTITLE,
    keys::NODES_CAPTION,
    keys::NODES_TIP,
    keys::NODE_READY,
    keys::NODE_NOT_READY,
    keys::NODE_SCHEDULING_DISABLED,
    keys::DEPLOYMENTS_TITLE,
    keys::DEPLOYMENTS_SUBTITLE,
    keys::DEPLOYMENTS_FOOT,
    keys::DEPLOYMENT_COUNT,
    keys::DEGRADED_COUNT,
    keys::REPLICAS_UNAVAILABLE,
    keys::SHARE_OF_TOTAL,
    keys::OF_ALL,
    keys::NONE_UNAVAILABLE,
    keys::SEE_ALL,
    keys::SYNCS_SUBTITLE_MINUTE,
    keys::SYNCS_SUBTITLE_HOUR,
    keys::SYNCS_SUBTITLE_SIX_HOURS,
    keys::LEGEND_FAILED,
    keys::TIP_SUCCEEDED,
    keys::TIP_FAILED,
    keys::ESO_FAILING_SINCE,
    keys::ESO_FAILING,
    keys::ESO_MORE,
    keys::ESO_ALL_SYNCED,
    keys::ESO_UNTRACKED,
    keys::SERVICES,
    keys::INGRESSES,
    keys::ENDPOINTS_READY,
    keys::ENDPOINTS,
    keys::ENDPOINTS_WITH_ADDRESS,
    keys::ENDPOINTS_WITHOUT_ADDRESS,
    keys::PVC_COUNT,
    keys::PVC_BOUND,
    keys::PVC_PENDING,
    keys::PVC_OTHER,
    keys::PVC_PER_SQUARE,
    keys::PVC_NONE,
    keys::EVENTS_TITLE,
    keys::EVENTS_SUBTITLE,
    keys::WINDOW_MINUTES,
    keys::WINDOW_HOURS,
    keys::WINDOW_DAYS,
    keys::EVENTS_EMPTY,
    keys::EVENT_COUNT,
    keys::AGO_NOW,
    keys::AGO_MINUTES,
    keys::AGO_HOURS,
    keys::AGO_DAYS,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, Locale, strings, template};

    #[test]
    fn every_dashboard_key_has_a_well_formed_entry() {
        for locale in Locale::ALL {
            for key in ALL_KEYS {
                let counted = strings::is_counted(key);
                let texts: Vec<&str> = if counted {
                    vec![
                        strings::lookup(locale, &format!("{key}.one")).unwrap_or_default(),
                        strings::lookup(locale, &format!("{key}.other")).unwrap_or_default(),
                    ]
                } else {
                    strings::lookup(locale, key).into_iter().collect()
                };
                assert!(!texts.is_empty(), "{locale}: missing entry for {key}");
                for text in texts {
                    assert!(!text.trim().is_empty(), "{locale}: {key} is empty");
                    assert!(template::is_well_formed(text), "{locale} {key}: {text}");
                }
            }
        }
    }

    #[test]
    fn the_dashboard_reads_as_the_mockup() {
        let catalog = Catalog::french_utc();
        assert_eq!(
            catalog.text_count(keys::HEALTH, 4, &[]),
            "Santé du cluster\u{a0}: 4 alertes"
        );
        assert_eq!(
            catalog.text_with(keys::DAY_AGO, &[("count", "56")]),
            "56 il y a 24\u{a0}h"
        );
        assert_eq!(
            catalog.text_with(
                keys::RUNNING_SHARE,
                &[("share", "98,5"), ("pods", "50\u{a0}000 Pods")]
            ),
            "98,5\u{a0}% des 50\u{a0}000 Pods"
        );
        assert_eq!(
            catalog.text_count(keys::HISTORY_FILLING, 3, &[("duration", "3\u{a0}min")]),
            "L'historique se remplit\u{a0}: 3\u{a0}min enregistrées"
        );
    }
}
