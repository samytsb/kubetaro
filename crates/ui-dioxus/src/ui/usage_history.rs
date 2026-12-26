//! The parts of the charts of the CPU and memory that only exist with a Prometheus (M6 to
//! M10 of `docs/behaviour.md`): the switch of the period and the word that says where the
//! curves come from ([`heading`]), the time axis ([`axis`]) and what is said when
//! Prometheus gives nothing ([`notes`]). The curves are drawn by [`super::usage`]. The word
//! opens the setting ([`crate::prometheus_setting`]).

use dioxus::prelude::*;
use kd_api::codes::{Code, Params, param};
use kd_api::overview::OverviewRange;
use kd_api::time::UnixMillis;
use kd_api::usage_history::UsageHistory;
use kd_catalog::keys as words;
use kd_catalog::overview::keys as overview;
use kd_catalog::usage_history::keys;

use super::View;
use super::protected::reason_text;
use crate::text::display_safe;
use crate::usage_history::{Asked, HistoryData, shown, ticks};

/// The word of a curve Prometheus gave, and the one of the readings of the app.
pub(super) const PROMETHEUS: &str = "Prometheus";
const METRICS_SERVER: &str = "metrics-server";

/// The id of the command of a refused read.
pub(super) const READ_COMMAND_ID: &str = "kd-usage-history-command";

/// The nearest to the right edge a mark of the axis is written, in shares of the axis: the
/// time of now stands there.
const LAST_LABEL: f64 = 0.9;

/// The past of the object whose charts show.
pub struct Past {
    /// What the charts show.
    pub asked: Asked,
    /// What the host answered for it.
    data: Option<HistoryData>,
}

/// The past of the charts of `view`, `None` without a Prometheus.
pub fn of(view: &View) -> Option<Past> {
    let asked = shown(&view.ui)?;
    let data = view
        .data
        .usage_history
        .clone()
        .filter(|data| data.key == asked.key && data.range == asked.range);
    Some(Past { asked, data })
}

impl Past {
    /// What Prometheus kept, `None` before its first answer.
    pub fn history(&self) -> Option<&UsageHistory> {
        self.data.as_ref()?.read.as_ref()
    }

    /// Whether Prometheus kept something to draw.
    pub fn shows(&self) -> bool {
        self.history()
            .is_some_and(|history| !(history.points.is_empty() && history.volume.is_empty()))
    }

    /// Why its last answer is an error.
    pub fn failed(&self) -> Option<&(Code, Params)> {
        self.data.as_ref()?.failed.as_ref()
    }

    /// Whether its first answer is on its way.
    pub fn is_reading(&self) -> bool {
        self.data
            .as_ref()
            .is_none_or(|data| data.read.is_none() && data.failed.is_none())
    }
}

/// The end of the title of the section: where the curves come from, the period, then
/// `table`, the link to the table.
pub fn heading(view: &View, past: &Past, table: Option<Element>) -> Element {
    let catalog = view.catalog();
    let from_prometheus = past.shows() || past.is_reading();
    let service = past.asked.prometheus.to_string();
    let hint = if from_prometheus {
        catalog.text_with(keys::SOURCE_HINT, &[("service", &service)])
    } else {
        catalog.text(keys::SETTING)
    };
    let source = if from_prometheus {
        PROMETHEUS
    } else {
        METRICS_SERVER
    };
    let open_view = view.clone();
    rsx! {
        button {
            class: "use-source",
            r#type: "button",
            title: "{hint}",
            "aria-haspopup": "dialog",
            onclick: move |_| open_view.update(crate::prometheus_setting::open),
            "{source}"
        }
        {range_switch(view, past.asked.range)}
        if let Some(table) = table {
            {table}
        }
    }
}

/// "1 h", "24 h", "7 j": a group of radio buttons, as on the Overview.
pub(super) fn range_switch(view: &View, shown: OverviewRange) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(overview::RANGE_LABEL);
    let hint = catalog.text(overview::RANGE_HINT);
    let buttons = OverviewRange::ALL.into_iter().map(|range| {
        let on = range == shown;
        let text = catalog.text(kd_api::catalog::overview_range_key(range));
        let click = view.clone();
        rsx! {
            button {
                key: "{text}",
                class: if on { "on" },
                r#type: "button",
                role: "radio",
                "aria-checked": if on { "true" } else { "false" },
                onclick: move |_| {
                    click.update(move |ui| {
                        crate::usage_history::set_range(ui, range);
                        Vec::new()
                    });
                },
                "{text}"
            }
        }
    });
    rsx! {
        div { class: "use-range", role: "radiogroup", "aria-label": "{label}", title: "{hint}", {buttons} }
    }
}

/// One mark of the time axis: where it stands, from 0 to 1, and its text.
pub struct Tick {
    /// From 0 to 1.
    pub share: f64,
    /// `None` where the time of now is written already.
    pub label: Option<String>,
}

/// The marks of the axis of `range` between `from` and `to`: times, or days over a week.
pub fn axis(view: &View, range: OverviewRange, from: UnixMillis, to: UnixMillis) -> Vec<Tick> {
    let catalog = view.catalog();
    let span = (to - from).max(1) as f64;
    ticks(range, from, to, |at| catalog.minute_of_day(at))
        .into_iter()
        .map(|at| {
            let share = (at - from) as f64 / span;
            let label = (share <= LAST_LABEL).then(|| match range {
                OverviewRange::Week => catalog.date(at, to),
                _ => catalog.time(at),
            });
            Tick { share, label }
        })
        .collect()
}

/// What is said under the charts.
pub fn notes(view: &View, past: &Past) -> Element {
    let catalog = view.catalog();
    if let Some((code, params)) = past.failed() {
        return rsx! {
            div { class: "use-note", {refusal(view, *code, params, READ_COMMAND_ID)} }
        };
    }
    let note = if past.is_reading() {
        Some(catalog.text(keys::READING))
    } else if !past.shows() {
        Some(catalog.text(keys::EMPTY))
    } else if past
        .history()
        .is_some_and(|history| history.containers_only)
    {
        Some(catalog.text(keys::CONTAINERS_ONLY))
    } else {
        None
    };
    rsx! {
        if let Some(note) = note {
            p { class: "muted use-note", role: "status", "{note}" }
        }
    }
}

/// Why Prometheus, or the Services, could not be read, then what to do: for a 403, its
/// `kubectl auth can-i` command to copy, in the element `id`.
pub fn refusal(view: &View, code: Code, params: &Params, id: &'static str) -> Element {
    let catalog = view.catalog();
    let why = reason_text(view, code, params);
    let command = params
        .get(param::COMMAND)
        .map(|command| display_safe(command).into_owned());
    let action = command
        .is_none()
        .then(|| catalog.action(code, params, view.frame.now))
        .flatten();
    let copy_label = catalog.text(words::ACTION_COPY_COMMAND);
    let copied = command
        .as_deref()
        .and_then(|command| super::banner::copied_text(view, id, command));
    let copy_text = command.clone().unwrap_or_default();
    let copy_view = view.clone();
    rsx! {
        div { class: "prom-refusal", role: "status",
            p { "{why}" }
            if let Some(action) = action {
                p { class: "muted", "{action}" }
            }
            if let Some(command) = command {
                p { class: "prom-command",
                    code { id: "{id}", class: "selectable", "{command}" }
                    button {
                        class: "btn small",
                        r#type: "button",
                        onclick: move |_| super::banner::copy_command(&copy_view, id, &copy_text),
                        "{copy_label}"
                    }
                    if let Some(copied) = copied {
                        span { class: "copied", role: "status", "{copied}" }
                    }
                }
            }
        }
    }
}
