//! An ApplicationSet of Argo CD in its detail: the sentence of why it creates nothing, or not
//! what was expected, the Applications it made and their tab, its generators. What they say is
//! in [`crate::application_set`].

use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::application_set::{
    ApplicationSetDepth, Generator, MadeApplication, SetWhy, StepState, SyncStep,
};
use kd_api::detail::{ConditionState, DetailTab, DetailView};
use kd_api::resources::ResourceSummary;
use kd_api::rows::Severity;
use kd_catalog::application::keys as argo;
use kd_catalog::application_set::{keys, policy};
use kd_catalog::group::keys as group_keys;
use kd_catalog::keys as text;

use super::View;
use super::argo_tabs::{nothing, say, scroller, tab_link, tone};
use super::detail::section;
use crate::application_set::{
    self as logic, FEW_APPLICATIONS, Item, depth, few, items, state_word, waits,
};
use crate::argo_tabs::{List, MadeName, ROW, made_cursor, made_name};
use crate::clipboard;
use crate::logs::line_window;
use crate::state::DetailUi;
use crate::text::display_safe;

/// The id of the message of Argo CD, copied from the page where the webview copies.
const MESSAGE_ID: &str = "aps-message";

fn safe(value: &str) -> String {
    display_safe(value).into_owned()
}

/// `value`, or the empty cell.
fn or_empty(view: &View, value: Option<&str>) -> String {
    value.map_or_else(|| view.catalog().text(text::TABLE_CELL_EMPTY), safe)
}

/// The word of its status, the one of its list ("Error", "Empty", "Progressing", "Up to
/// date"), for the badge of the detail when the list does not hold its row.
pub(super) fn status(
    detail: &DetailView,
    summary: &ResourceSummary,
) -> Option<(Severity, &'static str)> {
    let depth = depth(detail)?;
    let moves = summary.conditions.iter().any(|condition| {
        condition.condition_type == "RolloutProgressing" && condition.status == ConditionState::True
    });
    Some(match depth.why {
        Some(why) if why.fails() => (Severity::Failing, "Error"),
        Some(SetWhy::NotSeen) => return None,
        Some(SetWhy::Empty) => (Severity::Warning, "Empty"),
        Some(SetWhy::Waiting) => (Severity::Progressing, "Progressing"),
        _ if moves => (Severity::Progressing, "Progressing"),
        _ => (Severity::Healthy, "Up to date"),
    })
}

// ------------------------------------------------------------------ in the Overview

/// The first words of the Overview of an ApplicationSet: why it is where it is, what that
/// means for its Applications, what Argo CD says. Nothing when all is well.
pub(super) fn banner(view: &View, detail: &DetailView) -> Option<Element> {
    let depth = depth(detail)?;
    let catalog = view.catalog();
    let said = logic::said(catalog, view.frame.now, depth)?;
    let raw = said.raw.map(|raw| message(view, raw));
    Some(rsx! {
        div { class: "pbanner dbanner arx-banner", role: "status",
            p { class: "lede", "{said.lede}" }
            if let Some(sub) = said.sub {
                p { class: "arx-sub", "{sub}" }
            }
            {raw}
        }
    })
}

/// What Argo CD says, word for word, and "Copier le message".
fn message(view: &View, raw: String) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(keys::COPY_MESSAGE);
    let copied = (view.ui.live.copied.as_deref() == Some(MESSAGE_ID))
        .then(|| catalog.text(text::TOAST_COPIED));
    let click_view = view.clone();
    let message = raw.clone();
    rsx! {
        p { id: MESSAGE_ID, class: "arx-raw selectable", "{raw}" }
        div { class: "arx-go",
            button {
                class: "btn",
                r#type: "button",
                onclick: move |_| copy(&click_view, &message),
                {super::icons::copy(14)}
                "{label}"
            }
            if let Some(copied) = copied {
                span { class: "copied", role: "status", "{copied}" }
            }
        }
    }
}

/// Copies the message as the app copies plain text, then says so.
fn copy(view: &View, message: &str) {
    if clipboard::COPIES_IN_WEBVIEW {
        super::banner::copy_command(view, MESSAGE_ID);
    } else if clipboard::copy_text(message) {
        view.update(|ui| {
            ui.live.copied = Some(MESSAGE_ID.to_string());
            Vec::new()
        });
    }
}

/// "Applications créées", in the main column: the first ones to look at.
pub(super) fn main_section(view: &View, detail: &DetailView) -> Option<Element> {
    let depth = depth(detail)?;
    let catalog = view.catalog();
    let title = catalog.text(keys::MADE);
    if depth.applications.is_empty() {
        let line = catalog.text(if depth.listed {
            keys::NONE
        } else {
            keys::NOT_LISTED
        });
        return Some(section(
            title,
            None,
            rsx! {
                p { class: "muted", "{line}" }
            },
        ));
    }
    let count = catalog.count(u64::try_from(depth.count()).unwrap_or(u64::MAX));
    let link = tab_link(
        view,
        catalog.text_with(argo::ALL_LINK, &[("count", &count)]),
        DetailTab::Applications,
    );
    let rows: Vec<Element> = depth
        .applications
        .iter()
        .take(FEW_APPLICATIONS)
        .enumerate()
        .map(|(index, application)| few_row(view, index, application))
        .collect();
    Some(section(
        title,
        Some(link),
        rsx! {
            div { class: "ag-few", {rows.into_iter()} }
        },
    ))
}

/// The class of a sync status.
fn sync_class(application: &MadeApplication) -> &'static str {
    match application.sync.as_deref() {
        Some("OutOfSync") => "warn",
        Some(_) => "",
        None => "dim",
    }
}

/// The class of a health.
fn health_class(application: &MadeApplication) -> &'static str {
    let alone = MadeApplication {
        health: application.health.clone(),
        ..MadeApplication::default()
    };
    match application.health {
        Some(_) => tone(alone.severity()),
        None => "dim",
    }
}

fn few_row(view: &View, index: usize, application: &MadeApplication) -> Element {
    let name = safe(&application.name);
    let dot = tone(application.severity());
    let sync = or_empty(view, application.sync.as_deref());
    let health = or_empty(view, application.health.as_deref());
    let message = application.message.as_deref().map(safe);
    let open = application.key.clone().map(|key| (view.clone(), key));
    rsx! {
        div { key: "{index}", class: "ag-few-row", title: message,
            span { class: "nm",
                i { class: dot, "aria-hidden": "true" }
                if let Some((open_view, key)) = open {
                    button {
                        class: "rlink",
                        r#type: "button",
                        onclick: move |_| super::badges::open_in_drawer(&open_view, key.clone()),
                        "{name}"
                    }
                } else {
                    b { "{name}" }
                }
            }
            span { class: "s aps-sync",
                span { class: sync_class(application), "{sync}" }
            }
            span { class: "s",
                span { class: health_class(application), "{health}" }
            }
        }
    }
}

/// "Générateurs", in the side column: what each one reads, a matrix or a merge followed by
/// its own. Names only: neither a parameter nor a value.
pub(super) fn side_section(view: &View, detail: &DetailView) -> Option<Element> {
    let depth = depth(detail)?;
    if depth.generators.is_empty() {
        return None;
    }
    let rows: Vec<Element> = depth
        .generators
        .iter()
        .enumerate()
        .map(|(index, generator)| generator_row(view, index, generator))
        .collect();
    Some(section(
        view.catalog().text(keys::GENERATORS),
        None,
        rsx! {
            div { class: "aps-gens", {rows.into_iter()} }
        },
    ))
}

fn generator_row(view: &View, index: usize, generator: &Generator) -> Element {
    let catalog = view.catalog();
    let kind = safe(&generator.kind);
    // The clusters it lists are those of Argo CD: it reads nothing else.
    let source = match &generator.source {
        Some(source) => Some((safe(source), true)),
        None if generator.kind == "clusters" => {
            Some((catalog.text(keys::GENERATOR_CLUSTERS), false))
        }
        None => generator.elements.map(|count| {
            let count = catalog.text_count(keys::GENERATOR_ELEMENTS, u64::from(count), &[]);
            (count, false)
        }),
    };
    let details: Vec<String> = [
        (!generator.paths.is_empty()).then(|| {
            catalog.text_with(
                keys::GENERATOR_PATHS,
                &[("paths", &safe(&generator.paths.join(", ")))],
            )
        }),
        generator.revision.as_deref().map(|revision| {
            catalog.text_with(keys::GENERATOR_REVISION, &[("revision", &safe(revision))])
        }),
        generator
            .selected
            .then(|| catalog.text(keys::GENERATOR_SELECTED)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let details = details.join(" · ");
    rsx! {
        div {
            key: "{index}",
            class: if generator.nested { "aps-gen nested" } else { "aps-gen" },
            b { "{kind}" }
            if let Some((source, name)) = source {
                span {
                    class: if name { "mono selectable" } else { "" },
                    title: "{source}",
                    "{source}"
                }
            }
            if !details.is_empty() {
                small { "{details}" }
            }
        }
    }
}

/// The lines of its properties: the project of its template, what it may do to its
/// Applications, whether it updates them by step. Each with whether it is a name.
pub(super) fn properties(view: &View, detail: &DetailView) -> Vec<(String, String, bool)> {
    let Some(depth) = depth(detail) else {
        return Vec::new();
    };
    let catalog = view.catalog();
    let mut list = Vec::new();
    if let Some(project) = &depth.project {
        list.push((catalog.text(keys::PROJECT), safe(project), true));
    }
    if let Some(word) = &depth.policy {
        let may = policy(word).map_or_else(|| safe(word), |key| catalog.text(key));
        list.push((catalog.text(keys::POLICY), may, false));
    }
    let steps = u64::try_from(depth.steps.len()).unwrap_or(u64::MAX);
    let progressive = if steps == 0 {
        catalog.text(keys::PROGRESSIVE_NO)
    } else {
        catalog.text_count(keys::PROGRESSIVE_STEPS, steps, &[])
    };
    list.push((catalog.text(keys::PROGRESSIVE), progressive, false));
    list
}

// ------------------------------------------------------------------ the tab

/// How many Applications it made, for the button of the tab.
pub(super) fn count(detail: &DetailView) -> Option<usize> {
    depth(detail).map(ApplicationSetDepth::count)
}

/// The Applications the tab shows, for the keys: each with its place among the rows.
pub(crate) fn rows(detail: &DetailView) -> Vec<(usize, MadeName, Option<ObjectKey>)> {
    let Some(depth) = depth(detail) else {
        return Vec::new();
    };
    items(depth)
        .into_iter()
        .enumerate()
        .filter_map(|(place, item)| match item {
            Item::Made(application) => {
                Some((place, made_name(application), application.key.clone()))
            }
            Item::Stage(_) | Item::NoStage => None,
        })
        .collect()
}

/// The tab of the Applications it made, by step when its progressive sync has some.
pub(super) fn applications(view: &View, state: &DetailUi, detail: &DetailView) -> Element {
    let Some(depth) = depth(detail) else {
        return rsx! {};
    };
    let catalog = view.catalog();
    if depth.applications.is_empty() {
        return nothing(catalog.text(if depth.listed {
            keys::NONE
        } else {
            keys::NOT_LISTED
        }));
    }
    let waiting = waits(depth).map(|(next, step, names)| {
        let lead = catalog.text_with(
            keys::WAITS,
            &[("next", &next.to_string()), ("step", &step.to_string())],
        );
        let names = few(&names, |left| {
            let count = catalog.count(u64::try_from(left).unwrap_or(u64::MAX));
            catalog.text_with(group_keys::MORE, &[("count", &count)])
        });
        let why = catalog.text_with(keys::WAITS_WHY, &[("names", &names)]);
        say(lead, &why, false)
    });
    let off = depth
        .steps_off
        .then(|| say(String::new(), &catalog.text(keys::STEPS_OFF), true));
    let more = (depth.more > 0).then(|| {
        let more = catalog.text_count(keys::MORE, u64::from(depth.more), &[]);
        rsx! {
            div { class: "ag-foot",
                span { class: "more", "{more}" }
            }
        }
    });
    rsx! {
        div { class: "ag",
            {waiting}
            {off}
            {table(view, state, depth)}
            {more}
        }
    }
}

fn table(view: &View, state: &DetailUi, depth: &ApplicationSetDepth) -> Element {
    let catalog = view.catalog();
    let items = items(depth);
    // Without steps nothing stands anywhere: the column would be empty.
    let steps = depth
        .applications
        .iter()
        .any(|application| application.state.is_some());
    let at = state.argo.at(List::Made);
    let window = line_window(items.len(), at.top, at.height, ROW);
    let made = items
        .iter()
        .enumerate()
        .filter_map(|(place, item)| match item {
            Item::Made(application) => Some((place, application)),
            Item::Stage(_) | Item::NoStage => None,
        });
    let names = made
        .clone()
        .map(|(_, application)| (application.namespace.as_deref(), application.name.as_str()));
    let chosen = made_cursor(names, state.argo.made.as_ref());
    let cursor = made.map(|(place, _)| place).nth(chosen);
    let rows: Vec<Element> = items
        .iter()
        .enumerate()
        .skip(window.start)
        .take(window.len)
        .map(|(index, item)| match item {
            Item::Stage(step) => stage_row(view, depth, index, *step),
            Item::NoStage => no_stage_row(view, index),
            Item::Made(application) => {
                let selected = cursor == Some(index);
                made_row(view, index, application, steps, selected)
            }
        })
        .collect();
    let names = [
        "Application".to_string(),
        catalog.text(argo::SYNC),
        catalog.text(argo::HEALTH),
        catalog.text(keys::COLUMN_STATE),
        catalog.text(argo::MESSAGE),
    ];
    let label = catalog.detail_tab(DetailTab::Applications);
    let grid = grid(steps);
    let count = items.len() + 1;
    rsx! {
        div {
            class: "ag-table",
            role: "grid",
            "aria-label": "{label}",
            "aria-rowcount": "{count}",
            div { class: "{grid} ag-head", role: "row",
                span { role: "columnheader", "{names[0]}" }
                span { role: "columnheader", "{names[1]}" }
                span { role: "columnheader", "{names[2]}" }
                if steps {
                    span { role: "columnheader", "{names[3]}" }
                }
                span { class: "msg", role: "columnheader", "{names[4]}" }
            }
            {
                scroller(
                    view,
                    List::Made,
                    "applications",
                    at.top,
                    (window.top_spacer(), window.bottom_spacer()),
                    rows,
                )
            }
        }
    }
}

/// The columns of a row, with the one of its state in a step.
fn grid(steps: bool) -> &'static str {
    if steps {
        "ag-grid aps-grid"
    } else {
        "ag-grid aps-grid flat"
    }
}

fn stage_row(view: &View, depth: &ApplicationSetDepth, index: usize, step: u32) -> Element {
    let catalog = view.catalog();
    let title = catalog.text_with(keys::STAGE, &[("step", &step.to_string())]);
    let held = depth
        .applications
        .iter()
        .filter(|application| application.step == Some(step))
        .count();
    let count = catalog.text_count(
        keys::STAGE_COUNT,
        u64::try_from(held).unwrap_or(u64::MAX),
        &[],
    );
    let place = usize::try_from(step)
        .unwrap_or(usize::MAX)
        .saturating_sub(1);
    let of = depth.steps.get(place);
    let labels = of
        .map(|step| safe(&step.labels.join(", ")))
        .filter(|labels| !labels.is_empty());
    let at_a_time = of
        .and_then(|step: &SyncStep| step.at_a_time.as_deref())
        .map(|most| catalog.text_with(keys::STAGE_AT_A_TIME, &[("count", &safe(most))]));
    let note = [labels, Some(count), at_a_time]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    title_row(index, title, note)
}

fn no_stage_row(view: &View, index: usize) -> Element {
    let catalog = view.catalog();
    title_row(
        index,
        catalog.text(keys::STAGE_NONE),
        catalog.text(keys::STAGE_NONE_WHY),
    )
}

fn title_row(index: usize, title: String, note: String) -> Element {
    let rowindex = index + 2;
    rsx! {
        div {
            key: "{index}",
            class: "aps-stage",
            role: "row",
            "aria-rowindex": "{rowindex}",
            b { role: "rowheader", "{title}" }
            span { role: "gridcell", title: "{note}", "{note}" }
        }
    }
}

fn made_row(
    view: &View,
    index: usize,
    application: &MadeApplication,
    steps: bool,
    selected: bool,
) -> Element {
    let name = safe(&application.name);
    let sync = or_empty(view, application.sync.as_deref());
    let health = or_empty(view, application.health.as_deref());
    let state = or_empty(view, application.state.map(state_word));
    let state_class = match application.state {
        None => "dim",
        Some(StepState::Waiting) => "aps-wait",
        Some(_) => "",
    };
    let message = application.message.as_deref().map(safe).unwrap_or_default();
    // What waits is not wrong: a ring, not a colour.
    let dot = match (application.severity(), application.state) {
        (Severity::Failing, _) => "crit",
        (_, Some(StepState::Waiting)) => "prog",
        (severity, _) => tone(severity),
    };
    let base = grid(steps);
    let class = match (selected, application.key.is_some()) {
        (true, true) => format!("row {base} sel"),
        (true, false) => format!("row {base} still sel"),
        (false, true) => format!("row {base}"),
        (false, false) => format!("row {base} still"),
    };
    let key = application.key.clone();
    let open_view = view.clone();
    let rowindex = index + 2;
    rsx! {
        div {
            key: "{index}",
            class: "{class}",
            role: "row",
            "aria-rowindex": "{rowindex}",
            "aria-selected": if selected { "true" } else { "false" },
            onclick: move |_| {
                if let Some(key) = key.clone() {
                    super::badges::open_in_drawer(&open_view, key);
                }
            },
            span { class: "nm", role: "gridcell", title: "{name}",
                i { class: dot, "aria-hidden": "true" }
                b { "{name}" }
            }
            span { class: sync_class(application), role: "gridcell", "{sync}" }
            span { class: health_class(application), role: "gridcell", "{health}" }
            if steps {
                span { class: state_class, role: "gridcell", "{state}" }
            }
            span { class: "msg", role: "gridcell", title: "{message}", "{message}" }
        }
    }
}
