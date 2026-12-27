//! The "24 h" column of the ESO table: one small cell per hour
//! of the last 24 hours, oldest on the left, from the core's `EsoHistoryUpdated`
//! ([`kd_api::charts::EsoHistory`], folded into [`crate::source::HostData`]).
//!
//! What a cell shows, first match wins:
//! - red: the ExternalSecret had `Ready=False` during the hour (a lighter red under half
//!   an hour);
//! - green: at least one successful sync (a new `refreshTime`);
//! - hatched: nothing was counted in the hour ("Rien de compté": the app was closed, or its
//!   lists were being read again), and the cluster says nothing about it;
//! - outlined: before the local history started (first launch);
//! - neutral: observed, nothing happened (a refresh interval longer than an hour).
//!
//! Each cell has its tooltip (the period, the syncs, the failure, the coverage) and the
//! row has an accessible name that sums the day up. No script, no chart library: plain
//! elements styled by `app.css`.

use dioxus::prelude::*;
use kd_api::charts::{ESO_HISTORY_HOUR_MS, EsoHistory, EsoHour};
use kd_api::time::DurationMillis;
use kd_api::{ObjectKey, UnixMillis};
use kd_catalog::keys;
use kd_catalog::overview::keys as ov_keys;

use super::View;

const MINUTE_MS: DurationMillis = 60_000;

/// The look of one hour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HourLook {
    /// `Ready=False` for half an hour or more.
    Failing,
    /// `Ready=False` for less than half an hour.
    FailingPart,
    /// At least one successful sync.
    Synced,
    /// Nothing was counted, and nothing is known.
    Closed,
    /// Before the local history started.
    Before,
    /// Observed, nothing happened.
    Quiet,
}

impl HourLook {
    /// The CSS classes of the cell.
    pub fn css_class(self) -> &'static str {
        match self {
            HourLook::Failing => "h fail",
            HourLook::FailingPart => "h fail part",
            HourLook::Synced => "h ok",
            HourLook::Closed => "h off",
            HourLook::Before => "h pre",
            HourLook::Quiet => "h",
        }
    }
}

/// The look of hour `index` of `history`.
pub fn hour_look(history: &EsoHistory, index: usize, hour: &EsoHour) -> HourLook {
    if hour.failing_ms >= 30 * MINUTE_MS {
        return HourLook::Failing;
    }
    if hour.failing_ms > 0 {
        return HourLook::FailingPart;
    }
    if hour.succeeded > 0 {
        return HourLook::Synced;
    }
    match unobserved(history, index) {
        None => HourLook::Quiet,
        Some(Unobserved::Closed) => HourLook::Closed,
        Some(Unobserved::Before) => HourLook::Before,
    }
}

/// Why the app saw nothing of an hour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unobserved {
    /// Nothing was counted: the app was closed, or its lists were being read again.
    Closed,
    /// The local history had not started.
    Before,
}

/// Why the app saw nothing of hour `index`, or `None` when it saw some of it. The open
/// hour is never unobserved: the app is open now.
fn unobserved(history: &EsoHistory, index: usize) -> Option<Unobserved> {
    let end = history.hour_start(index) + ESO_HISTORY_HOUR_MS;
    let covered = history.covered_ms.get(index).copied().unwrap_or(0);
    if covered > 0 || end > history.at {
        return None;
    }
    match history.collecting_since {
        Some(since) if end > since => Some(Unobserved::Closed),
        _ => Some(Unobserved::Before),
    }
}

/// The cell of the "24 h" column for `key`: empty until the first history arrives, or
/// for an ExternalSecret it does not hold yet.
pub fn history_cell(view: &View, key: &ObjectKey) -> Element {
    let Some(history) = view.data.eso_history.as_deref() else {
        return rsx! { div { class: "cell", role: "gridcell" } };
    };
    let Some(row) = history.row(key) else {
        return rsx! { div { class: "cell", role: "gridcell" } };
    };
    let label = summary(view, &row.hours);
    let cells: Vec<(String, &'static str)> = row
        .hours
        .iter()
        .enumerate()
        .map(|(index, hour)| {
            let look = hour_look(history, index, hour);
            (tooltip(view, history, index, hour, look), look.css_class())
        })
        .collect();
    rsx! {
        div { class: "cell", role: "gridcell",
            div { class: "es-history", role: "img", "aria-label": "{label}",
                for (title , class) in cells {
                    span { class: class, title: "{title}" }
                }
            }
        }
    }
}

/// The tooltip of one hour: the period, then the syncs, the failure and the coverage,
/// one per line.
fn tooltip(
    view: &View,
    history: &EsoHistory,
    index: usize,
    hour: &EsoHour,
    look: HourLook,
) -> String {
    let catalog = view.catalog();
    let start = history.hour_start(index);
    let mut lines = vec![period(view, start)];
    // What the cluster told about an hour the app did not see (its last sync, a
    // failure that went on) is still shown, under the reason it was not seen.
    if !matches!(look, HourLook::Closed | HourLook::Before) {
        lines.push(syncs_text(view, hour.succeeded));
    }
    if hour.failing_ms > 0 {
        let duration = duration_text(view, hour.failing_ms);
        lines.push(catalog.text_with(keys::HISTORY_FAILING, &[("duration", &duration)]));
    }
    let covered = history.covered_ms.get(index).copied().unwrap_or(0);
    let past = start + ESO_HISTORY_HOUR_MS <= history.at;
    match unobserved(history, index) {
        Some(Unobserved::Closed) => lines.push(catalog.text(keys::HISTORY_CLOSED)),
        Some(Unobserved::Before) => lines.push(catalog.text(keys::HISTORY_BEFORE)),
        // The open hour is partial by nature: only the coverage of past hours is told.
        None if past && covered < ESO_HISTORY_HOUR_MS => {
            let duration = duration_text(view, covered);
            lines.push(catalog.text_with(keys::HISTORY_COVERED, &[("duration", &duration)]));
        }
        None => {}
    }
    lines.join("\n")
}

/// "18:00 – 19:00" (the day too when it is not today).
fn period(view: &View, start: UnixMillis) -> String {
    let catalog = view.catalog();
    let now = view.frame.now;
    let from = if catalog.date_time(start, now) == catalog.time(start) {
        catalog.time(start)
    } else {
        super::overview::when(view, start)
    };
    let to = catalog.time(start + ESO_HISTORY_HOUR_MS);
    catalog.text_with(ov_keys::PERIOD, &[("start", &from), ("end", &to)])
}

/// "3 synchros réussies", or "Aucune synchro".
fn syncs_text(view: &View, succeeded: u32) -> String {
    let catalog = view.catalog();
    if succeeded == 0 {
        catalog.text(keys::HISTORY_NO_SYNC)
    } else {
        catalog.text_count(keys::HISTORY_SYNCS, u64::from(succeeded), &[])
    }
}

/// The accessible name of a row: its syncs and its time failing over the day.
fn summary(view: &View, hours: &[EsoHour]) -> String {
    let catalog = view.catalog();
    let succeeded: u32 = hours.iter().map(|hour| hour.succeeded).sum();
    let failing: DurationMillis = hours.iter().map(|hour| hour.failing_ms).sum();
    let syncs = syncs_text(view, succeeded);
    if failing > 0 {
        let duration = duration_text(view, failing);
        catalog.text_with(
            keys::HISTORY_SUMMARY_FAILING,
            &[("syncs", &syncs), ("duration", &duration)],
        )
    } else {
        catalog.text_with(keys::HISTORY_SUMMARY, &[("syncs", &syncs)])
    }
}

/// "12 min", "2 h", "3 h 15 min" (at least one minute).
fn duration_text(view: &View, duration: DurationMillis) -> String {
    let minutes = (duration + MINUTE_MS - 1) / MINUTE_MS;
    super::overview::minutes_text(view, minutes.max(1))
}

#[cfg(test)]
mod tests {
    use kd_api::Kind;
    use kd_api::charts::{ESO_HISTORY_HOURS, EsoHistoryRow};

    use super::*;

    fn history(covered: Vec<DurationMillis>, since: Option<UnixMillis>) -> EsoHistory {
        EsoHistory {
            at: 24 * ESO_HISTORY_HOUR_MS - 1,
            first_hour: 0,
            covered_ms: covered,
            collecting_since: since,
            rows: vec![EsoHistoryRow {
                key: ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db"),
                hours: vec![EsoHour::default(); ESO_HISTORY_HOURS],
            }],
        }
    }

    #[test]
    fn a_failure_wins_over_a_sync_and_closed_hours_are_hatched() {
        let mut covered = vec![ESO_HISTORY_HOUR_MS; ESO_HISTORY_HOURS];
        covered[3] = 0;
        covered[0] = 0;
        let history = history(covered, Some(2 * ESO_HISTORY_HOUR_MS + 5));
        let failing = EsoHour {
            succeeded: 2,
            failing_ms: 45 * MINUTE_MS,
        };
        assert_eq!(hour_look(&history, 5, &failing), HourLook::Failing);
        let brief = EsoHour {
            succeeded: 1,
            failing_ms: MINUTE_MS,
        };
        assert_eq!(hour_look(&history, 5, &brief), HourLook::FailingPart);
        let synced = EsoHour {
            succeeded: 1,
            failing_ms: 0,
        };
        assert_eq!(hour_look(&history, 3, &synced), HourLook::Synced);
        let nothing = EsoHour::default();
        assert_eq!(hour_look(&history, 3, &nothing), HourLook::Closed);
        assert_eq!(hour_look(&history, 0, &nothing), HourLook::Before);
        assert_eq!(hour_look(&history, 6, &nothing), HourLook::Quiet);
        // The open hour is never "closed": the app is open now.
        let mut open = history.clone();
        open.covered_ms[23] = 0;
        assert_eq!(hour_look(&open, 23, &nothing), HourLook::Quiet);
    }
}
