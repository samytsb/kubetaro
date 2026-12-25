//! The texts of the page "What changed" (J1 to J7 of `docs/behaviour.md`), and its days
//! written in full ("jeudi 24 décembre").

use kd_api::UnixMillis;

use crate::{Catalog, Locale, format};

/// The keys, each with its English text.
pub mod keys {
    /// "What changed": the page, its sidebar entry.
    pub const TITLE: &str = "changes.title";
    /// "What changed just before": the link of a failure.
    pub const BEFORE: &str = "changes.before";
    /// "Kinds of change": the tabs, to a screen reader.
    pub const TABS: &str = "changes.tabs";
    /// "All".
    pub const TAB_ALL: &str = "changes.tab.all";
    /// "Versions".
    pub const TAB_VERSIONS: &str = "changes.tab.versions";
    /// "Argo CD".
    pub const TAB_ARGO: &str = "changes.tab.argo";
    /// "Pods".
    pub const TAB_PODS: &str = "changes.tab.pods";
    /// "Configuration".
    pub const TAB_CONFIGURATION: &str = "changes.tab.configuration";
    /// "Period".
    pub const RANGE: &str = "changes.range";
    /// "1 h".
    pub const RANGE_HOUR: &str = "changes.range.hour";
    /// "24 h".
    pub const RANGE_DAY: &str = "changes.range.day";
    /// "7 days".
    pub const RANGE_WEEK: &str = "changes.range.week";
    /// "Tabs of What changed": a line of the shortcuts sheet.
    pub const SHORTCUT_TABS: &str = "changes.shortcut.tabs";
    /// "Next period": a line of the shortcuts sheet.
    pub const SHORTCUT_RANGE: &str = "changes.shortcut.range";
    /// "Around": the token of a failure.
    pub const AROUND: &str = "changes.around";
    /// "{name} failing at {time}": its value.
    pub const AROUND_FAILURE: &str = "changes.around_failure";

    /// "{name} moves to version {number}".
    pub const VERSION: &str = "changes.version";
    /// "{name} has a new version".
    pub const NEW_VERSION: &str = "changes.new_version";
    /// "{name} synced".
    pub const SYNCED: &str = "changes.synced";
    /// "{name}: sync failed".
    pub const SYNC_FAILED: &str = "changes.sync_failed";
    /// "{name}: {count} failing Pods" (counted).
    pub const FAILING: &str = "changes.failing";
    /// "{name} is failing": a Pod without a workload.
    pub const POD_FAILING: &str = "changes.pod_failing";
    /// "{name} recovered".
    pub const RECOVERED: &str = "changes.recovered";
    /// "{name} is not ready any more".
    pub const NOT_READY: &str = "changes.not_ready";
    /// "{name} is ready again".
    pub const READY: &str = "changes.ready";
    /// "{name} was changed": a Secret.
    pub const WRITTEN: &str = "changes.written";
    /// "{name} deleted".
    pub const DELETED: &str = "changes.deleted";
    /// "{objects} deleted" ("3 ConfigMaps").
    pub const DELETED_MANY: &str = "changes.deleted_many";
    /// [`DELETED`] of an Application, feminine in some languages.
    pub const APP_DELETED: &str = "changes.app_deleted";
    /// [`DELETED_MANY`] of Applications.
    pub const APP_DELETED_MANY: &str = "changes.app_deleted_many";

    /// "image {image}".
    pub const IMAGE: &str = "changes.image";
    /// "image {image}, was {before}".
    pub const IMAGE_BEFORE: &str = "changes.image_before";
    /// "same images".
    pub const SAME_IMAGES: &str = "changes.same_images";
    /// "revision {revision}".
    pub const REVISION: &str = "changes.revision";
    /// "automatic": a sync Argo CD started by itself.
    pub const AUTOMATIC: &str = "changes.automatic";
    /// "started by hand".
    pub const BY_HAND: &str = "changes.by_hand";
    /// "after {duration}".
    pub const AFTER: &str = "changes.after";
    /// "for {duration}".
    pub const LASTED: &str = "changes.lasted";
    /// "{count} times" (counted).
    pub const TIMES: &str = "changes.times";
    /// "before {time}": what was found, at a time nobody knows.
    pub const BEFORE_TIME: &str = "changes.before_time";

    /// "{from} to {to}".
    pub const SPAN: &str = "changes.span";
    /// "Since {from}": a time that lasts.
    pub const SPAN_OPEN: &str = "changes.span_open";
    /// "{span}: nothing was seen, the app was closed or on another cluster".
    pub const GAP_CLOSED: &str = "changes.gap.closed";
    /// "{span}: nothing was seen, no connection to the cluster".
    pub const GAP_OFFLINE: &str = "changes.gap.offline";

    /// "Followed since {moment}. The app recorded nothing before."
    pub const FOLLOWED: &str = "changes.followed";
    /// "Before {moment}, an older app recorded the ExternalSecrets only."
    pub const OLDER_APP: &str = "changes.older_app";
    /// "Only the last {count} changes are shown: there are older ones." (counted).
    pub const CUT: &str = "changes.cut";
    /// "From {from} to {to}.": what the page around a failure covers.
    pub const WINDOW: &str = "changes.window";
    /// "From {from} to {to}, in {namespace}."
    pub const WINDOW_IN: &str = "changes.window_in";
    /// "See everything that changed".
    pub const SEE_ALL: &str = "changes.see_all";

    /// "Nothing changed in the last hour".
    pub const NOTHING_HOUR: &str = "changes.nothing.hour";
    /// "Nothing changed in the last 24 hours".
    pub const NOTHING_DAY: &str = "changes.nothing.day";
    /// "Nothing changed in the last 7 days".
    pub const NOTHING_WEEK: &str = "changes.nothing.week";
    /// "Nothing else changed from {from} to {to}".
    pub const NOTHING_AROUND: &str = "changes.nothing.around";
    /// The same, of a time that was not watched to its end.
    pub const NOTHING_AROUND_SEEN: &str = "changes.nothing.around_seen";
    /// "No change seen so far": the period was not watched to its end.
    pub const NOTHING_SEEN: &str = "changes.nothing.seen";
    /// "Nothing of this kind in this period".
    pub const NOTHING_TAB: &str = "changes.nothing.tab";

    /// "Today".
    pub const TODAY: &str = "changes.today";
    /// "Yesterday, {day}".
    pub const YESTERDAY: &str = "changes.yesterday";
    /// "{weekday}, {date}".
    pub const DAY: &str = "changes.day";
    /// "{month} {day}".
    pub const DATE: &str = "changes.date";
    /// "{date} at {time}".
    pub const MOMENT: &str = "changes.moment";
    /// "{time}": a moment of today.
    pub const MOMENT_TODAY: &str = "changes.moment_today";
}

/// "Monday" first, as ISO 8601 counts.
const WEEKDAYS: [&str; 7] = [
    "changes.weekday.1",
    "changes.weekday.2",
    "changes.weekday.3",
    "changes.weekday.4",
    "changes.weekday.5",
    "changes.weekday.6",
    "changes.weekday.7",
];

/// "January" first.
const MONTHS: [&str; 12] = [
    "changes.month.01",
    "changes.month.02",
    "changes.month.03",
    "changes.month.04",
    "changes.month.05",
    "changes.month.06",
    "changes.month.07",
    "changes.month.08",
    "changes.month.09",
    "changes.month.10",
    "changes.month.11",
    "changes.month.12",
];

/// Every key of these texts but the days and the months (the counted ones without `.one`
/// and `.other`).
const TEXT_KEYS: &[&str] = &[
    keys::TITLE,
    keys::BEFORE,
    keys::TABS,
    keys::TAB_ALL,
    keys::TAB_VERSIONS,
    keys::TAB_ARGO,
    keys::TAB_PODS,
    keys::TAB_CONFIGURATION,
    keys::RANGE,
    keys::RANGE_HOUR,
    keys::RANGE_DAY,
    keys::RANGE_WEEK,
    keys::SHORTCUT_TABS,
    keys::SHORTCUT_RANGE,
    keys::AROUND,
    keys::AROUND_FAILURE,
    keys::VERSION,
    keys::NEW_VERSION,
    keys::SYNCED,
    keys::SYNC_FAILED,
    keys::FAILING,
    keys::POD_FAILING,
    keys::RECOVERED,
    keys::NOT_READY,
    keys::READY,
    keys::WRITTEN,
    keys::DELETED,
    keys::DELETED_MANY,
    keys::APP_DELETED,
    keys::APP_DELETED_MANY,
    keys::IMAGE,
    keys::IMAGE_BEFORE,
    keys::SAME_IMAGES,
    keys::REVISION,
    keys::AUTOMATIC,
    keys::BY_HAND,
    keys::AFTER,
    keys::LASTED,
    keys::TIMES,
    keys::BEFORE_TIME,
    keys::SPAN,
    keys::SPAN_OPEN,
    keys::GAP_CLOSED,
    keys::GAP_OFFLINE,
    keys::FOLLOWED,
    keys::OLDER_APP,
    keys::CUT,
    keys::WINDOW,
    keys::WINDOW_IN,
    keys::SEE_ALL,
    keys::NOTHING_HOUR,
    keys::NOTHING_DAY,
    keys::NOTHING_WEEK,
    keys::NOTHING_AROUND,
    keys::NOTHING_AROUND_SEEN,
    keys::NOTHING_SEEN,
    keys::NOTHING_TAB,
    keys::TODAY,
    keys::YESTERDAY,
    keys::DAY,
    keys::DATE,
    keys::MOMENT,
    keys::MOMENT_TODAY,
];

/// Every key of these texts (the counted ones without `.one` and `.other`).
pub fn all_keys() -> impl Iterator<Item = &'static str> {
    TEXT_KEYS.iter().chain(&WEEKDAYS).chain(&MONTHS).copied()
}

/// "24 décembre", in the time zone of the catalog.
fn date(catalog: &Catalog, at: UnixMillis) -> Option<String> {
    let (_, month, day) = format::weekday_month_day(at, &catalog.time_zone)?;
    let day = match (catalog.locale(), day) {
        (Locale::Fr, 1) => "1er".to_string(),
        _ => day.to_string(),
    };
    let month = catalog.text(MONTHS.get(month.checked_sub(1)?)?);
    Some(catalog.text_with(keys::DATE, &[("day", &day), ("month", &month)]))
}

/// The day of `at` as the page titles it: "Aujourd'hui", "Hier, jeudi 24 décembre",
/// "mercredi 23 décembre".
pub fn day(catalog: &Catalog, at: UnixMillis, now: UnixMillis) -> String {
    let before = format::days_before(at, now, &catalog.time_zone);
    if before == Some(0) {
        return catalog.text(keys::TODAY);
    }
    let named = || {
        let (weekday, _, _) = format::weekday_month_day(at, &catalog.time_zone)?;
        let weekday = catalog.text(WEEKDAYS.get(weekday.checked_sub(1)?)?);
        let date = date(catalog, at)?;
        Some(catalog.text_with(keys::DAY, &[("weekday", &weekday), ("date", &date)]))
    };
    let Some(day) = named() else {
        return catalog.date(at, now);
    };
    if before == Some(1) {
        catalog.text_with(keys::YESTERDAY, &[("day", &day)])
    } else {
        day
    }
}

/// `at` inside a sentence: "le 24 décembre à 15:10", or "15:10" today.
pub fn moment(catalog: &Catalog, at: UnixMillis, now: UnixMillis) -> String {
    let time = catalog.time(at);
    if format::is_same_day(at, now, &catalog.time_zone) {
        return catalog.text_with(keys::MOMENT_TODAY, &[("time", &time)]);
    }
    let date = date(catalog, at).unwrap_or_else(|| catalog.date(at, now));
    catalog.text_with(keys::MOMENT, &[("date", &date), ("time", &time)])
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 60 * 60_000;
    const DAY: i64 = 24 * HOUR;
    /// Friday 2026-12-25, 14:06 UTC.
    const NOW: UnixMillis = 1_798_207_560_000;

    #[test]
    fn every_key_has_a_text_in_every_locale() {
        for locale in Locale::ALL {
            let catalog = Catalog::french_utc().with_locale(locale);
            for key in all_keys() {
                let text = if crate::strings::is_counted(key) {
                    catalog.text_count(key, 2, &[])
                } else {
                    catalog.text(key)
                };
                assert!(!text.is_empty() && text != key, "{locale} {key}");
            }
        }
    }

    #[test]
    fn a_day_is_written_in_full() {
        let french = Catalog::french_utc();
        assert_eq!(day(&french, NOW, NOW), "Aujourd'hui");
        assert_eq!(day(&french, NOW - DAY, NOW), "Hier, jeudi 24 décembre");
        assert_eq!(day(&french, NOW - 2 * DAY, NOW), "mercredi 23 décembre");
        // The first of a month, the last day of the year around it.
        assert_eq!(day(&french, NOW + 7 * DAY, NOW), "vendredi 1er janvier");
        let written = |locale| day(&Catalog::english_utc().with_locale(locale), NOW - DAY, NOW);
        assert_eq!(written(Locale::En), "Yesterday, Thursday, December 24");
        assert_eq!(written(Locale::De), "Gestern, Donnerstag, 24. Dezember");
        assert_eq!(written(Locale::Es), "Ayer, jueves 24 de diciembre");
        assert_eq!(written(Locale::Pt), "Ontem, quinta-feira, 24 de dezembro");
    }

    #[test]
    fn a_moment_has_its_date_unless_it_is_today() {
        let french = Catalog::french_utc();
        assert_eq!(moment(&french, NOW, NOW), "14:06");
        assert_eq!(moment(&french, NOW - DAY, NOW), "le 24 décembre à 14:06");
        let spanish = Catalog::english_utc().with_locale(Locale::Es);
        assert_eq!(moment(&spanish, NOW, NOW), "las 14:06");
    }
}
