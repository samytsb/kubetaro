//! The words the first dashboard left: the title of the Overview (the main bar), the range
//! switch, the names of the statuses of the Pods and of the states of the Nodes, the
//! moments and the history that fills, and a few figures of the Issues screen. The words of
//! the page itself are in [`crate::room`].
//!
//! Their texts are in the locale files ([`crate::tables`]): a UI asks
//! [`crate::Catalog::text`] for these keys like for any other. Kubernetes words (statuses,
//! kinds) are written as kubectl writes them, never translated, but they still come from
//! here (rule L7). The range labels ("1 h", "24 h", "7 j") are kd-api keys
//! (`kd_api::catalog::overview_range_key`).

/// Keys of these words, so that the UI never spells a key by hand.
pub mod keys {
    /// "Vue d'ensemble": the sidebar entry.
    pub const NAV: &str = "overview.nav";
    /// "Vue d'ensemble": the page title.
    pub const TITLE: &str = "overview.title";
    /// "Période": the accessible name of the range switch.
    pub const RANGE_LABEL: &str = "overview.range_label";
    /// "Période : touches 1, 2 et 3": the hint of the range switch.
    pub const RANGE_HINT: &str = "overview.range_hint";

    /// "{count} à surveiller" (counted).
    pub const HEALTH_WATCH: &str = "overview.health_watch";

    /// "Redémarrages par heure".
    pub const KPI_RESTARTS: &str = "overview.kpi.restarts";
    /// "Nodes prêts".
    pub const KPI_NODES: &str = "overview.kpi.nodes";
    /// "{count} il y a 24 h".
    pub const DAY_AGO: &str = "overview.day_ago";
    /// "/ {total}".
    pub const OF_TOTAL: &str = "overview.of_total";
    /// "{count}+": a count that is a lower bound (the list was cut).
    pub const LOWER_BOUND: &str = "overview.lower_bound";

    /// "Lecture en cours…": a kind not read yet.
    pub const READING_PENDING: &str = "overview.reading_pending";
    /// "relevé à {time}": the time of an old reading (offline, or a slow probe).
    pub const READ_AT: &str = "overview.read_at";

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
    /// "moins d'une minute".
    pub const DURATION_UNDER_MINUTE: &str = "overview.duration_under_minute";
    /// "{count} min".
    pub const DURATION_MINUTES: &str = "overview.duration_minutes";
    /// "{hours} h".
    pub const DURATION_HOURS: &str = "overview.duration_hours";
    /// "{hours} h {minutes} min".
    pub const DURATION_HOURS_MINUTES: &str = "overview.duration_hours_minutes";
    /// "{count} j".
    pub const DURATION_DAYS: &str = "overview.duration_days";

    /// "Ready".
    pub const NODE_READY: &str = "overview.node.ready";
    /// "NotReady".
    pub const NODE_NOT_READY: &str = "overview.node.not_ready";
    /// "SchedulingDisabled".
    pub const NODE_SCHEDULING_DISABLED: &str = "overview.node.scheduling_disabled";

    /// "Aucun ExternalSecret suivi sur ce cluster".
    pub const ESO_UNTRACKED: &str = "overview.eso.untracked";

    /// "Événements récents".
    pub const EVENTS_TITLE: &str = "overview.events.title";
    /// "Aucun avertissement récent".
    pub const EVENTS_EMPTY: &str = "overview.events.empty";
    /// "×{count}".
    pub const EVENT_COUNT: &str = "overview.events.count";
}

/// Every key of [`keys`] (counted keys without their `.one` / `.other` suffix).
pub const ALL_KEYS: &[&str] = &[
    keys::NAV,
    keys::TITLE,
    keys::RANGE_LABEL,
    keys::RANGE_HINT,
    keys::HEALTH_WATCH,
    keys::KPI_RESTARTS,
    keys::KPI_NODES,
    keys::DAY_AGO,
    keys::OF_TOTAL,
    keys::LOWER_BOUND,
    keys::READING_PENDING,
    keys::READ_AT,
    keys::STATUS_RUNNING,
    keys::STATUS_PENDING,
    keys::STATUS_CRASH_LOOP,
    keys::STATUS_IMAGE_PULL,
    keys::STATUS_FAILED,
    keys::TODAY_AT,
    keys::YESTERDAY_AT,
    keys::DAY_AT,
    keys::PERIOD,
    keys::HISTORY_FILLING,
    keys::HISTORY_STARTING,
    keys::DURATION_UNDER_MINUTE,
    keys::DURATION_MINUTES,
    keys::DURATION_HOURS,
    keys::DURATION_HOURS_MINUTES,
    keys::DURATION_DAYS,
    keys::NODE_READY,
    keys::NODE_NOT_READY,
    keys::NODE_SCHEDULING_DISABLED,
    keys::ESO_UNTRACKED,
    keys::EVENTS_TITLE,
    keys::EVENTS_EMPTY,
    keys::EVENT_COUNT,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, Locale, strings, template};

    #[test]
    fn every_overview_key_has_a_well_formed_entry() {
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
    fn the_words_of_time_read_as_the_mockup() {
        let catalog = Catalog::french_utc();
        assert_eq!(
            catalog.text_with(keys::DAY_AGO, &[("count", "56")]),
            "56 il y a 24\u{a0}h"
        );
        assert_eq!(
            catalog.text_count(keys::HISTORY_FILLING, 3, &[("duration", "3\u{a0}min")]),
            "L'historique se remplit\u{a0}: 3\u{a0}min enregistrées"
        );
    }
}
